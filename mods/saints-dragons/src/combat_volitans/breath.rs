//! Continuous expanding breath lanes (ExpandingBreathSection, 0.9.88).
use super::{add, cell, length_squared, offset, unit};
use moddedmc_api::{Pos, abi::CollisionBox, content::World, fluid_world::FluidGeometry};
use std::collections::{HashMap, HashSet};

type Vec3 = [f64; 3];
const GRID: usize = 5;
const LANES: usize = GRID * GRID;
pub(super) const SPEED: f64 = 1.6;
pub(super) const DRAG: f64 = 0.997;
pub(super) const LIFETIME: u32 = 28;

pub(super) fn range() -> f64 {
    SPEED * (1.0 - DRAG.powi(LIFETIME as i32 - 1)) / (1.0 - DRAG)
}

fn half(distance: f64) -> f64 {
    0.8 + distance.clamp(0.0, range()) * 0.1
}

fn scale(v: Vec3, factor: f64) -> Vec3 {
    v.map(|x| x * factor)
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shot {
    Aligned,
    Aligning,
    Blocked,
}

/// DragonCombatAim.assess with VolitansBreathStream's expanding square profile.
pub(super) fn assess(
    origin: Vec3,
    direction: Vec3,
    body: moddedmc_api::abi::EntityBody,
    visible: impl FnOnce(Vec3) -> bool,
) -> Shot {
    use crate::combat::air::dot;
    let closest = |p: Vec3| std::array::from_fn(|i| p[i].clamp(body.min[i], body.max[i]));
    if length_squared(offset(closest(origin), origin)) > range().powi(2) {
        return Shot::Blocked;
    }
    let forward = unit(direction);
    if length_squared(forward) < 1.0e-6 {
        return Shot::Blocked;
    }
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let right = unit(cross(
        forward,
        if forward[1].abs() > 0.99 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        },
    ));
    let up = unit(cross(right, forward));
    let delta = offset(center, origin);
    let along = dot(delta, forward);
    let projected = |axis: Vec3| {
        (0..3)
            .map(|i| axis[i].abs() * (body.max[i] - body.min[i]) * 0.5)
            .sum::<f64>()
    };
    let radius = half(along);
    let aligned = along + projected(forward) >= 0.0
        && along - projected(forward) <= range()
        && dot(delta, right).abs() <= radius + projected(right)
        && dot(delta, up).abs() <= radius + projected(up);
    let contact = if aligned {
        closest(add(origin, scale(forward, along.clamp(0.0, range()))))
    } else {
        center
    };
    if !visible(contact) {
        Shot::Blocked
    } else if aligned {
        Shot::Aligned
    } else {
        Shot::Aligning
    }
}

#[derive(Default)]
pub(super) struct ShotGrace {
    lost: u32,
    aligning: u32,
    blocked: u32,
}

impl ShotGrace {
    pub(super) fn allows(&mut self, shot: Shot) -> bool {
        self.lost = if shot == Shot::Aligned {
            0
        } else {
            self.lost + 1
        };
        self.aligning = if shot == Shot::Aligning {
            self.aligning + 1
        } else {
            0
        };
        self.blocked = if shot == Shot::Blocked {
            self.blocked + 1
        } else {
            0
        };
        self.aligning < 20 && self.blocked < 12 && self.lost < 32
    }
}

#[test]
fn broad_shot_uses_covered_box_and_bounds_consecutive_loss() {
    let body = moddedmc_api::abi::EntityBody {
        min: [1.0, -1.0, 15.0],
        max: [3.0, 1.0, 17.0],
        ..Default::default()
    };
    assert_eq!(
        assess([0.0; 3], [0.0, 0.0, 1.0], body, |p| p[0] == 1.0),
        Shot::Aligned
    );
    assert_eq!(
        assess([0.0; 3], [1.0, 0.0, 0.0], body, |_| true),
        Shot::Aligning
    );
    let mut grace = ShotGrace::default();
    for _ in 0..11 {
        assert!(grace.allows(Shot::Blocked));
    }
    assert!(!grace.allows(Shot::Blocked));
    assert!(grace.allows(Shot::Aligned));
    for _ in 0..19 {
        assert!(grace.allows(Shot::Aligning));
    }
    assert!(!grace.allows(Shot::Aligning));
}

fn bounds(start: Vec3, end: Vec3, extent: Vec3) -> CollisionBox {
    CollisionBox {
        min: std::array::from_fn(|i| start[i].min(end[i]) - extent[i]),
        max: std::array::from_fn(|i| start[i].max(end[i]) + extent[i]),
    }
}

fn cell_box(pos: Pos, height: f64) -> CollisionBox {
    let min = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    CollisionBox {
        min,
        max: add(min, [1.0, height, 1.0]),
    }
}

fn cells(b: CollisionBox, margin: i32) -> impl Iterator<Item = (Pos, bool)> {
    let lo = cell(b.min);
    let hi = cell(b.max);
    (lo.x - margin..=hi.x + margin).flat_map(move |x| {
        (lo.y - margin..=hi.y + margin).flat_map(move |y| {
            (lo.z - margin..=hi.z + margin).map(move |z| {
                let inside = (lo.x..=hi.x).contains(&x)
                    && (lo.y..=hi.y).contains(&y)
                    && (lo.z..=hi.z).contains(&z);
                (Pos { x, y, z }, inside)
            })
        })
    })
}

pub(super) struct Sweep {
    pub(super) start: Vec3,
    end: Vec3,
    from: Vec3,
    to: Vec3,
    stop: f64,
    blocker: Option<Pos>,
}

impl Sweep {
    // The two linear inequalities per axis account for growth during travel.
    fn contact(&self, b: CollisionBox) -> f64 {
        let (mut low, mut high) = (0.0_f64, 1.0_f64);
        for i in 0..3 {
            let delta = self.end[i] - self.start[i];
            let growth = self.to[i] - self.from[i];
            for (value, slope) in [
                (self.start[i] + self.from[i] - b.min[i], delta + growth),
                (b.max[i] - self.start[i] + self.from[i], growth - delta),
            ] {
                if slope.abs() < 1e-10 {
                    if value < 0.0 {
                        return f64::INFINITY;
                    }
                } else if slope > 0.0 {
                    low = low.max(-value / slope);
                } else {
                    high = high.min(-value / slope);
                }
                if low > high {
                    return f64::INFINITY;
                }
            }
        }
        low
    }

    pub(super) fn hits(&self, b: CollisionBox) -> bool {
        let contact = self.contact(b);
        contact <= 1.0 && contact < self.stop
    }

    pub(super) fn direction(&self) -> Vec3 {
        offset(self.end, self.start)
    }

    pub(super) fn blocked(&self) -> bool {
        self.blocker.is_some()
    }

    fn visible_end(&self) -> Vec3 {
        add(
            self.start,
            scale(offset(self.end, self.start), self.stop.min(1.0)),
        )
    }

    pub(super) fn water_contacts(&self, contacts: &mut HashSet<Pos>) {
        if let Some(pos) = self.blocker {
            contacts.insert(pos);
        }
        for (pos, _) in cells(bounds(self.start, self.visible_end(), self.to), 0) {
            if self.hits(cell_box(pos, 1.0)) {
                contacts.insert(pos);
            }
        }
    }
}

pub(super) struct Section {
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    distance: f64,
    open: [bool; LANES],
}

#[derive(Default)]
pub(super) struct TerrainCache {
    shapes: HashMap<Pos, Option<Vec<CollisionBox>>>,
    lava: HashMap<Pos, Option<CollisionBox>>,
}

impl Section {
    pub(super) fn new(direction: Vec3) -> Option<Self> {
        if length_squared(direction) < 1e-8 {
            return None;
        }
        let forward = unit(direction);
        let reference = if forward[1].abs() > 0.99 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = unit(cross(forward, reference));
        Some(Self {
            forward,
            right,
            up: unit(cross(right, forward)),
            distance: 0.0,
            open: [true; LANES],
        })
    }

    fn extent(&self, half: f64) -> Vec3 {
        std::array::from_fn(|i| {
            (self.right[i].abs() + self.up[i].abs()) * half + self.forward[i].abs() * 0.08
        })
    }

    pub(super) fn finished(&self) -> bool {
        self.distance >= range() || !self.open.iter().any(|v| *v)
    }

    fn next_distance(&self, speed: f64) -> f64 {
        (self.distance + speed).min(range())
    }

    fn next_bounds(&self, start: Vec3, speed: f64) -> CollisionBox {
        let next = self.next_distance(speed);
        let end = add(start, scale(self.forward, next - self.distance));
        bounds(start, end, self.extent(half(next)))
    }

    fn advance_with(
        &mut self,
        start: Vec3,
        speed: f64,
        obstacles: &[(Pos, CollisionBox)],
    ) -> Vec<Sweep> {
        let next = self.next_distance(speed);
        let end = add(start, scale(self.forward, next - self.distance));
        let from = self.extent(half(self.distance) / GRID as f64);
        let to = self.extent(half(next) / GRID as f64);
        let mut sweeps = Vec::with_capacity(LANES);
        for lane in 0..LANES {
            if !self.open[lane] {
                continue;
            }
            let u = (2.0 * (lane % GRID) as f64 + 1.0) / GRID as f64 - 1.0;
            let v = (2.0 * (lane / GRID) as f64 + 1.0) / GRID as f64 - 1.0;
            let lane_offset = add(scale(self.right, u), scale(self.up, v));
            let mut sweep = Sweep {
                start: add(start, scale(lane_offset, half(self.distance))),
                end: add(end, scale(lane_offset, half(next))),
                from,
                to,
                stop: f64::INFINITY,
                blocker: None,
            };
            for &(pos, shape) in obstacles {
                let t = sweep.contact(shape);
                if t < sweep.stop {
                    sweep.stop = t;
                    sweep.blocker = Some(pos);
                }
            }
            if sweep.blocker.is_some() {
                self.open[lane] = false;
            }
            sweeps.push(sweep);
        }
        self.distance = next;
        sweeps
    }

    pub(super) fn advance(
        &mut self,
        world: World<'_>,
        start: Vec3,
        speed: f64,
        water: bool,
        fluid: FluidGeometry,
        cache: &mut TerrainCache,
    ) -> Option<(CollisionBox, Vec<Sweep>)> {
        let b = self.next_bounds(start, speed);
        let mut obstacles = Vec::new();
        for (pos, inside) in cells(b, 1) {
            // Adjacent block shapes may protrude into the section.
            let Some(shapes) = cache
                .shapes
                .entry(pos)
                .or_insert_with(|| world.collision_shape(pos))
            else {
                if inside {
                    self.open.fill(false);
                    return None;
                }
                continue;
            };
            let origin = cell_box(pos, 1.0).min;
            obstacles.extend(shapes.iter().filter_map(|shape| {
                let shape = CollisionBox {
                    min: add(shape.min, origin),
                    max: add(shape.max, origin),
                };
                (0..3)
                    .all(|i| shape.min[i] <= b.max[i] && shape.max[i] >= b.min[i])
                    .then_some((pos, shape))
            }));
            if water && inside {
                let lava = cache.lava.entry(pos).or_insert_with(|| {
                    if !world.fluid_id(pos).is_some_and(|id| {
                        matches!(id.as_str(), "minecraft:lava" | "minecraft:flowing_lava")
                    }) {
                        return None;
                    }
                    let height = fluid.heights(world, pos)?.height;
                    (height > 0.0).then(|| cell_box(pos, f64::from(height)))
                });
                if let Some(shape) = *lava {
                    obstacles.push((pos, shape));
                }
            }
        }
        Some((b, self.advance_with(start, speed, &obstacles)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanding_lane_hits_between_samples_and_terrain_wins_ties() {
        let mut sweep = Sweep {
            start: [0.0; 3],
            end: [1.6, 0.0, 0.0],
            from: [0.08, 0.16, 0.16],
            to: [0.08, 0.192, 0.192],
            stop: f64::INFINITY,
            blocker: None,
        };
        let target = CollisionBox {
            min: [0.71, 0.173, -0.01],
            max: [0.73, 0.18, 0.01],
        };
        assert!(sweep.hits(target));
        sweep.stop = sweep.contact(target);
        assert!(!sweep.hits(target));
        assert!(sweep.hits(CollisionBox {
            min: [0.0; 3],
            max: [0.01; 3]
        }));
    }

    #[test]
    fn partial_wall_closes_only_its_lanes_and_stays_closed() {
        let mut section = Section::new([1.0, 0.0, 0.0]).unwrap();
        let blocker = CollisionBox {
            min: [0.8, -0.15, -0.15],
            max: [0.9, 0.15, 0.15],
        };
        let pos = Pos { x: 0, y: 0, z: 0 };
        let first = section.advance_with([0.0; 3], SPEED, &[(pos, blocker)]);
        assert_eq!(first.len(), LANES);
        assert!(first[12].blocker.is_some());
        assert!(first[0].blocker.is_none());
        let count = section.open.iter().filter(|&&open| open).count();
        assert!((1..LANES).contains(&count));
        assert_eq!(
            section
                .advance_with([SPEED, 0.0, 0.0], SPEED * DRAG, &[])
                .len(),
            count
        );
    }

    #[test]
    fn released_range_and_vertical_basis() {
        let mut section = Section::new([0.0, 1.0, 0.0]).unwrap();
        let mut speed = SPEED;
        let mut distance = 0.0;
        for _ in 1..LIFETIME {
            let sweeps = section.advance_with([0.0, distance, 0.0], speed, &[]);
            assert_eq!(sweeps.len(), LANES);
            distance += speed;
            speed *= DRAG;
        }
        assert!((section.distance - range()).abs() < 1e-9);
        assert!((half(range()) - (0.8 + range() * 0.1)).abs() < 1e-9);
        assert_eq!(section.right, [0.0, 0.0, -1.0]);
    }
}
