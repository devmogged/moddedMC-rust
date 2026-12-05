//! Fabric 2.5.4 experience lantern: directional tank and player/orb XP collection.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_tooltips::{self, Context},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World, WorldExtension,
    },
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    interaction::{self, PlayerExperience},
    mobs::{self, Mobs},
    services::{create_contraption, create_mounted_fluid},
};

const ID: &str = "create_enchantment_industry:experience_lantern";
const XP: &str = "create_enchantment_industry:experience";
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
#[derive(Clone, Copy, Debug)]
struct Settings {
    capacity: u32,
    rate: u32,
    pull: bool,
    radius: u32,
    force: f64,
}

const DEFAULT: Settings = Settings {
    capacity: 1000,
    rate: 50,
    pull: true,
    radius: 10,
    force: 0.075,
};

fn parse_settings(value: &serde_json::Value) -> Settings {
    let integer = |key: &str, min, default| {
        value[key]
            .as_u64()
            .filter(|&n| (min..=i32::MAX as u64).contains(&n))
            .map_or(default, |n| n as u32)
    };
    Settings {
        capacity: integer("experienceLanternFluidCapacity", 100, DEFAULT.capacity),
        rate: integer("experienceLanternDrainRate", 1, DEFAULT.rate),
        pull: value["experienceLanternPullToggle"]
            .as_bool()
            .unwrap_or(DEFAULT.pull),
        radius: integer("experienceLanternPullRadius", 0, DEFAULT.radius),
        force: value["experienceLanternPullForceMultiplier"]
            .as_f64()
            .filter(|n| (0.0..=0.5).contains(n))
            .unwrap_or(DEFAULT.force),
    }
}

fn settings() -> Settings {
    if cfg!(test) {
        return DEFAULT;
    }
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    *SETTINGS.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("fluids.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(|value| parse_settings(&value))
            .unwrap_or(DEFAULT)
    })
}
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

/// Same clockwise X/Y blockstate rotations as the released model, expressed
/// as right-handed quaternions for the host's bounded item-display fallback.
fn display_orientation(face: usize) -> [f32; 4] {
    const S: f32 = std::f32::consts::FRAC_1_SQRT_2;
    [
        [-1., 0., 0., 0.],
        [0., 0., 0., 1.],
        [-S, 0., 0., S],
        [0., -S, -S, 0.],
        [-0.5, 0.5, 0.5, 0.5],
        [-0.5, -0.5, -0.5, 0.5],
    ][face]
}

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    block_tooltips::require()?;
    create_contraption::require()?;
    create_mounted_fluid::require()?;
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
    Ok(())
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
            orientation: display_orientation(*face),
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
    block_tooltips::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, ID, read_tooltip)?;
    let hooks = create_contraption::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !hooks.declare(ID, transform_mounted, settled_mounted) {
        return Err(RegistrationError::InvalidDefinition);
    }
    if !create_mounted_fluid::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .declare(ID, tick_mounted)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(())
}

// Create's contraption transform uses right-handed quarter turns rather than
// the wrench's clockwise convention. Retain the tank's complete compound.
fn rotated_face(mut face: usize, axis: u8, turns: u8) -> Option<usize> {
    const QUARTER: [[usize; 6]; 3] = [[2, 3, 1, 0, 4, 5], [0, 1, 4, 5, 3, 2], [5, 4, 2, 3, 0, 1]];
    let rotation = QUARTER.get(usize::from(axis))?;
    if turns > 3 || face >= FACES.len() {
        return None;
    }
    for _ in 0..turns {
        face = rotation[face];
    }
    Some(face)
}

fn transform_mounted(
    offer: create_contraption::Offer<'_>,
) -> Option<create_contraption::Replacement> {
    let (face, _) = kind(offer.state)?;
    let data = fastnbt::from_bytes::<Tag>(offer.nbt).ok()?;
    let stored = amount(&data)?;
    Some(create_contraption::Replacement {
        state: state(rotated_face(face, offer.axis, offer.turns)?, light(stored))?,
        nbt: offer.nbt.to_vec(),
    })
}

fn settled_mounted(_world: World<'_>, _position: Pos, _positions: &[Pos]) {
    // The native moved-state event re-enrolls the restored stationary lantern.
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
    u32::try_from(*n).ok().filter(|n| *n <= settings().capacity)
}

// The Fabric lantern delegates to Create's single-tank contained-fluid
// tooltip. Use the validated saved tank, never a live mutation or XP query.
fn tooltip(data: &Tag) -> Option<serde_json::Value> {
    use serde_json::json;

    let stored = amount(data)?;
    let capacity = settings().capacity;
    let mut lines = vec![json!({"parts":[{
        "key":"create.gui.goggles.fluid_container", "fallback":"Fluid Container Info:", "color":0xffffff
    }]})];
    let mb = |color: u32| json!({"key":"create.generic.unit.millibuckets", "fallback":"mB", "color":color});
    if stored == 0 {
        lines.push(json!({"indent":1,"parts":[
            {"key":"create.gui.goggles.fluid_container.capacity","fallback":"Capacity: ","color":0xaaaaaa},
            {"number":capacity,"color":0xffaa00}, {"text":" ","color":0xffaa00}, mb(0xffaa00)
        ]}));
    } else {
        lines.push(json!({"indent":1,"parts":[{
            "key":"fluid.create_enchantment_industry.experience","fallback":"Liquid Experience","color":0xaaaaaa
        }]}));
        lines.push(json!({"indent":1,"parts":[
            {"number":stored,"color":0xffaa00}, {"text":" ","color":0xffaa00}, mb(0xffaa00),
            {"text":" / ","color":0x555555}, {"number":capacity,"color":0x555555},
            {"text":" ","color":0x555555}, mb(0x555555)
        ]}));
    }
    Some(json!({"lines":lines}))
}

unsafe extern "C" fn read_tooltip(context: *const Context, sink: abi::Sink) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the host supplies the borrowed, size-prefixed provider context.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if context.size < size_of::<Context>() || context.incarnation == 0 {
            return false;
        }
        // SAFETY: the canonical NBT is borrowed for this synchronous invocation.
        let Ok(data) = fastnbt::from_bytes::<Tag>(unsafe { context.nbt.bytes() }) else {
            return false;
        };
        let Some(rows) = tooltip(&data) else {
            return false;
        };
        let Ok(bytes) = serde_json::to_vec(&rows) else {
            return false;
        };
        // SAFETY: the supplied sink copies the document before returning.
        unsafe { block_tooltips::emit(sink, &bytes) }
    }))
    .unwrap_or(false)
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
    light_for(amount, settings().capacity)
}

fn light_for(amount: u32, capacity: u32) -> u32 {
    // The released Fabric tank computes light from its raw transfer units.
    let raw = |mb| (u64::from(mb) * 81) as f32;
    ((raw(amount) / raw(capacity) * 15.0) as u32).min(15)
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
    let settings = settings();
    let (min, max) = bounds(pos, 0.5);
    let ids = entities.entities_matching(world, min, max, 0, 0);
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
                .min(settings.rate)
                .min(settings.capacity - stored);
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
    let capacity = settings().capacity;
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
    force: f64,
) -> Option<[f64; 3]> {
    if motion.iter().map(|v| v * v).sum::<f64>() > 0.25 {
        return None;
    }
    let delta = std::array::from_fn::<_, 3, _>(|i| center[i] - position[i]);
    let squared = delta.iter().map(|v| v * v).sum::<f64>();
    if squared < 1e-8 || !squared.is_finite() {
        return None;
    }
    Some(std::array::from_fn(|i| {
        motion[i] + delta[i] * force / squared
    }))
}

fn pull(world: World<'_>, pos: Pos, entities: Entities) {
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    pull_at(world, center, entities);
}

fn pull_at(world: World<'_>, center: [f64; 3], entities: Entities) {
    let settings = settings();
    let radius = 1.0 + f64::from(settings.radius);
    let (min, max) = (center.map(|v| v - radius), center.map(|v| v + radius));
    for id in entities.entities_matching(world, min, max, 0, 0) {
        entities.with_entity(world, id, |entity| {
            if !matches!(
                entity.type_id(),
                "experience_orb" | "minecraft:experience_orb"
            ) {
                return;
            }
            let Some(view) = entity.view() else { return };
            if let Some(motion) = attraction(center, view.position, view.motion, settings.force) {
                entity.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
}

fn tick_mounted(
    world: World<'_>,
    center: [f64; 3],
    storage: &mut create_mounted_fluid::Storage<'_>,
) {
    let Some((&entities, (&xp, (&mobs, &effects)))) = ENTITIES
        .get()
        .zip(EXPERIENCE.get().zip(MOBS.get().zip(EFFECTS.get())))
    else {
        return;
    };
    let settings = settings();
    if world.game_time().is_some_and(|t| t % 10 == 0) {
        let ids = entities.entities_matching(
            world,
            center.map(|v| v - 1.0),
            center.map(|v| v + 1.0),
            0,
            0,
        );
        // The released actor offers the players' combined intake once, then
        // distributes the accepted amount in query order.
        let players: Vec<_> = ids
            .iter()
            .filter_map(|&id| {
                entities
                    .with_entity(world, id, |entity| {
                        let player = entity.as_player()?;
                        if entity.flags() & abi::ENTITY_ALIVE == 0
                            || !matches!(mobs.game_mode(entity), Some(0..=2))
                        {
                            return None;
                        }
                        let balance = xp.balance(&player)?;
                        let offer = u32::try_from(balance).ok()?.min(settings.rate);
                        (offer != 0).then_some((id, balance, offer))
                    })
                    .flatten()
            })
            .collect();
        let offer = players
            .iter()
            .fold(0u32, |sum, (_, _, amount)| sum.saturating_add(*amount))
            .min(i32::MAX as u32);
        let mut remaining = storage.fill(XP, offer, true);
        let mut debits = Vec::new();
        for (id, balance, offer) in players {
            let moved = remaining.min(offer);
            if moved == 0 {
                break;
            }
            if entities.with_entity(world, id, |entity| {
                entity
                    .as_player()
                    .is_some_and(|player| xp.compare(&player, balance, -(moved as i32)))
            }) == Some(true)
            {
                remaining -= moved;
                debits.push((id, balance, moved));
            }
        }
        let debited: u32 = debits.iter().map(|(_, _, moved)| *moved).sum();
        let mut refund = debited - storage.fill(XP, debited, false);
        for (id, balance, moved) in debits.into_iter().rev() {
            let amount = refund.min(moved);
            if amount == 0 {
                break;
            }
            if entities.with_entity(world, id, |entity| {
                entity.as_player().is_some_and(|player| {
                    xp.compare(&player, balance - moved as i32, amount as i32)
                })
            }) != Some(true)
            {
                moddedmc_api::error("Mounted Experience Lantern failed to restore player XP");
            }
            refund -= amount;
        }
        for id in ids {
            let result = entities.with_entity(world, id, |entity| {
                let expected = effects.experience_orb_snapshot(entity)?;
                let position = entity.view()?.position;
                let moved = storage.fill(XP, expected.total.min(i32::MAX as u64) as u32, true);
                if moved == 0 {
                    return Some((position, 0, false));
                }
                if !effects.debit_experience_orb(entity, expected, u64::from(moved)) {
                    return None;
                }
                let accepted = storage.fill(XP, moved, false);
                Some((
                    position,
                    moved - accepted,
                    u64::from(accepted) == expected.total,
                ))
            });
            if let Some(Some((position, refund, complete))) = result {
                if refund != 0 && mobs.award_experience(world, position, refund) != Some(true) {
                    moddedmc_api::error("Mounted Experience Lantern failed to restore orb XP");
                }
                if !complete {
                    break;
                }
            }
        }
    }
    if settings.pull {
        pull_at(world, center, entities);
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
    let Some((&entities, (&xp, (&mobs, &effects)))) = ENTITIES
        .get()
        .zip(EXPERIENCE.get().zip(MOBS.get().zip(EFFECTS.get())))
    else {
        return;
    };
    let due = world.game_time().is_some_and(|t| t % 10 == 0);
    let settings = settings();
    loaded.retain(|&pos| {
        let Some((old, data, stored)) = load(world, pos) else {
            return world
                .entity_snapshot(pos)
                .is_some_and(|s| is_state(s.state));
        };
        if kind(old.state).is_some_and(|(_, l)| l != light(stored)) {
            commit(world, pos, &old, &data, stored);
        }
        if due && stored < settings.capacity {
            drain(world, pos, entities, xp, mobs, effects);
        }
        if settings.pull {
            pull(world, pos, entities);
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_orientation_matches_each_released_shape_axis() {
        let directions = [
            [0., -1., 0.],
            [0., 1., 0.],
            [0., 0., -1.],
            [0., 0., 1.],
            [-1., 0., 0.],
            [1., 0., 0.],
        ];
        for (face, expected) in directions.into_iter().enumerate() {
            let [x, y, z, w] = display_orientation(face);
            let actual = [
                2. * (x * y - z * w),
                1. - 2. * (x * x + z * z),
                2. * (y * z + x * w),
            ];
            assert!((x * x + y * y + z * z + w * w - 1.).abs() < 1e-6);
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-6);
            }
        }
    }
    #[test]
    fn mounted_orientation_matches_right_handed_body_rotation() {
        assert_eq!(rotated_face(5, 1, 1), Some(2)); // east -> north
        assert_eq!(rotated_face(1, 0, 1), Some(3)); // up -> south
        assert_eq!(rotated_face(1, 2, 1), Some(4)); // up -> west
        for axis in 0..3 {
            for face in 0..6 {
                let next = rotated_face(face, axis, 1).unwrap();
                assert_eq!(rotated_face(next, axis, 3), Some(face));
            }
        }
        assert_eq!(rotated_face(0, 3, 0), None);
        assert_eq!(rotated_face(0, 0, 4), None);
    }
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
    fn goggles_report_capacity_and_live_amount_without_mutating_tank() {
        let mut tag = Tag::new();
        let empty = tooltip(&tag).unwrap();
        assert_eq!(empty["lines"][1]["parts"][1]["number"], DEFAULT.capacity);
        set_amount(&mut tag, 750);
        let before = tag.clone();
        let full = tooltip(&tag).unwrap();
        assert_eq!(
            full["lines"][1]["parts"][0]["fallback"],
            "Liquid Experience"
        );
        assert_eq!(full["lines"][2]["parts"][0]["number"], 750);
        assert_eq!(full["lines"][2]["parts"][4]["number"], DEFAULT.capacity);
        assert_eq!(tag, before);
        set_amount(&mut tag, 1001);
        assert!(tooltip(&tag).is_none());
    }
    #[test]
    fn pull_matches_inverse_distance_and_speed_limit() {
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.; 3], DEFAULT.force),
            Some([-0.0375, 0., 0.])
        );
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.51, 0., 0.], DEFAULT.force),
            None
        );
        assert_eq!(attraction([0.; 3], [0.; 3], [0.; 3], DEFAULT.force), None);
        assert_eq!(
            attraction([0.; 3], [2., 0., 0.], [0.; 3], 0.25),
            Some([-0.125, 0., 0.])
        );
    }
    #[test]
    fn released_settings_bounds_and_capacity_relative_light() {
        let configured = parse_settings(&serde_json::json!({
            "experienceLanternFluidCapacity": 2000,
            "experienceLanternDrainRate": 7,
            "experienceLanternPullToggle": false,
            "experienceLanternPullRadius": 3,
            "experienceLanternPullForceMultiplier": 0.25,
        }));
        assert_eq!(configured.capacity, 2000);
        assert_eq!(configured.rate, 7);
        assert!(!configured.pull);
        assert_eq!(configured.radius, 3);
        assert_eq!(configured.force, 0.25);
        assert_eq!(
            [0, 133, 134, 1000, 2000].map(|n| light_for(n, configured.capacity)),
            [0, 0, 1, 7, 15]
        );
        let invalid = parse_settings(&serde_json::json!({
            "experienceLanternFluidCapacity": 99,
            "experienceLanternDrainRate": 0,
            "experienceLanternPullRadius": -1,
            "experienceLanternPullForceMultiplier": 0.6,
        }));
        assert_eq!(invalid.capacity, DEFAULT.capacity);
        assert_eq!(invalid.rate, DEFAULT.rate);
        assert_eq!(invalid.radius, DEFAULT.radius);
        assert_eq!(invalid.force, DEFAULT.force);
    }
}
