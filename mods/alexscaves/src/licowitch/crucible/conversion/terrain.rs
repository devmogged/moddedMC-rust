//! Released Crucible terrain and quart-biome phases.
use std::collections::HashSet;

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos,
    abi::{BlockUpdate, UPDATE_ALL},
    content::World,
    tags, worldgen_lookup,
};

use super::{Nbt, TIME};
use crate::{CONTENT, neodymium::relative};

const RANGE: i32 = 6; // ceil(10.0 / 2) + 1, inclusive block coordinates
const HOPS: i32 = 10;
const WAVES: &str = "moddedmc:ConversionTerrainWave";

pub(super) struct Profile {
    pub(super) materials: [&'static str; 3],
    pub(super) sacrifice: &'static str,
}

pub(super) fn profile(world: World<'_>, biome: &str) -> Option<Profile> {
    if !worldgen_lookup::require()
        .ok()?
        .biomes(world)?
        .iter()
        .any(|id| id == biome)
    {
        return None;
    }
    Some(materials(biome))
}

pub(super) fn materials(biome: &str) -> Profile {
    let uniform = |base, sacrifice| Profile {
        materials: [base; 3],
        sacrifice,
    };
    // Released ACSurfaceRules nominate the base blocks for the caves; noisy
    // bands and the old dimension-specific surface engine can pick other layers.
    match biome {
        "alexscaves:magnetic_caves" => uniform("alexscaves:galena", "alexscaves:heart_of_iron"),
        "alexscaves:primordial_caves" => {
            uniform("alexscaves:limestone", "alexscaves:tectonic_shard")
        }
        "alexscaves:toxic_caves" => uniform("alexscaves:radrock", "alexscaves:nuclear_bomb"),
        "alexscaves:abyssal_chasm" => {
            uniform("alexscaves:abyssmarine", "alexscaves:enigmatic_engine")
        }
        "alexscaves:forlorn_hollows" => {
            uniform("alexscaves:guanostone", "alexscaves:pure_darkness")
        }
        "alexscaves:candy_cavity" => Profile {
            materials: [
                "alexscaves:block_of_frosted_chocolate",
                "alexscaves:block_of_chocolate",
                "alexscaves:block_of_chocolate",
            ],
            sacrifice: "alexscaves:sweet_tooth",
        },
        _ => {
            let tagged =
                |tag| tags::require().is_ok_and(|tags| tags.contains("worldgen/biome", tag, biome));
            if tagged("minecraft:is_nether") {
                uniform("minecraft:netherrack", "minecraft:netherite_ingot")
            } else if tagged("minecraft:is_end") {
                uniform("minecraft:end_stone", "minecraft:dragon_breath")
            } else {
                Profile {
                    materials: ["minecraft:grass_block", "minecraft:dirt", "minecraft:stone"],
                    sacrifice: "minecraft:diamond",
                }
            }
        }
    }
}

pub(super) fn pending(nbt: &Nbt) -> bool {
    matches!(nbt.get(WAVES), Some(Value::List(rows)) if !rows.is_empty())
}

pub(super) fn settle_pending(world: World<'_>, time: i32, nbt: &mut Nbt) {
    let Some(Value::List(rows)) = nbt.get_mut(WAVES) else {
        return;
    };
    rows.retain(|row| {
        let Value::IntArray(values) = row else {
            return false;
        };
        let [x, y, z, expected, next, due] = values.as_ref() else {
            return false;
        };
        if *due > time {
            return true;
        }
        let (Ok(expected), Ok(next)) = (u32::try_from(*expected), u32::try_from(*next)) else {
            return false;
        };
        let position = Pos {
            x: *x,
            y: *y,
            z: *z,
        };
        if eligible(world, position) != Some(expected) {
            return false;
        }
        world.compare_transition(
            BlockUpdate {
                position,
                state: next,
                flags: UPDATE_ALL,
            },
            expected,
            None,
        );
        false
    });
    if rows.is_empty() {
        nbt.remove(WAVES);
    }
}

pub(super) fn advance(world: World<'_>, center: Pos, biome: &str, time: i32, nbt: &mut Nbt) {
    settle_pending(world, time, nbt);
    if time < 20 || time.rem_euclid(10) != 0 {
        return;
    }
    let Some(content) = CONTENT.get() else {
        return;
    };
    let states = materials(biome).materials.map(|name| content.state(name));
    let mut seen = HashSet::new();
    let mut position = relative(center, 0);
    let mut staged = Vec::new();
    for i in 0..HOPS {
        let Some(old) = eligible(world, position) else {
            break;
        };
        seen.insert(position);
        if !states.contains(&Some(old)) {
            let open = |dy: usize| {
                world
                    .block_movement_properties(position.offset(0, dy as i32, 0))
                    .is_some_and(|cell| cell.replaceable)
            };
            let layer = if open(1) {
                0
            } else if open(2) {
                1
            } else {
                2
            };
            if let Some(next) = states[layer]
                && let (Ok(old), Ok(next)) = (i32::try_from(old), i32::try_from(next))
            {
                staged.push(Value::IntArray(IntArray::new(vec![
                    position.x,
                    position.y,
                    position.z,
                    old,
                    next,
                    time + 2 * i,
                ])));
            }
        }
        let candidates: Vec<_> = (0..6)
            .filter_map(|face| {
                let candidate = relative(position, face);
                if seen.contains(&candidate) || eligible(world, candidate).is_none() {
                    return None;
                }
                (face != 0 || world.random_int(3) == Some(0)).then_some(candidate)
            })
            .collect();
        let Some(i) = world
            .random_int(
                i32::try_from(candidates.len())
                    .ok()
                    .filter(|&n| n > 0)
                    .unwrap_or(1),
            )
            .and_then(|draw| usize::try_from(draw).ok())
        else {
            break;
        };
        let Some(next) = candidates.get(i) else {
            break;
        };
        position = *next;
    }
    if !staged.is_empty() {
        match nbt
            .entry(WAVES.into())
            .or_insert_with(|| Value::List(Vec::new()))
        {
            Value::List(rows) => rows.extend(staged),
            slot => *slot = Value::List(staged),
        }
        settle_pending(world, time, nbt);
    }
}

fn eligible(world: World<'_>, pos: Pos) -> Option<u32> {
    let flags = world.block_movement_properties(pos)?;
    if flags.replaceable || flags.has_block_entity {
        return None;
    }
    let state = world.block_state(pos)?;
    let description = CONTENT.get()?.describe_state(state)?;
    let id = description.split('[').next()?;
    if tags::require()
        .ok()?
        .contains("block", "alexscaves:unmovable", id)
    {
        return None;
    }
    Some(state)
}

fn read_biome<'a>(world: World<'_>, pos: Pos, mut names: &'a [String]) -> Option<&'a str> {
    // The loaded biome predicate uses the raw quart from the section;
    // OR groups let us identify unknown old samples in logarithmic tests.
    while names.len() > 1 {
        let (left, right) = names.split_at(names.len() / 2);
        names = if world.in_biome(pos, &left.join("|"))? {
            left
        } else {
            right
        };
    }
    let name = names.first()?.as_str();
    world.in_biome(pos, name).filter(|&yes| yes).map(|_| name)
}

pub(super) fn biome_at(world: World<'_>, pos: Pos) -> Option<String> {
    let names = worldgen_lookup::require().ok()?.biomes(world)?;
    read_biome(world, pos, &names).map(str::to_owned)
}

pub(super) fn finish(world: World<'_>, center: Pos, target: &str) -> bool {
    let Some(lookup) = worldgen_lookup::require().ok() else {
        return false;
    };
    let Some(names) = lookup.biomes(world) else {
        return false;
    };
    if !names.iter().any(|id| id == target) {
        return false;
    }
    let Some((bottom, top)) = lookup.height_bounds(world) else {
        return false;
    };
    let min = center.offset(-RANGE, -RANGE, -RANGE);
    let max = center.offset(RANGE, RANGE, RANGE);
    let mut plans = Vec::new();
    let mut previous: Option<&str> = None;
    for x in min.x.div_euclid(16)..=max.x.div_euclid(16) {
        for z in min.z.div_euclid(16)..=max.z.div_euclid(16) {
            for y in min.y.max(bottom).div_euclid(16)..=max.y.min(top - 1).div_euclid(16) {
                let corner = Pos {
                    x: x * 16,
                    y: y * 16,
                    z: z * 16,
                };
                let mut cells = [target; 64];
                for (i, cell) in cells.iter_mut().enumerate() {
                    let pos = corner.offset(
                        (i % 4) as i32 * 4,
                        (i / 16) as i32 * 4,
                        (i / 4 % 4) as i32 * 4,
                    );
                    if (min.x..=max.x).contains(&pos.x)
                        && (min.y..=max.y).contains(&pos.y)
                        && (min.z..=max.z).contains(&pos.z)
                    {
                        continue;
                    }
                    let cached = previous.filter(|name| world.in_biome(pos, name) == Some(true));
                    let Some(name) = cached.or_else(|| read_biome(world, pos, &names)) else {
                        return false;
                    };
                    previous = Some(name);
                    *cell = name;
                }
                plans.push((corner, cells));
            }
        }
    }
    // Don't reset a paid bowl until every affected loaded section can store the
    // change. Existing unselected quarts keep their real saved biome IDs.
    !plans.is_empty()
        && plans
            .iter()
            .all(|(pos, cells)| world.set_biome_section(*pos, cells))
}

pub(super) fn finish_pending(world: World<'_>, bowl: &mut Nbt) {
    let time = super::number(bowl, TIME);
    settle_pending(world, time, bowl);
    if pending(bowl) {
        bowl.insert(TIME.into(), Value::Int(time + 1));
    } else {
        bowl.remove(TIME);
    }
}
