//! Fabric 2.5.4 ExperienceLightningCharger: convert the struck XP block,
//! then propagate along bounded random walks through ordinary XP blocks.
use crate::enchanting::LegacyRandom;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{BlockUpdate, Content, UNLOADED_STATE, UPDATE_ALL, World, WorldExtension},
    effects::{self, Effects},
    lightning::{self, Lightning},
    tags::{self, Tags},
};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    sync::OnceLock,
};

const MARKER: u64 = u64::from_be_bytes(*b"CEIXP001");
const RODS: &str = "forge:lightning_rods";
static API: OnceLock<(Content, Lightning, Tags, Effects)> = OnceLock::new();
static CHANCE: OnceLock<f64> = OnceLock::new();

fn chance(value: &serde_json::Value) -> f64 {
    value["regularLightningStrikeTransformXpBlockChance"]
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .unwrap_or(1.0)
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    let _ = API.set((
        content,
        lightning::require()?,
        tags::require()?,
        effects::require()?,
    ));
    let path = moddedmc_api::data_dir().join("processing.json");
    let value = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => chance(&value),
            Err(error) => {
                moddedmc_api::warn(&format!("Invalid CEI processing config: {error}"));
                1.0
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 1.0,
        Err(error) => {
            moddedmc_api::warn(&format!("Cannot read CEI processing config: {error}"));
            1.0
        }
    };
    let _ = CHANCE.set(value);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    API.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .1
        .on_first_strike(registry, on_strike)
}

fn read(world: World<'_>, position: Pos) -> Option<u32> {
    let mut state = [UNLOADED_STATE];
    (world.read(&[position], &mut state) && state[0] != UNLOADED_STATE).then_some(state[0])
}

fn offset(position: Pos, delta: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: position.x.checked_add(delta[0])?,
        y: position.y.checked_add(delta[1])?,
        z: position.z.checked_add(delta[2])?,
    })
}

fn strike_position(position: [f64; 3]) -> Pos {
    Pos {
        x: position[0].floor() as i32,
        y: (position[1] - 1.0e-6).floor() as i32,
        z: position[2].floor() as i32,
    }
}

fn rod_support(selector: &str) -> [i32; 3] {
    let facing = selector
        .split_once('[')
        .and_then(|(_, props)| props.strip_suffix(']'))
        .and_then(|props| props.split(',').find_map(|p| p.strip_prefix("facing=")));
    match facing {
        Some("down") => [0, 1, 0],
        Some("north") => [0, 0, 1],
        Some("south") => [0, 0, -1],
        Some("east") => [-1, 0, 0],
        Some("west") => [1, 0, 0],
        _ => [0, -1, 0],
    }
}

/// The release targets the top motion-blocking block only in dimensions
/// with skylight and no ceiling. The outer None means unavailable world data;
/// Some(None) means the dimension explicitly has no lightning target.
pub(super) fn strike_target(world: World<'_>, source: Pos) -> Option<Option<Pos>> {
    let flags = API.get()?.1.dimension_flags(world);
    if !flags.skylight || flags.ceiling {
        return Some(None);
    }
    Some(Some(Pos {
        y: world
            .surface_height(
                source.x,
                source.z,
                moddedmc_api::abi::heightmap::MOTION_BLOCKING,
            )?
            .checked_sub(1)?,
        ..source
    }))
}

/// Prefer a surface native rod POI; the release's fallback scans loaded
/// columns for tagged surface blocks, closest horizontal distance first.
pub(super) fn redirect(world: World<'_>, target: Pos) -> Option<Option<Pos>> {
    let &(content, lightning, tags, _) = API.get()?;
    let surface = |x, z| {
        world
            .surface_height(x, z, moddedmc_api::abi::heightmap::WORLD_SURFACE)
            .and_then(|y| y.checked_sub(1))
    };
    if let Some(rod) = lightning
        .rods(world, target, 128)?
        .into_iter()
        .find(|rod| surface(rod.x, rod.z) == Some(rod.y))
    {
        return Some(Some(rod));
    }
    let ids = tags.values("block", RODS)?;
    if ids.is_empty() {
        return Some(None);
    }
    let mut closest = None;
    let mut best = i32::MAX;
    for dx in -128i32..=128 {
        for dz in -128i32..=128 {
            let distance = dx * dx + dz * dz;
            if distance > 128 * 128 || distance >= best {
                continue;
            }
            let Some(mut pos) = offset(target, [dx, 0, dz]) else {
                continue;
            };
            let Some(y) = surface(pos.x, pos.z) else {
                continue;
            };
            pos.y = y;
            let Some(selector) = read(world, pos).and_then(|state| content.describe_state(state))
            else {
                continue;
            };
            if ids
                .iter()
                .any(|id| id == selector.split('[').next().unwrap_or(&selector))
            {
                closest = Some(pos);
                best = distance;
            }
        }
    }
    Some(closest)
}

pub(super) fn spawn(world: World<'_>, target: Pos) -> bool {
    API.get().is_some_and(|api| {
        api.1.spawn(
            world,
            [
                f64::from(target.x) + 0.5,
                f64::from(target.y) + 1.0,
                f64::from(target.z) + 0.5,
            ],
            MARKER,
        )
    })
}

fn on_strike(world: World<'_>, position: [f64; 3], marker: Option<u64>) {
    let Some(&(content, _, tags, effects)) = API.get() else {
        return;
    };
    let mut random = LegacyRandom::new(RandomState::new().build_hasher().finish() as i64);
    if marker != Some(MARKER)
        && random.bounded(1 << 24) as f64 / f64::from(1 << 24) > *CHANCE.get().unwrap_or(&1.0)
    {
        return;
    }
    let (Some(ordinary), Some(charged)) = (
        content.state("create:experience_block"),
        content.state("create_enchantment_industry:super_experience_block"),
    ) else {
        return;
    };
    let mut target = strike_position(position);
    if let Some(selector) = read(world, target).and_then(|state| content.describe_state(state)) {
        let block = selector.split('[').next().unwrap_or(&selector);
        if tags.contains("block", RODS, block) {
            let Some(support) = offset(target, rod_support(&selector)) else {
                return;
            };
            target = support;
        }
    }
    let mut charge = |pos: Pos, spark: bool| {
        if !world.compare_transition(
            BlockUpdate {
                position: pos,
                state: charged,
                flags: UPDATE_ALL,
            },
            ordinary,
            None,
        ) {
            return false;
        }
        if spark {
            // The release uses level event 3002. The current effects interface
            // exposes its electric-spark particle, not that level-event packet.
            effects.particles(
                world,
                "minecraft:electric_spark",
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ],
                [0.5; 3],
                0.0,
                10,
            );
        }
        true
    };
    if charge(target, false) {
        walk(target, &mut random, &mut charge);
    }
}

fn walk(origin: Pos, random: &mut LegacyRandom, charge: &mut impl FnMut(Pos, bool) -> bool) {
    for _ in 0..3 + random.bounded(3) {
        let mut current = origin;
        for _ in 0..1 + random.bounded(8) {
            let next = (0..10).find_map(|_| {
                let pos = offset(current, std::array::from_fn(|_| random.bounded(3) - 1))?;
                charge(pos, true).then_some(pos)
            });
            let Some(next) = next else { break };
            current = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn strike_targets_follow_rod_facing_and_vanilla_floor() {
        assert_eq!(
            strike_position([4.5, 101.0, -1.5]),
            Pos {
                x: 4,
                y: 100,
                z: -2
            }
        );
        assert_eq!(
            rod_support("minecraft:lightning_rod[facing=east,powered=true,waterlogged=false]"),
            [-1, 0, 0]
        );
        assert_eq!(
            rod_support("minecraft:lightning_rod[facing=down]"),
            [0, 1, 0]
        );
        assert_eq!(rod_support("example:rod"), [0, -1, 0]);
    }

    #[test]
    fn propagation_never_recharges_or_jumps_over_non_xp() {
        let origin = Pos { x: 0, y: 0, z: 0 };
        let mut available = HashSet::new();
        for x in -2..=2 {
            for y in -2..=2 {
                for z in -2..=2 {
                    available.insert(Pos { x, y, z });
                }
            }
        }
        available.remove(&origin);
        let distant = Pos { x: 20, y: 0, z: 0 };
        available.insert(distant);
        let mut converted = 0;
        walk(origin, &mut LegacyRandom::new(9), &mut |pos, spark| {
            assert!(spark);
            if available.remove(&pos) {
                converted += 1;
                true
            } else {
                false
            }
        });
        assert!((1..=40).contains(&converted));
        assert!(available.contains(&distant));
    }
}
