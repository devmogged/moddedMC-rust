//! Fabric 2.5.4 experience lantern: directional tank and player/orb XP collection.
mod mounted;

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World, WorldExtension,
    },
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    interaction::{self, PlayerExperience},
    mobs::{self, Mobs},
};

const ID: &str = "create_enchantment_industry:experience_lantern";
const XP: &str = "create_enchantment_industry:experience";
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
use crate::fluid_config;
type Tag = HashMap<String, Value>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static EXPERIENCE: OnceLock<PlayerExperience> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, (usize, u32)>> = OnceLock::new();
static LOADED: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> = LazyLock::new(Mutex::default);

fn properties(face: usize, light: u32) -> String {
    format!("facing={},light={light}", FACES[face])
}

fn state(face: usize, light: u32) -> Option<u32> {
    CONTENT
        .get()?
        .state(&format!("{ID}[{}]", properties(face, light)))
}

fn kind(id: u32) -> Option<(usize, u32)> {
    STATES
        .get_or_init(|| {
            (0..6)
                .flat_map(|face| {
                    (0..16).filter_map(move |light| Some((state(face, light)?, (face, light))))
                })
                .collect()
        })
        .get(&id)
        .copied()
}

fn shape(face: usize) -> [ShapeBox; 2] {
    [(1, 0, 15, 4), (4, 4, 12, 16)].map(|(lo, low, hi, high)| {
        let (min, max) = match face {
            0 => ([lo, 16 - high, lo], [hi, 16 - low, hi]),
            1 => ([lo, low, lo], [hi, high, hi]),
            2 => ([lo, lo, 16 - high], [hi, hi, 16 - low]),
            3 => ([lo, lo, low], [hi, hi, high]),
            4 => ([16 - high, lo, lo], [16 - low, hi, hi]),
            _ => ([low, lo, lo], [high, hi, hi]),
        };
        ShapeBox { min, max }
    })
}

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    c.require_extension(WorldExtension::ContentEntityReplacement)?;
    c.require_extension(WorldExtension::GameTime)?;
    let e = entities::require()?;
    e.require_extension(EntitiesExtension::Carriers)?;
    let _ = ENTITIES.set(e);
    let _ = CONTENT.set(c);
    let _ = EXPERIENCE.set(interaction::require_player_experience()?);
    let _ = MOBS.set(mobs::require()?);
    let effects = effects::require()?;
    effects.require_orb_debit()?;
    let _ = EFFECTS.set(effects);
    mounted::require()
}

pub fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let rows: Vec<_> = (0..6)
        .flat_map(|face| {
            (0..16).map(move |light| {
                (
                    face,
                    properties(face, light),
                    format!("minecraft:light[level={light},waterlogged=false]"),
                    shape(face),
                )
            })
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(face, props, physical, shape)| State {
            properties: props,
            physical,
            model: "create_enchantment_industry:block/experience_lantern",
            rotating_model: "",
            x: [180, 0, 90, 90, 90, 90][*face],
            y: [0, 0, 0, 180, 270, 90][*face],
            orientation: [0., 0., 0., 1.],
            shape,
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Experience Lantern",
            entity: ID,
            item_model: "create_enchantment_industry:item/experience_lantern",
            states: &states,
        },
        Some(crate::grindstone_machine::place),
    )?;
    c.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: Some("color_light_green"),
        },
    )?;
    mounted::register()
}

pub fn is_state(id: u32) -> bool {
    kind(id).is_some()
}

pub fn place(ctx: Placement<'_>) -> Option<u32> {
    state(usize::from(ctx.face), 0)
}

fn amount(data: &Tag) -> Option<u32> {
    let Some(tanks) = data.get("Tanks") else {
        return Some(0);
    };
    let Value::List(tanks) = tanks else {
        return None;
    };
    let Some(Value::Compound(segment)) = tanks.first() else {
        return None;
    };
    let Some(Value::Compound(content)) = segment.get("TankContent") else {
        return None;
    };
    let Some(fluid) = content.get("Fluid") else {
        return Some(0);
    };
    let Value::Compound(fluid) = fluid else {
        return None;
    };
    if !matches!(fluid.get("id"), Some(Value::String(id)) if id == XP) {
        return None;
    }
    let Value::Int(n) = fluid.get("amount")? else {
        return None;
    };
    u32::try_from(*n)
        .ok()
        .filter(|n| *n <= fluid_config::get().lantern.capacity)
}

fn set_amount(data: &mut Tag, amount: u32) {
    // The caller has checked the tank's shape and fluid identity.
    if let Some(Value::List(tanks)) = data.get_mut("Tanks")
        && let Some(Value::Compound(segment)) = tanks.first_mut()
        && let Some(Value::Compound(content)) = segment.get_mut("TankContent")
    {
        if let Some(Value::Compound(fluid)) = content.get_mut("Fluid") {
            fluid.insert("amount".into(), Value::Int(amount as i32));
        } else {
            content.insert(
                "Fluid".into(),
                fastnbt::nbt!({"id":XP,"amount":amount as i32}),
            );
        }
    } else {
        data.insert(
            "Tanks".into(),
            fastnbt::nbt!([{"TankContent":{"Fluid":{"id":XP,"amount":amount as i32}}}]),
        );
    }
}

fn light(amount: u32) -> u32 {
    (u64::from(amount) * 15 / u64::from(fluid_config::get().lantern.capacity)) as u32
}

fn load(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Tag, u32)> {
    let snapshot = world.entity_snapshot(pos)?;
    kind(snapshot.state)?;
    let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let amount = amount(&data)?;
    Some((snapshot, data, amount))
}

fn commit(world: World<'_>, pos: Pos, old: &EntitySnapshot, data: &Tag, amount: u32) -> bool {
    let Some((face, _)) = kind(old.state) else {
        return false;
    };
    let Some(target) = state(face, light(amount)) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(data) else {
        return false;
    };
    if target == old.state {
        world.compare_entity(pos, old, &bytes)
    } else {
        world.compare_replace_entity(pos, old, target, Some(&bytes))
    }
}

fn bounds(pos: Pos, radius: f64) -> ([f64; 3], [f64; 3]) {
    let p = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    (p.map(|v| v - radius), p.map(|v| v + 1. + radius))
}

fn drain(
    world: World<'_>,
    pos: Pos,
    entities: Entities,
    xp: PlayerExperience,
    mobs: Mobs,
    effects: Effects,
) {
    let config = fluid_config::get().lantern;
    let (min, max) = bounds(pos, 0.5);
    let ids = entities.entities_matching(
        world,
        min,
        max,
        0,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    for &id in &ids {
        entities.with_entity(world, id, |entity| {
            let Some(player) = entity.as_player() else {
                return;
            };
            if entity.flags() & abi::ENTITY_ALIVE == 0
                || !matches!(mobs.game_mode(entity), Some(0..=2))
            {
                return;
            }
            let Some(balance) = xp.balance(&player) else {
                return;
            };
            let Some((old, mut data, stored)) = load(world, pos) else {
                return;
            };
            let moved = (balance as u32)
                .min(config.drain_rate)
                .min(config.capacity - stored);
            if moved == 0 {
                return;
            }
            set_amount(&mut data, stored + moved);
            if xp.compare(&player, balance, -(moved as i32))
                && !commit(world, pos, &old, &data, stored + moved)
            {
                xp.compare(&player, balance - moved as i32, moved as i32);
            }
        });
    }
    drain_orbs(world, pos, entities, effects, mobs, &ids);
}

fn drain_orbs(
    world: World<'_>,
    pos: Pos,
    entities: Entities,
    effects: Effects,
    mobs: Mobs,
    ids: &[i32],
) {
    let capacity = fluid_config::get().lantern.capacity;
    for &id in ids {
        let refund = entities.with_entity(world, id, |entity| {
            // The native snapshot is also the type predicate; Pumpkin's
            // resource name for a vanilla entity may omit the namespace.
            let expected = effects.experience_orb_snapshot(entity)?;
            let (old, mut data, stored) = load(world, pos)?;
            if stored == capacity {
                return None;
            }
            let position = entity.view()?.position;
            // Native orbs can represent multiple units. Debit their exact total,
            // preserving the unaccepted remainder even when a unit is split.
            let moved = expected.total.min(u64::from(capacity - stored)) as u32;
            if moved == 0 || !effects.debit_experience_orb(entity, expected, u64::from(moved)) {
                return None;
            }
            set_amount(&mut data, stored + moved);
            if commit(world, pos, &old, &data, stored + moved) {
                None
            } else {
                Some((position, moved))
            }
        });
        if let Some(Some((position, moved))) = refund {
            // Restore the debit as native XP if the lantern changed before its
            // guarded write. This is synchronous compensation, not a durable
            // cross-storage transaction across process crashes.
            if mobs.award_experience(world, position, moved) != Some(true) {
                moddedmc_api::error("Experience Lantern failed to restore debited orb XP");
            }
            break;
        }
    }
}

fn attraction(
    center: [f64; 3],
    position: [f64; 3],
    motion: [f64; 3],
    additive: bool,
) -> Option<[f64; 3]> {
    if motion.iter().map(|v| v * v).sum::<f64>() > 0.25 {
        return None;
    }
    let delta = std::array::from_fn::<_, 3, _>(|i| center[i] - position[i]);
    let squared = delta.iter().map(|v| v * v).sum::<f64>();
    if squared < 1e-8 || !squared.is_finite() {
        return None;
    }
    let force = fluid_config::get().lantern.force;
    let velocity = if additive { motion } else { [0.; 3] };
    Some(std::array::from_fn(|i| {
        velocity[i] + delta[i] * force / squared
    }))
}

fn pull(world: World<'_>, pos: Pos, entities: Entities) {
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    pull_at(world, center, entities, true);
}

fn pull_at(world: World<'_>, center: [f64; 3], entities: Entities, additive: bool) {
    let radius = f64::from(fluid_config::get().lantern.radius) + 1.;
    let (min, max) = (center.map(|v| v - radius), center.map(|v| v + radius));
    for id in entities.entities_matching(
        world,
        min,
        max,
        0,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        entities.with_entity(world, id, |entity| {
            if !matches!(
                entity.type_id(),
                "experience_orb" | "minecraft:experience_orb"
            ) {
                return;
            }
            let Some(view) = entity.view() else { return };
            if let Some(motion) = attraction(center, view.position, view.motion, additive) {
                entity.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    let mut worlds = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for event in events {
        if event.reason == content::UNLOADED {
            loaded.remove(&event.position);
        } else if matches!(
            event.reason,
            content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) {
            if is_state(event.state) {
                loaded.insert(event.position);
            } else {
                loaded.remove(&event.position);
            }
        }
    }
    if loaded.is_empty() {
        return;
    }
    let Some((&entities, (&xp, (&mobs, &effects)))) = ENTITIES
        .get()
        .zip(EXPERIENCE.get().zip(MOBS.get().zip(EFFECTS.get())))
    else {
        return;
    };
    let due = world.game_time().is_some_and(|t| t % 10 == 0);
    let config = fluid_config::get().lantern;
    if !due && !config.pull {
        return;
    }
    loaded.retain(|&pos| {
        if due {
            let Some((old, data, stored)) = load(world, pos) else {
                return world
                    .entity_snapshot(pos)
                    .is_some_and(|s| is_state(s.state));
            };
            if kind(old.state).is_some_and(|(_, l)| l != light(stored)) {
                commit(world, pos, &old, &data, stored);
            }
            if stored < config.capacity {
                drain(world, pos, entities, xp, mobs, effects);
            }
        }
        if config.pull {
            pull(world, pos, entities);
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_and_tank_boundaries() {
        assert_eq!([0, 66, 67, 999, 1000].map(light), [0, 0, 1, 14, 15]);
        let mut tag = Tag::new();
        assert_eq!(amount(&tag), Some(0));
        set_amount(&mut tag, 1000);
        assert_eq!(amount(&tag), Some(1000));
        tag.insert("Other".into(), Value::Int(7));
        set_amount(&mut tag, 1001);
        assert_eq!(amount(&tag), None);
        assert_eq!(tag.get("Other"), Some(&Value::Int(7)));
    }
    #[test]
    fn pull_matches_inverse_distance_and_speed_limit() {
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.; 3], true),
            Some([-0.0375, 0., 0.])
        );
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.51, 0., 0.], true),
            None
        );
        assert_eq!(attraction([0.; 3], [0.; 3], [0.; 3], true), None);
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.1, 0., 0.], false),
            Some([-0.0375, 0., 0.])
        );
    }
}
