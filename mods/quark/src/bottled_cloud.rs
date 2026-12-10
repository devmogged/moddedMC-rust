//! BottledCloudModule acquisition and active cloud lifetime (Quark 4.1-489).
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, State, World, WorldExtension},
    native_item_use, resources,
};

const CONFIG: &str = "bottled-cloud.json";
const BOTTLE: &str = "minecraft:glass_bottle";
const CLOUD: &str = "quark:bottled_cloud";
pub(crate) const BLOCK: &str = "quark:cloud";
const LIFETIME: i32 = 200;
const ADVANCEMENT: &str = "quark:advancement/content/get_bottled_cloud.json";

#[derive(Clone, Copy)]
struct Levels {
    bottom: i32,
    top: i32,
}

impl Levels {
    fn from_config(config: Option<&serde_json::Value>) -> Self {
        let value = |key, default| {
            config
                .and_then(|config| config.get(key)?.as_i64())
                .and_then(|number| i32::try_from(number).ok())
                .unwrap_or(default)
        };
        Self {
            bottom: value("cloudLevelBottom", 191),
            top: value("cloudLevelTop", 196),
        }
    }

    fn admits(self, y: f64) -> bool {
        y > f64::from(self.bottom) && y < f64::from(self.top)
    }
}

static LEVELS: OnceLock<Levels> = OnceLock::new();
static STATES: OnceLock<(u32, u32)> = OnceLock::new();

pub(crate) fn require(content: Content, physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled(CONFIG) {
        native_item_use::require()?;
        content.require_active_entity_tick_end()?;
        content.require_block_itemless()?;
        content.require_state_shapes()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        physics.require_state_predicates()?;
        let config = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let _ = LEVELS.set(Levels::from_config(config.as_ref()));
    }
    Ok(())
}

pub(crate) fn active() -> bool {
    LEVELS.get().is_some()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if LEVELS.get().is_none() {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, ADVANCEMENT);
    }
    native_item_use::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use(reg, &[BOTTLE], collect)?;
    content.add_block(
        reg,
        &Block {
            id: BLOCK,
            display_name: "Cloud",
            entity: BLOCK,
            item_model: "",
            states: &[State {
                properties: "",
                physical: "minecraft:light[level=0,waterlogged=false]",
                model: "quark:extra/cloud",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: crate::IDENTITY,
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_itemless(reg, BLOCK, Some(CLOUD))?;
    content.set_block_material(
        reg,
        BLOCK,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(0.0),
            map_color: Some("clay"),
        },
    )?;
    physics.set(reg, BLOCK, 0.0, 0.0, false, "minecraft:powder_snow")?;
    content.set_state_shapes(
        reg,
        BLOCK,
        &[],
        &[CollisionBox {
            min: [0.0; 3],
            max: [1.0; 3],
        }],
        None,
    )?;
    physics.set_state_predicates(
        reg,
        BLOCK,
        StatePredicates {
            piston: Some(PistonReaction::Block),
            opacity: Some(0),
            solid: Some(false),
            conductor: Some(false),
            solid_render: Some(false),
            can_occlude: Some(false),
        },
    )
}

fn states() -> Option<(u32, u32)> {
    if let Some(states) = STATES.get() {
        return Some(*states);
    }
    let content = crate::CONTENT.get()?;
    let states = (content.state(BLOCK)?, content.state("minecraft:air")?);
    Some(*STATES.get_or_init(|| states))
}

pub(crate) fn is_cloud(state: u32) -> bool {
    active() && states().is_some_and(|(cloud, _)| cloud == state)
}

enum Next {
    Update(Vec<u8>),
    Expire,
}

fn next(nbt: &[u8]) -> Option<Next> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(nbt).ok()?;
    let remaining = match fields.get("liveTime") {
        None => LIFETIME,
        Some(Value::Int(value)) => *value,
        _ => return None,
    };
    if remaining <= 0 {
        return Some(Next::Expire);
    }
    fields.insert("liveTime".into(), Value::Int(remaining - 1));
    Some(Next::Update(fastnbt::to_bytes(&fields).ok()?))
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32, incarnation: u64) {
    let Some((cloud, air)) = states() else {
        return;
    };
    if state != cloud {
        return;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    if snapshot.state != state || snapshot.incarnation != incarnation {
        return;
    }
    match next(&snapshot.nbt) {
        Some(Next::Update(nbt)) => {
            world.compare_entity(pos, &snapshot, &nbt);
        }
        Some(Next::Expire) => {
            world.compare_replace_entity(pos, &snapshot, air, None);
        }
        None => {}
    }
}

fn collect(action: &native_item_use::Use<'_>) -> bool {
    let Some((levels, player)) = LEVELS.get().zip(action.player.view()) else {
        return false;
    };
    if !levels.admits(player.position[1]) {
        return false;
    }
    let Ok(output) = fastnbt::to_bytes(&fastnbt::nbt!({"id": CLOUD, "count": 1i32})) else {
        return false;
    };
    // The release shrinks the physical bottle in both survival and creative,
    // then inserts one fresh bottled cloud (or drops it if the inventory is full).
    action.exchange(&output, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifetime_counts_down_to_zero_then_expires_on_the_next_tick() {
        let mut nbt = fastnbt::to_bytes(&fastnbt::nbt!({"unrelated": 7i32})).unwrap();
        for remaining in (0..LIFETIME).rev() {
            let Some(Next::Update(updated)) = next(&nbt) else {
                panic!("cloud expired before reaching zero");
            };
            let fields: HashMap<String, Value> = fastnbt::from_bytes(&updated).unwrap();
            assert_eq!(fields.get("liveTime"), Some(&Value::Int(remaining)));
            assert_eq!(fields.get("unrelated"), Some(&Value::Int(7)));
            nbt = updated;
        }
        assert!(matches!(next(&nbt), Some(Next::Expire)));
    }

    #[test]
    fn saved_lifetime_resumes_without_resetting() {
        let nbt = fastnbt::to_bytes(&fastnbt::nbt!({"liveTime": 3i32})).unwrap();
        let Some(Next::Update(updated)) = next(&nbt) else {
            panic!("saved cloud should still be alive");
        };
        let fields: HashMap<String, Value> = fastnbt::from_bytes(&updated).unwrap();
        assert_eq!(fields.get("liveTime"), Some(&Value::Int(2)));
        let negative = fastnbt::to_bytes(&fastnbt::nbt!({"liveTime": -1i32})).unwrap();
        assert!(matches!(next(&negative), Some(Next::Expire)));
    }

    #[test]
    fn cloud_band_uses_strict_fractional_player_height_and_release_defaults() {
        let levels = Levels::from_config(None);
        for y in [190.9, 191.0, 196.0, 196.1, f64::NAN] {
            assert!(!levels.admits(y));
        }
        for y in [191.0001, 193.0, 195.9999] {
            assert!(levels.admits(y));
        }
    }

    #[test]
    fn config_changes_the_band_without_reordering_the_bounds() {
        let config = serde_json::json!({"cloudLevelBottom": 80, "cloudLevelTop": 83});
        let levels = Levels::from_config(Some(&config));
        assert!(levels.admits(81.5));
        assert!(!levels.admits(193.0));
        let config = serde_json::json!({"cloudLevelBottom": 83, "cloudLevelTop": 80});
        assert!(!Levels::from_config(Some(&config)).admits(81.5));
    }
}
