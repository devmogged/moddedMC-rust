//! Egg-only reaction in the original noisy nuclear terrain sections.
//!
//! This reads the released cells in their original three-section cadence.
//! It does not generalize their resistance exception to other blocks.
use std::{
    cmp::Reverse,
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::UNLOADED_STATE,
    chunks::{self, ChunkTicket},
    content::World,
    entities::{self, Entity},
};

use crate::cave_eggs;
use crate::worldgen::{release_simplex_3d, release_smooth_min};

type Tickets = HashMap<[u8; 16], ChunkTicket>;
static TICKETS: LazyLock<Mutex<Tickets>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn release(id: &[u8; 16]) {
    let lease = TICKETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(id);
    drop(lease);
}

fn has_ticket(world: World<'_>, uuid: [u8; 16], origin: Pos, radius: u8) -> bool {
    let mut tickets = TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
    if tickets.contains_key(&uuid) {
        return true;
    }
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Ok(tickets_api) = chunks::require_tickets("alexscaves") else {
        return false;
    };
    let Some(ticket) = tickets_api.acquire(
        dimension,
        origin.x.div_euclid(16),
        origin.z.div_euclid(16),
        radius,
        true,
    ) else {
        return false;
    };
    tickets.insert(uuid, ticket);
    true
}

fn sections(radius: u8) -> &'static [[i32; 3]] {
    static SINGLE: OnceLock<Vec<[i32; 3]>> = OnceLock::new();
    static CHARGED: OnceLock<Vec<[i32; 3]>> = OnceLock::new();
    static BOMB: OnceLock<Vec<[i32; 3]>> = OnceLock::new();
    let storage = match radius {
        1 => &SINGLE,
        2 => &CHARGED,
        _ => &BOMB,
    };
    storage.get_or_init(|| {
        let r = i32::from(radius);
        let mut sections = Vec::new();
        for x in -r..=r {
            for y in -r..=r {
                for z in -r..=r {
                    sections.push([x, y, z]);
                }
            }
        }
        // Stable sort, then Java Stack.pop: equal Manhattan distances come
        // out in reverse of their insertion order as well.
        sections.sort_by_key(|[x, y, z]| Reverse(x.abs() + y.abs() + z.abs()));
        sections.reverse();
        sections
    })
}

pub(super) fn done(size: f32, cursor: u16) -> bool {
    usize::from(cursor) >= sections(size.ceil() as u8).len()
}

fn reaches(origin: Pos, pos: Pos, size: f32) -> bool {
    let radius = size.ceil() * 15.;
    let noise = (release_simplex_3d([pos.x, pos.y, pos.z], radius) - 0.5) * 0.45 + 0.55;
    let height = release_smooth_min(0.6 - (origin.y - pos.y).abs() as f32 / radius, 0.6, 0.2);
    let extent = f64::from(height) * f64::from(radius + noise * radius) * f64::from(radius);
    let offset = [
        f64::from(pos.x - origin.x) + 0.5,
        1.5,
        f64::from(pos.z - origin.z) + 0.5,
    ];
    offset.iter().map(|v| v * v).sum::<f64>() <= extent
}

fn bounds(world: World<'_>) -> Option<(i32, i32)> {
    let to = entities::require_dimension_destinations()
        .ok()?
        .destination(world.dimension_id()?)?;
    Some((to.min_y, to.max_y - 1))
}

pub(super) fn tick(
    world: World<'_>,
    source: Entity<'_>,
    uuid: [u8; 16],
    origin: Pos,
    size: f32,
    elapsed: u16,
    cursor: &mut u16,
) {
    let radius = size.ceil() as u8;
    if done(size, *cursor) {
        return;
    }
    let leased = has_ticket(world, uuid, origin, radius);
    if elapsed == 0 {
        return;
    }
    let Some((min_y, max_y)) = bounds(world) else {
        return;
    };
    let Some(states) = cave_eggs::tremorzilla_states() else {
        return;
    };
    let extent = i32::from(radius) * 15;
    let y_extent = (extent as f32 * 0.6).ceil() as i32;
    let sections = sections(radius);
    for _ in 0..3 {
        let Some([sx, sy, sz]) = sections.get(usize::from(*cursor)).copied() else {
            break;
        };
        let mut positions = Vec::with_capacity(4096);
        for dx in 0..16 {
            let x = sx * 16 + dx;
            if x.abs() > extent + 2 {
                continue;
            }
            for dz in 0..16 {
                let z = sz * 16 + dz;
                if z.abs() > extent + 2 {
                    continue;
                }
                for dy in (0..16).rev() {
                    let y = (origin.y + sy * 16 + dy).clamp(min_y, max_y);
                    if (y - origin.y).abs() >= y_extent {
                        continue;
                    }
                    positions.push(Pos {
                        x: origin.x + x,
                        y,
                        z: origin.z + z,
                    });
                }
            }
        }
        if !positions.is_empty() {
            let mut block_states = vec![UNLOADED_STATE; positions.len()];
            if !world.read(&positions, &mut block_states) {
                return;
            }
            if elapsed < 60 && leased && block_states.contains(&UNLOADED_STATE) {
                return;
            }
            for (pos, state) in positions.into_iter().zip(block_states) {
                if states.contains(&state) && reaches(origin, pos, size) {
                    cave_eggs::nuclear_hatch(world, source, pos, state);
                }
            }
        }
        *cursor += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_bands_start_at_the_center_and_stay_bounded() {
        assert_eq!(sections(1).first(), Some(&[0, 0, 0]));
        assert_eq!(sections(2).first(), Some(&[0, 0, 0]));
        assert_eq!(sections(1).len(), 27);
        assert_eq!(sections(2).len(), 125);
        assert_eq!(sections(3).len(), 343);
        assert_eq!(sections(3).first(), Some(&[0, 0, 0]));
        assert!(done(3., 343));
        assert!(done(1., 27));
        assert!(!done(1.75, 27));
    }

    #[test]
    fn released_noisy_flatter_profile_reaches_an_egg_at_the_source_not_above_its_band() {
        let origin = Pos {
            x: 12,
            y: 150,
            z: 2,
        };
        assert!(reaches(
            origin,
            Pos {
                x: 13,
                y: 150,
                z: 3
            },
            1.
        ));
        assert!(!reaches(
            origin,
            Pos {
                x: 13,
                y: 162,
                z: 3
            },
            1.
        ));
        assert!(!reaches(
            origin,
            Pos {
                x: 40,
                y: 150,
                z: 3
            },
            1.
        ));
    }

    #[test]
    fn size_three_reaches_the_bomb_test_egg_outside_the_charged_profile() {
        let origin = Pos {
            x: 1086,
            y: 150,
            z: 1030,
        };
        let egg = Pos {
            x: 1117,
            y: 150,
            z: 1030,
        };
        assert!(reaches(origin, egg, 3.));
        assert!(!reaches(origin, egg, 1.75));
    }
}
