use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{Pos, abi::UNLOADED_STATE, content::World, entities::Entity, tags};

use crate::CONTENT;

const RANGE: i32 = 32;
const SIDE: usize = (2 * RANGE - 1) as usize;
const PER_LAYER: usize = SIDE * SIDE;
const SCAN_BUDGET: usize = 512;

// MoveToBlockGoal checks level bands in order 0, +1, -1, etc. Its center floor is
// one down, and each horizontal band searches the near rings before distant ones.
fn horizontal_offsets() -> &'static [(i32, i32)] {
    static OFFSETS: OnceLock<Vec<(i32, i32)>> = OnceLock::new();
    OFFSETS.get_or_init(|| {
        let order = |i: i32| if i % 2 == 0 { -i / 2 } else { i / 2 + 1 };
        let mut offsets = Vec::with_capacity(PER_LAYER);
        for r in 0..RANGE {
            for i in 0..=2 * r {
                let x = order(i);
                let edge = if x.abs() < r { r } else { 0 };
                for j in 0..=2 * r {
                    let z = order(j);
                    if z.abs() >= edge {
                        offsets.push((x, z));
                    }
                }
            }
        }
        offsets
    })
}

pub(super) fn eligible(state: u32, tag: &str) -> bool {
    let Some(content) = CONTENT.get().copied() else {
        return false;
    };
    content
        .state_light_emission(state)
        .is_some_and(|level| level > 0)
        && content.describe_state(state).is_some_and(|state| {
            let id = state.split('[').next().unwrap_or(&state);
            tags::require().is_ok_and(|tags| tags.contains("block", tag, id))
        })
}

pub(super) fn eye_position(mob: Entity<'_>, mut from: [f64; 3]) -> Option<[f64; 3]> {
    from[1] += mob.eye_height()?;
    Some(from)
}

pub(super) fn visible(world: World<'_>, from: [f64; 3], light: Pos) -> bool {
    world
        .clip_colliders(from, light.center())
        .is_some_and(|hit| !hit.hit)
}

pub(super) struct Search {
    origin: Pos,
    index: usize,
    accepted: HashMap<u32, bool>,
}

pub(super) enum Scan {
    Pending,
    Empty,
    Light(Pos),
}

impl Search {
    pub fn new(from: [f64; 3]) -> Self {
        let [x, y, z] = from.map(|v| v.floor() as i32);
        Self {
            origin: Pos { x, y, z },
            index: 0,
            accepted: HashMap::new(),
        }
    }

    pub fn next(
        &mut self,
        world: World<'_>,
        tag: &str,
        mut allows: impl FnMut(Pos) -> bool,
    ) -> Scan {
        let limit = PER_LAYER * (2 * RANGE + 1) as usize;
        let len = (limit - self.index).min(SCAN_BUDGET);
        let mut positions = [Pos { x: 0, y: 0, z: 0 }; SCAN_BUDGET];
        let mut states = [UNLOADED_STATE; SCAN_BUDGET];
        for (i, pos) in positions[..len].iter_mut().enumerate() {
            let n = self.index + i;
            let band = (n / PER_LAYER) as i32;
            let y = if band % 2 == 0 {
                -band / 2
            } else {
                band / 2 + 1
            };
            let (x, z) = horizontal_offsets()[n % PER_LAYER];
            *pos = Pos {
                x: self.origin.x + x,
                y: self.origin.y + y - 1,
                z: self.origin.z + z,
            };
        }
        self.index += len;
        if world.read(&positions[..len], &mut states[..len]) {
            for (&pos, &state) in positions.iter().zip(&states).take(len) {
                if state != UNLOADED_STATE
                    && *self
                        .accepted
                        .entry(state)
                        .or_insert_with(|| eligible(state, tag))
                    && allows(pos)
                {
                    return Scan::Light(pos);
                }
            }
        }
        if self.index == limit {
            Scan::Empty
        } else {
            Scan::Pending
        }
    }
}

#[test]
fn search_visits_each_horizontal_cell_once_outward() {
    let offsets = horizontal_offsets();
    assert_eq!(offsets.len(), PER_LAYER);
    assert_eq!(offsets[0], (0, 0));
    let distinct: std::collections::HashSet<_> = offsets.iter().collect();
    assert_eq!(distinct.len(), PER_LAYER);
    assert!(offsets.windows(2).all(|pair| {
        let radius = |(x, z): (i32, i32)| x.abs().max(z.abs());
        radius(pair[0]) <= radius(pair[1])
    }));
}
