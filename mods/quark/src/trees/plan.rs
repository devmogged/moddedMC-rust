//! Quark's multi-tier Ancient tree and vanilla fancy trunk used by Blossom trees.
use std::collections::{HashMap, HashSet};

use moddedmc_api::{
    Pos,
    content::{BlockUpdate, UPDATE_ALL, UPDATE_KNOWN_SHAPE},
};

use super::{Family, Random, States, Terrain};
use crate::{CONTENT, adjacent};

struct Shape {
    logs: Vec<(Pos, usize)>,
    crowns: Vec<Pos>,
}

fn straight(origin: Pos, height: i32) -> Shape {
    let mut shape = Shape {
        logs: Vec::new(),
        crowns: Vec::new(),
    };
    for y in (0..=height).rev() {
        let pos = origin.offset(0, y, 0);
        shape.logs.push((pos, 1));
        // MultiFoliageStraightTrunkPlacer skips five logs after each crown.
        if (height - y) % 6 == 0 && shape.crowns.len() < 3 {
            shape.crowns.push(pos);
        }
    }
    shape
}

// FancyTrunkPlacer samples the longest axis in unit steps. The log's axis
// follows displacement from the start, including the vertical first cell.
fn limb(start: Pos, end: Pos) -> impl Iterator<Item = (Pos, usize)> {
    let (x, y, z) = (end.x - start.x, end.y - start.y, end.z - start.z);
    let steps = x.abs().max(y.abs()).max(z.abs());
    let slope = |d: i32| d as f32 / steps.max(1) as f32;
    let (dx, dy, dz) = (slope(x), slope(y), slope(z));
    (0..=steps).map(move |i| {
        let at = |s: f32| (0.5 + i as f32 * s).floor() as i32;
        let (x, z) = (at(dx), at(dz));
        let axis = if x == 0 && z == 0 {
            1
        } else if x.abs() >= z.abs() {
            0
        } else {
            2
        };
        (start.offset(x, at(dy), z), axis)
    })
}

fn fancy(
    origin: Pos,
    clipped: i32,
    free: impl Fn(Pos) -> bool,
    rng: &mut Random<'_>,
) -> Option<Shape> {
    let height = clipped + 2;
    let trunk = origin.offset(0, (0.618 * f64::from(height)).floor() as i32, 0);
    let mut branches = vec![(trunk, origin.offset(0, height - 5, 0))];
    let half = height as f32 / 2.0;
    for y in (0..=height - 5).rev() {
        if (y as f32) < height as f32 * 0.3 {
            break;
        }
        let adjacent = half - y as f32;
        let width = (half * half - adjacent * adjacent).sqrt() * 0.5;
        let radius = f64::from(width) * (f64::from(rng.float()?) + 0.328);
        let angle = f64::from(rng.float()? * 2.0) * std::f64::consts::PI;
        let dx = (radius * angle.sin() + 0.5).floor() as i32;
        let dz = (radius * angle.cos() + 0.5).floor() as i32;
        let tip = origin.offset(dx, y - 1, dz);
        if !(0..=5).all(|h| free(tip.offset(0, h, 0))) {
            continue;
        }
        let slope = f64::from(dx * dx + dz * dz).sqrt() * 0.381;
        let base = Pos {
            y: trunk.y.min((f64::from(tip.y) - slope) as i32),
            ..origin
        };
        if base == tip || limb(base, tip).all(|(pos, _)| free(pos)) {
            branches.push((base, tip));
        }
    }
    let mut shape = Shape {
        logs: limb(origin, trunk).collect(),
        crowns: Vec::new(),
    };
    for (base, tip) in branches {
        if f64::from(base.y - origin.y) >= f64::from(height) * 0.2 {
            if base != tip {
                shape.logs.extend(limb(base, tip));
            }
            shape.crowns.push(tip);
        }
    }
    Some(shape)
}

fn canopy(center: Pos, radius: i32, ancient: bool, mut place: impl FnMut(Pos)) {
    let (offset, height) = if ancient { (-3, 2) } else { (1, 4) };
    for row in 0..=height {
        let r = radius + i32::from(row != 0 && row != height);
        for dx in -r..=r {
            for dz in -r..=r {
                // FancyFoliagePlacer measures from the far corner of the cell.
                if (2 * dx.abs() + 1).pow(2) + (2 * dz.abs() + 1).pow(2) <= 4 * r * r {
                    place(center.offset(dx, offset - row, dz));
                }
            }
        }
    }
}

fn update(position: Pos, state: u32) -> BlockUpdate {
    BlockUpdate {
        position,
        state,
        flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
    }
}

fn support_leaves(
    changes: &mut [BlockUpdate],
    logs: HashSet<Pos>,
    mut leaves: HashMap<Pos, (usize, usize)>,
    states: &States,
) {
    // Fill from all logs together. Unsupported leaves retain distance seven.
    let mut frontier: Vec<_> = logs.into_iter().collect();
    for pair in &states.leaves[..6] {
        let mut next = Vec::new();
        for pos in frontier {
            for neighbor in (0..6).filter_map(|face| adjacent(pos, face)) {
                if let Some((index, wet)) = leaves.remove(&neighbor) {
                    changes[index].state = pair[wet];
                    next.push(neighbor);
                }
            }
        }
        frontier = next;
    }
}

pub(super) fn tree(
    family: &Family,
    terrain: &Terrain,
    origin: Pos,
    (bottom, top): (i32, i32),
    read: impl Fn(Pos) -> Option<u32>,
    rng: &mut Random<'_>,
) -> Option<Vec<BlockUpdate>> {
    let ancient = family.ancient();
    let states = family.states()?;
    let (a, b) = if ancient { (5, 7) } else { (11, 11) };
    let height = family.base_height() + rng.int(a)? + rng.int(b)?;
    let radius = if ancient { 2 + rng.int(3)? } else { 3 };
    if origin.y <= bottom || origin.y + height + 1 > top {
        return None;
    }
    let state = |p| terrain.sampling.terrain_state(read(p)?);
    let soil = origin.offset(0, -1, 0);
    let ground = state(soil)?.default_state;
    if !terrain.soils.contains(&ground) {
        return None;
    }
    let free = |p| {
        p == origin
            || state(p).is_some_and(|s| {
                s.air
                    || terrain.replaceable.contains(&s.default_state)
                    || terrain.logs.contains(&s.default_state)
            })
    };
    let clipped = (0..=height + 1)
        .find(|&y| !free(origin.offset(0, y, 0)))
        .map_or(height, |y| y - 2);
    if clipped < 4 {
        return None;
    }
    let shape = if ancient {
        straight(origin, clipped)
    } else {
        fancy(origin, clipped, free, rng)?
    };
    let mut changes = Vec::new();
    if [terrain.grass, terrain.mycelium, terrain.farmland].contains(&ground) {
        changes.push(update(soil, terrain.dirt));
    }
    let mut logs = HashSet::new();
    for (pos, axis) in shape.logs {
        if logs.contains(&pos) {
            continue;
        }
        let Some(old) = state(pos) else { continue };
        if pos == origin || old.air || terrain.replaceable.contains(&old.default_state) {
            changes.push(update(pos, states.log[axis]));
            logs.insert(pos);
        } else if old.default_state == states.log[1] {
            // A neighboring slice may already contain part of this trunk.
            logs.insert(pos);
        }
    }
    let mut leaves = HashMap::new();
    let mut leaf = |pos: Pos, air_only: bool| {
        if logs.contains(&pos) || leaves.contains_key(&pos) {
            return;
        }
        let Some(id) = read(pos) else { return };
        let Some(old) = terrain.sampling.terrain_state(id) else {
            return;
        };
        if !old.air && (air_only || !terrain.replaceable.contains(&old.default_state)) {
            return;
        }
        if terrain.leaves.contains(&old.default_state)
            && CONTENT
                .get()
                .and_then(|c| c.describe_state(id))
                .is_some_and(|s| s.contains("persistent=true"))
        {
            return;
        }
        let wet = usize::from(old.water_source);
        leaves.insert(pos, (changes.len(), wet));
        changes.push(update(pos, states.leaves[6][wet]));
    };
    for crown in shape.crowns {
        canopy(crown, radius, ancient, |pos| leaf(pos, false));
    }
    if ancient && let Some(top) = logs.iter().max_by_key(|p| p.y) {
        for pos in (1..6).filter_map(|face| adjacent(*top, face)) {
            leaf(pos, true);
        }
    }
    support_leaves(&mut changes, logs, leaves, states);
    // World::write validates a maximum of 4096 updates in a single call.
    (changes.len() <= 4096).then_some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_generation::JavaRandom;

    #[test]
    fn fancy_tree_matches_java_above_and_below_zero() {
        // Java 26.3 FancyTrunkPlacer + FancyFoliagePlacer with Quark's providers.
        // Truncating the absolute branch base changes which low branches survive.
        for (y, axes, leaves, tip) in [
            (80, [15, 19, 26], 1291, Pos { x: 3, y: 87, z: -2 }),
            (
                -30,
                [17, 19, 29],
                1334,
                Pos {
                    x: 2,
                    y: -24,
                    z: -4,
                },
            ),
        ] {
            let mut random = JavaRandom::new(31415926);
            let height = 8 + random.next_int(11) + random.next_int(11);
            let Some(shape) = fancy(
                Pos { x: 0, y, z: 0 },
                height,
                |_| true,
                &mut Random::Decoration(random),
            ) else {
                unreachable!("decoration has a complete random stream")
            };
            assert_eq!(shape.crowns.last(), Some(&tip));
            let mut occupied = HashSet::new();
            let mut logs = [0; 3];
            for (pos, axis) in shape.logs {
                if occupied.insert(pos) {
                    logs[axis] += 1;
                }
            }
            assert_eq!(logs, axes);
            let start = occupied.len();
            for pos in shape.crowns {
                canopy(pos, 3, false, |p| {
                    occupied.insert(p);
                });
            }
            assert_eq!(occupied.len() - start, leaves);
        }
    }
}
