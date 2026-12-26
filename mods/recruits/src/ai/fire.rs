//! Recruits 1.15.2 FleeFire. The goal samples exposed columns, not the
//! recruit's burning flag. It does not own or rewrite the recruit's order.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    content::{Content, UNLOADED_STATE, World},
    entities::Entity,
    mob_ai::goal_phase,
};

use crate::{CONTENT, MOB_AI};

const ATTEMPTS: usize = 15;
const DEPTH: usize = 5; // From three above the feet through the support block.

struct States {
    air: [u32; 3],
    hot: Vec<u32>,
}

impl States {
    fn resolve(content: Content) -> Option<Self> {
        let air = [
            content.state("minecraft:air")?,
            content.state("minecraft:cave_air")?,
            content.state("minecraft:void_air")?,
        ];
        // NeoForge 1.21.1 IBlockExtension.isBurning defaults to ordinary
        // fire and lava. Include every age, attachment and flowing level,
        // without assuming consecutive host state IDs.
        let mut hot = Vec::with_capacity(528);
        for age in 0..16 {
            hot.push(content.state(&format!("minecraft:lava[level={age}]"))?);
            for mask in 0..32 {
                let [east, north, south, up, west] = [1, 2, 4, 8, 16].map(|bit| mask & bit != 0);
                hot.push(content.state(&format!(
                    "minecraft:fire[age={age},east={east},north={north},south={south},up={up},west={west}]"
                ))?);
            }
        }
        hot.sort_unstable();
        Some(Self { air, hot })
    }
}

// The source uses a fresh java.util.Random, not the world's gameplay stream.
// Seed its nextInt(4) draws locally for repeatable trials. The Java origin is
// truncated toward zero (not floored) even at negative coordinates.
fn samples(position: [f64; 3], mut seed: u64) -> [Pos; ATTEMPTS] {
    let mut offset = || {
        seed = seed.wrapping_mul(0x5deece66d).wrapping_add(11) & ((1 << 48) - 1);
        (seed >> 46) as i32 - 2
    };
    let [x, y, z] = position.map(|value| value as i32);
    std::array::from_fn(|_| Pos {
        x: x.saturating_add(offset()),
        y: y.saturating_add(3),
        z: z.saturating_add(offset()),
    })
}

fn exposed(
    states: &States,
    samples: [Pos; ATTEMPTS],
    mut read: impl FnMut(&[Pos], &mut [u32]) -> bool,
) -> Option<Pos> {
    // Coalesce repeated samples and read the common case in one ABI call.
    // Preserve draw order, since the first hit determines the direction.
    let mut cells = [Pos::default(); ATTEMPTS * DEPTH];
    let mut count = 0;
    let mut seen = 0_u16;
    for top in samples {
        let bit = 1 << ((top.x & 3) * 4 + (top.z & 3));
        if seen & bit == 0 {
            seen |= bit;
            for dy in 0..DEPTH as i32 {
                cells[count] = Pos {
                    y: top.y.saturating_sub(dy).max(top.y.min(1)),
                    ..top
                };
                count += 1;
            }
        }
    }
    let mut ids = [UNLOADED_STATE; ATTEMPTS * DEPTH];
    if !read(&cells[..count], &mut ids[..count]) {
        return None;
    }
    for (column, values) in cells[..count]
        .as_chunks::<DEPTH>()
        .0
        .iter()
        .zip(ids.as_chunks::<DEPTH>().0)
    {
        let mut bottom = column[DEPTH - 1];
        let mut surface = column
            .iter()
            .copied()
            .zip(values.iter().copied())
            .find(|(_, id)| !states.air.contains(id));
        // A pit or overhang can put the exposed surface below the usual
        // support layer. Never look through an unloaded or solid cell.
        while surface.is_none() && bottom.y > 1 {
            let mut deeper = [Pos::default(); 16];
            let n = deeper.len().min((bottom.y - 1) as usize);
            for cell in &mut deeper[..n] {
                bottom.y -= 1;
                *cell = bottom;
            }
            let mut values = [UNLOADED_STATE; 16];
            if !read(&deeper[..n], &mut values[..n]) {
                return None;
            }
            surface = deeper
                .into_iter()
                .zip(values)
                .take(n)
                .find(|(_, id)| !states.air.contains(id));
        }
        if let Some((pos, id)) = surface
            && states.hot.binary_search(&id).is_ok()
        {
            return Some(pos);
        }
    }
    None
}

fn destination(position: [f64; 3], hot: Pos) -> [f64; 3] {
    let from = [hot.x, hot.y, hot.z].map(f64::from);
    let distance = super::distance_squared(position, from).sqrt();
    if distance < 1e-4 {
        return position;
    }
    std::array::from_fn(|i| position[i] + (position[i] - from[i]) * (4.0 / distance))
}

fn escape(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    static STATES: OnceLock<Option<States>> = OnceLock::new();
    let states = STATES
        .get_or_init(|| States::resolve(*CONTENT.get()?))
        .as_ref()?;
    let position = mob.view()?.position;
    let seed = (mob.id() as u64).rotate_left(32)
        ^ moddedmc_api::tick_count().wrapping_mul(0x9e3779b97f4a7c15);
    let hot = exposed(states, samples(position, seed), |pos, ids| {
        world.read(pos, ids)
    })?;
    Some(destination(position, hot))
}

pub(super) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::TICK | goal_phase::STOP => {
            let target = (phase == goal_phase::TICK)
                .then(|| escape(world, mob))
                .flatten();
            if let Some(target) = target {
                super::runtime().entry(mob.id()).or_default().fleeing = true;
                if let Some(ai) = MOB_AI.get() {
                    let _ = ai.walk_to(mob, target, 1.15);
                }
            } else if let Some(rt) = super::runtime().get_mut(&mob.id()) {
                rt.fleeing = false;
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Registered state IDs need not be adjacent; both hot states below
    // represent variants, not a default state range.
    fn states() -> States {
        States {
            air: [0, 3, 7],
            hot: vec![9, 23],
        }
    }

    #[test]
    fn sampled_columns_use_java_truncation_and_all_four_offsets() {
        let mut seen = 0u16;
        for seed in 0..16 {
            for p in samples([-1.9, 64.9, -3.1], seed) {
                assert_eq!(p.y, 67);
                assert!((-3..=0).contains(&p.x));
                assert!((-5..=-2).contains(&p.z));
                seen |= 1 << ((p.x + 3) * 4 + (p.z + 5));
            }
        }
        assert_eq!(seen, u16::MAX);
    }

    #[test]
    fn first_exposed_draw_wins_and_duplicates_do_not_reread_blocks() {
        let mut positions = [Pos { x: 0, y: 30, z: -1 }; ATTEMPTS];
        positions[1].x = 1;
        positions[2].x = 2;
        let mut calls = 0;
        let hot = exposed(&states(), positions, |cells, result| {
            calls += 1;
            assert_eq!(cells.len(), 3 * DEPTH);
            for (p, v) in cells.iter().zip(result) {
                *v = match (p.x, p.y) {
                    (0, 28) => 4, // stone covers lava
                    (0 | 1, 27) => 23,
                    (2, 30) => 9,
                    _ => 3,
                };
            }
            true
        });
        assert_eq!(hot, Some(Pos { x: 1, y: 27, z: -1 }));
        assert_eq!(calls, 1);
    }

    #[test]
    fn descent_respects_unloaded_cells_and_the_release_floor() {
        let samples = [Pos { x: 3, y: 37, z: 0 }; ATTEMPTS];
        for (barrier, hazard, expected) in
            [(None, 1, Some(1)), (Some(22), 21, None), (None, 0, None)]
        {
            let result = exposed(&states(), samples, |cells, out| {
                for (p, v) in cells.iter().zip(out) {
                    assert!(p.y >= 1);
                    *v = if Some(p.y) == barrier {
                        UNLOADED_STATE
                    } else if p.y == hazard {
                        9
                    } else {
                        7
                    };
                }
                true
            });
            assert_eq!(result.map(|p| p.y), expected);
        }
        assert_eq!(exposed(&states(), samples, |_, _| false), None);
    }

    #[test]
    fn a_low_initial_cell_is_sampled_without_descending_through_it() {
        for top in [-18, 0, 1] {
            let draws = [Pos { x: 3, y: top, z: 0 }; ATTEMPTS];
            for (initial, expected) in [(23, Some(top)), (0, None)] {
                let result = exposed(&states(), draws, |cells, out| {
                    assert!(cells.iter().all(|cell| cell.y == top));
                    out.fill(initial);
                    true
                });
                assert_eq!(result.map(|cell| cell.y), expected);
            }
        }
    }

    #[test]
    fn escape_uses_four_blocks_from_the_sampled_corner() {
        let point = Pos { x: 3, y: 10, z: 9 };
        assert_eq!(destination([3., 10., 9.], point), [3., 10., 9.]);
        assert_eq!(destination([4.5, 10., 9.], point), [8.5, 10., 9.]);
        let pos = [4.5, 11., 9.5];
        let to = destination(pos, point);
        assert!((super::super::distance_squared(to, pos) - 16.).abs() < 1e-10);
        assert!(to[1] > pos[1]);
    }
}
