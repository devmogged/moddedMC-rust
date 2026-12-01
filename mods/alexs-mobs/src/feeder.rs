//! BlockHummingbirdFeeder from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, ContentEvent, Placement, ShapeBox, State, World, WorldExtension,
    },
    entities::Entity,
    interaction::{self, BlockUseResult, UseBlock},
    mob_ai::{self, Goal, goal_control, goal_phase},
    tags,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

const ID: &str = "alexsmobs:hummingbird_feeder";
// The Java constant contains a typo; the released datapack uses this spelling.
const SWEETENERS: &str = "alexsmobs:hummingbird_feeder_sweeteners";
const BIRD: &str = "alexsmobs:hummingbird";
pub const SIP: u64 = 13;
pub const COOLDOWNS: u64 = 14;
type Feeders = HashMap<&'static str, HashSet<Pos>>;
static FULL: LazyLock<Mutex<Feeders>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    for extension in [WorldExtension::CompareState, WorldExtension::FaceSturdy] {
        content.require_extension(extension)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Feeder {
    contents: u8,
    hanging: bool,
    waterlogged: bool,
}

impl Feeder {
    fn all() -> impl Iterator<Item = Self> {
        (0..4).flat_map(|contents| {
            [false, true].into_iter().flat_map(move |hanging| {
                [false, true].into_iter().map(move |waterlogged| Self {
                    contents,
                    hanging,
                    waterlogged,
                })
            })
        })
    }

    fn properties(self) -> String {
        format!(
            "contents={},hanging={},waterlogged={}",
            self.contents, self.hanging, self.waterlogged
        )
    }

    fn id(self, content: content::Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }

    fn filled(self, ingredient: Ingredient) -> Option<Self> {
        let contents = match (self.contents, ingredient) {
            (0, Ingredient::Water) => 1,
            (0, Ingredient::Sweetener) => 2,
            (1, Ingredient::Sweetener) | (2, Ingredient::Water) => 3,
            _ => return None,
        };
        Some(Self { contents, ..self })
    }
}

#[derive(Clone, Copy)]
enum Ingredient {
    Water,
    Sweetener,
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(missing)?;
    let variants: Vec<_> = Feeder::all().collect();
    let properties: Vec<_> = variants.iter().map(|state| state.properties()).collect();
    let states: Vec<_> = variants
        .iter()
        .zip(&properties)
        .map(|(state, properties)| State {
            properties,
            // Non-luminous waterloggable physical carrier; the source shape
            // and material are registered independently below.
            physical: if state.waterlogged {
                "minecraft:iron_chain[axis=y,waterlogged=true]"
            } else {
                "minecraft:iron_chain[axis=y,waterlogged=false]"
            },
            model: if state.hanging {
                "minecraft:block/hanging_lantern"
            } else {
                "minecraft:block/lantern"
            },
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: if state.hanging {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 16, 12],
                }]
            } else {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 12, 12],
                }]
            },
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Hummingbird Feeder",
            entity: "",
            item_model: "minecraft:item/lantern",
            states: &states,
        },
        Some(place),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:lantern",
            hardness: Some(0.5),
            map_color: Some("color_orange"),
        },
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_block(reg, use_feeder)?;
    content.on_tick(reg, track_feeders)?;
    let ai = mob_ai::require().map_err(missing)?;
    for (key, priority, controls) in [
        (SIP, 4, goal_control::MOVE | goal_control::JUMP),
        (COOLDOWNS, 0, 0),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: BIRD,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

fn full_state(content: content::Content, id: u32) -> Option<Feeder> {
    Feeder::all()
        .filter(|s| s.contents == 3)
        .find(|s| s.id(content) == Some(id))
}

fn track_feeders(world: World<'_>, _: u64, events: &[ContentEvent]) {
    let (Some(dimension), Ok(content)) = (world.dimension_id(), content::require()) else {
        return;
    };
    let mut index = FULL.lock().unwrap_or_else(|e| e.into_inner());
    let positions = index.entry(dimension).or_default();
    for event in events {
        if event.reason != content::UNLOADED && full_state(content, event.state).is_some() {
            positions.insert(event.position);
        } else {
            positions.remove(&event.position);
        }
    }
}

fn full_at(world: World<'_>, content: content::Content, pos: Pos) -> Option<(u32, Feeder)> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    Some((state[0], full_state(content, state[0])?))
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn nearest(world: World<'_>, content: content::Content, position: [f64; 3]) -> Option<Pos> {
    let origin = position.map(f64::floor);
    let index = FULL.lock().unwrap_or_else(|e| e.into_inner());
    index
        .get(world.dimension_id()?)?
        .iter()
        .copied()
        .filter(|p| distance_squared(origin, [p.x.into(), p.y.into(), p.z.into()]) <= 64. * 64.)
        .filter(|p| full_at(world, content, *p).is_some())
        .min_by(|a, b| {
            distance_squared(position, [a.x.into(), a.y.into(), a.z.into()]).total_cmp(
                &distance_squared(position, [b.x.into(), b.y.into(), b.z.into()]),
            )
        })
}

fn number(state: &super::MobNbt, key: &str) -> i32 {
    match state.get(key) {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

fn position(state: &super::MobNbt, keys: [&str; 3]) -> Option<Pos> {
    let [
        Some(Value::Int(x)),
        Some(Value::Int(y)),
        Some(Value::Int(z)),
    ] = keys.map(|key| state.get(key))
    else {
        return None;
    };
    Some(Pos {
        x: *x,
        y: *y,
        z: *z,
    })
}

const MEMORY: [&str; 3] = ["HLPX", "HLPY", "HLPZ"];
const LOCAL: [&str; 3] = ["LocalX", "LocalY", "LocalZ"];
fn remember(state: &mut super::MobNbt, keys: [&str; 3], pos: Pos) {
    for (key, n) in keys.into_iter().zip([pos.x, pos.y, pos.z]) {
        state.insert(key.into(), Value::Int(n));
    }
}

fn clear_local(state: &mut super::MobNbt) {
    for key in LOCAL {
        state.remove(key);
    }
    state.remove("IdleAtFlowerTime");
}

pub fn goal(key: u64, phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(content), Ok(ai), Some(view)) = (content::require(), mob_ai::require(), mob.view())
    else {
        return false;
    };
    let mut state = mob
        .data(BIRD)
        .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok())
        .unwrap_or_default();
    let old = state.clone();
    let ready = number(&state, "SipCooldown") <= 0;
    let result = if key == COOLDOWNS {
        if phase == goal_phase::TICK {
            for key in ["SipCooldown", "PollinateCooldown"] {
                let n = number(&state, key);
                if n > 0 {
                    state.insert(key.into(), Value::Int(n - 1));
                }
            }
        }
        matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
    } else {
        match phase {
            goal_phase::CAN_START if ready => {
                let delay = number(&state, "RunCooldown");
                if delay > 0 {
                    // The release resets the delay on a failed canUse, even while counting it down.
                    state.insert(
                        "RunCooldown".into(),
                        Value::Int(400 + super::random(600) as i32),
                    );
                    false
                } else if let Some(pos) = position(&state, MEMORY)
                    .filter(|p| full_at(world, content, *p).is_some())
                    .or_else(|| nearest(world, content, view.position))
                {
                    remember(&mut state, LOCAL, pos);
                    true
                } else {
                    state.insert(
                        "RunCooldown".into(),
                        Value::Int(400 + super::random(600) as i32),
                    );
                    false
                }
            }
            goal_phase::CONTINUE => {
                ready
                    && position(&state, LOCAL).is_some_and(|p| full_at(world, content, p).is_some())
            }
            goal_phase::STOP => {
                clear_local(&mut state);
                false
            }
            goal_phase::TICK => {
                if let Some(pos) = position(&state, LOCAL)
                    && let Some((id, feeder)) = full_at(world, content, pos)
                {
                    let center = [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.1,
                        f64::from(pos.z) + 0.5,
                    ];
                    let above = view.position[1] > f64::from(pos.y);
                    let target = if above && !view.on_ground {
                        center
                    } else {
                        [
                            f64::from(pos.x) + super::random(4) as f64 - 2.,
                            view.position[1] + 1.,
                            f64::from(pos.z) + super::random(4) as f64 - 2.,
                        ]
                    };
                    ai.walk_to(mob, target, 1.);
                    if above && distance_squared(view.position, center) < 2.5 * 2.5 {
                        ai.look_at(mob, center);
                        remember(&mut state, MEMORY, pos);
                        let idle = number(&state, "IdleAtFlowerTime") + 1;
                        state.insert("IdleAtFlowerTime".into(), Value::Int(idle));
                        if idle > 55 {
                            let crops = number(&state, "CropsPollinated");
                            if crops > 2
                                && super::random(25) == 0
                                && let Some(empty) = (Feeder {
                                    contents: 0,
                                    ..feeder
                                })
                                .id(content)
                            {
                                world.compare_state(pos, id, empty);
                            }
                            state.insert(
                                "CropsPollinated".into(),
                                Value::Int(crops.saturating_add(1)),
                            );
                            state.insert(
                                "SipCooldown".into(),
                                Value::Int(120 + super::random(1200) as i32),
                            );
                            state.insert(
                                "PollinateCooldown".into(),
                                Value::Int((number(&old, "PollinateCooldown") / 3).max(0)),
                            );
                            state.insert(
                                "RunCooldown".into(),
                                Value::Int(400 + super::random(600) as i32),
                            );
                            clear_local(&mut state);
                        }
                    }
                }
                false
            }
            _ => false,
        }
    };
    if state != old && !fastnbt::to_bytes(&state).is_ok_and(|bytes| mob.set_data(BIRD, &bytes)) {
        return false;
    }
    result
}

fn place(placement: Placement<'_>) -> Option<u32> {
    let content = content::require().ok()?;
    let waterlogged = placement.world.fluid_id(placement.position)?.as_str() == "minecraft:water";
    let prefer_hanging = placement.pitch < 0.;
    // shortcut: full-face support approximates vanilla center support; the
    // placement ABI cannot reject an unsupported placement.
    for hanging in [prefer_hanging, !prefer_hanging] {
        let support = Pos {
            y: placement.position.y + if hanging { 1 } else { -1 },
            ..placement.position
        };
        if placement
            .world
            .face_sturdy(support, if hanging { 0 } else { 1 })
        {
            return Feeder {
                contents: 0,
                hanging,
                waterlogged,
            }
            .id(content);
        }
    }
    None
}

fn water_bottle(stack: &super::MobNbt) -> bool {
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:potion") {
        return false;
    }
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(potion)) = components.get("minecraft:potion_contents") else {
        return false;
    };
    // ItemStack.isSameItemSameTags with a freshly created water bottle.
    components.len() == 1
        && potion.len() == 1
        && matches!(potion.get("potion"), Some(Value::String(id)) if id == "minecraft:water")
}

fn use_feeder(click: &mut UseBlock<'_>) -> BlockUseResult {
    let Ok(content) = content::require() else {
        return BlockUseResult::Pass;
    };
    let Some(state) = Feeder::all().find(|state| state.id(content) == Some(click.state)) else {
        return BlockUseResult::Pass;
    };
    let Some(stack) = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
    else {
        return BlockUseResult::Fail;
    };
    let ingredient = if water_bottle(&stack) {
        Ingredient::Water
    } else if matches!(stack.get("id"), Some(Value::String(id)) if tags::require().is_ok_and(|tags| tags.contains("item", SWEETENERS, id)))
    {
        Ingredient::Sweetener
    } else {
        return BlockUseResult::Fail;
    };
    let Some(next) = state.filled(ingredient).and_then(|state| state.id(content)) else {
        return BlockUseResult::Fail;
    };
    if click.stack.count() == 0 || !click.world.compare_state(click.position, click.state, next) {
        return BlockUseResult::Fail;
    }
    if !click.creative {
        if matches!(ingredient, Ingredient::Water) {
            let bottle = super::MobNbt::from([
                ("id".into(), Value::String("minecraft:glass_bottle".into())),
                ("count".into(), Value::Int(1)),
            ]);
            if !fastnbt::to_bytes(&bottle).is_ok_and(|bytes| click.give(&bytes)) {
                click.world.compare_state(click.position, next, click.state);
                return BlockUseResult::Fail;
            }
        }
        click.stack.shrink(1);
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeder_accepts_each_ingredient_once_in_either_order() {
        let empty = Feeder {
            contents: 0,
            hanging: true,
            waterlogged: true,
        };
        let water = empty.filled(Ingredient::Water).unwrap();
        let sugar = empty.filled(Ingredient::Sweetener).unwrap();
        assert_eq!((water.contents, sugar.contents), (1, 2));
        assert!(water.filled(Ingredient::Water).is_none());
        assert!(sugar.filled(Ingredient::Sweetener).is_none());
        let full = water.filled(Ingredient::Sweetener).unwrap();
        assert_eq!(Some(full), sugar.filled(Ingredient::Water));
        assert_eq!(
            full,
            Feeder {
                contents: 3,
                ..empty
            }
        );
        assert!(full.filled(Ingredient::Water).is_none());
        assert!(full.filled(Ingredient::Sweetener).is_none());
        assert_eq!(Feeder::all().count(), 16);
    }

    #[test]
    fn only_plain_water_potions_are_valid() {
        let mut stack = super::super::MobNbt::from([
            ("id".into(), Value::String("minecraft:potion".into())),
            (
                "components".into(),
                Value::Compound(super::super::MobNbt::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(super::super::MobNbt::from([(
                        "potion".into(),
                        Value::String("minecraft:water".into()),
                    )])),
                )])),
            ),
        ]);
        assert!(water_bottle(&stack));
        stack.insert("id".into(), Value::String("minecraft:splash_potion".into()));
        assert!(!water_bottle(&stack));
        stack.insert("id".into(), Value::String("minecraft:potion".into()));
        if let Some(Value::Compound(components)) = stack.get_mut("components") {
            components.insert(
                "minecraft:custom_name".into(),
                Value::String("Water".into()),
            );
        }
        assert!(!water_bottle(&stack));
    }
}
