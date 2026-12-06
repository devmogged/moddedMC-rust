//! Boat carrier fluid status and inertial movement.

use crate::{Interfaces, placement, ship::Ship};
use moddedmc_api::{Pos, abi::CollisionBox, content::World};

pub(crate) const HEIGHT: f64 = 1.25;
const EPSILON: f64 = 0.001;
const AIR_DRAG: f64 = 0.9_f32 as f64;
const WATER_PUSH_SPEED: f64 = 0.014;
const HOT_LAVA_PUSH_SPEED: f64 = 0.007;
const LAVA_PUSH_SPEED: f64 = 0.002_333_333;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Medium {
    Air,
    Ground(f32),
    Surface(f64),
    Source,
    Flowing,
}

impl Medium {
    fn water(self) -> bool {
        matches!(self, Self::Surface(_) | Self::Source | Self::Flowing)
    }

    fn apply(self, velocity: [f64; 3]) -> [f64; 3] {
        let (drag, gravity, buoyancy) = match self {
            Self::Air => (AIR_DRAG, -0.04, 0.),
            Self::Ground(friction) => (f64::from(friction), -0.04, 0.),
            Self::Surface(depth) => (AIR_DRAG, -0.04, depth / HEIGHT),
            Self::Source => (f64::from(0.45_f32), -0.04, f64::from(0.01_f32)),
            Self::Flowing => (AIR_DRAG, -0.0007, 0.),
        };
        let vertical = velocity[1] + gravity;
        [
            velocity[0] * drag,
            if buoyancy > 0. {
                (vertical + buoyancy * (0.04 / 0.65)) * 0.75
            } else {
                vertical
            },
            velocity[2] * drag,
        ]
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Motion {
    velocity: [f64; 3],
    was_airborne: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub wet: bool,
    pub motion: [f64; 3],
    pub entry: f64,
    airborne: bool,
    eye_submerged: bool,
}

impl Step {
    pub fn finish(self, requested: [f64; 3], allowed: [f64; 3], entry: f64) -> Motion {
        let mut velocity = std::array::from_fn(|axis| {
            if (requested[axis] - allowed[axis]).abs() > 1e-5 {
                0.
            } else {
                requested[axis]
            }
        });
        if (requested[1] - allowed[1]).abs() <= 1e-5 {
            velocity[1] -= entry;
        }
        // Ship.floatUp runs after inherited Boat movement.
        if self.eye_submerged {
            velocity[1] += 0.2;
        }
        Motion {
            velocity,
            was_airborne: self.airborne,
        }
    }
}

impl Motion {
    pub fn step(
        self,
        api: &Interfaces,
        world: World<'_>,
        ship: &Ship,
        at: [f64; 3],
        currents: Currents,
    ) -> Option<Step> {
        let hull = placement::immersion_bounds(ship.physical_carrier_width(), at, 0., HEIGHT);
        let fluid = |pos| water(api, world, pos);
        let plane = |y| water_plane(hull, y, fluid);
        let top = hull.max[1] + EPSILON;
        let medium = if let Some(medium) = submerged(plane(top)?, top) {
            medium
        } else if let Some(height) = bottom_surface(hull.min[1], plane)? {
            Medium::Surface(height - hull.min[1])
        } else {
            ground_friction(api, world, hull)?.map_or(Medium::Air, Medium::Ground)
        };
        let lava_speed = if currents.lava.is_some()
            && api
                .fluid_world
                .water_evaporates(world, crate::block_pos(at))
        {
            HOT_LAVA_PUSH_SPEED
        } else {
            LAVA_PUSH_SPEED
        };
        let velocity = apply_current(self.velocity, currents.water, WATER_PUSH_SPEED);
        let velocity = apply_current(velocity, currents.lava, lava_speed);
        let wet = currents.water.is_some();
        let air_entry = self.was_airborne && medium.water();
        let entry = if air_entry {
            let surface = water_above(hull, self.velocity[1], fluid)?;
            surface - HEIGHT + 0.101 - at[1]
        } else {
            0.
        };
        let motion = if air_entry {
            [velocity[0], 0., velocity[2]]
        } else {
            medium.apply(velocity)
        };
        let eye = [at[0], at[1] + HEIGHT * f64::from(0.85_f32) - 1. / 9., at[2]];
        let eye_submerged = medium.water()
            && fluid(crate::block_pos(eye))?.is_some_and(|(height, _)| height > eye[1]);
        Some(Step {
            wet,
            motion,
            entry,
            airborne: medium == Medium::Air,
            eye_submerged,
        })
    }
}

fn water(api: &Interfaces, world: World<'_>, pos: Pos) -> Option<Option<(f64, bool)>> {
    let id = world.fluid_id(pos)?;
    if !matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water") {
        return Some(None);
    }
    let height = api.fluids.heights(world, pos)?.height;
    Some(Some((
        f64::from(pos.y) + f64::from(height),
        id == "minecraft:water",
    )))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Currents {
    pub water: Option<[f64; 3]>,
    pub lava: Option<[f64; 3]>,
}

pub(crate) fn currents(
    api: &Interfaces,
    world: World<'_>,
    ship: &Ship,
    at: [f64; 3],
) -> Option<Currents> {
    let hull = placement::immersion_bounds(ship.physical_carrier_width(), at, 0., HEIGHT);
    // Entity.baseTick adds the current before Boat.floatBoat applies drag.
    fluid_currents(
        hull,
        |pos| {
            let id = world.fluid_id(pos)?;
            let lava = match id.as_str() {
                "minecraft:water" | "minecraft:flowing_water" => false,
                "minecraft:lava" | "minecraft:flowing_lava" => true,
                _ => return Some(None),
            };
            let height = api.fluids.heights(world, pos)?.height;
            Some(Some((f64::from(pos.y) + f64::from(height), lava)))
        },
        |pos| api.fluid_flow.velocity(world, pos),
    )
}

// The two fluids accumulate independently within the contracted carrier.
fn fluid_currents(
    hull: CollisionBox,
    fluid: impl Fn(Pos) -> Option<Option<(f64, bool)>>,
    flow: impl Fn(Pos) -> Option<[f64; 3]>,
) -> Option<Currents> {
    let min = hull.min.map(|value| value + EPSILON);
    let max = hull.max.map(|value| value - EPSILON);
    let mut combined = [None, None];
    let mut depths = [0_f64; 2];
    for x in min[0].floor() as i32..max[0].ceil() as i32 {
        for y in min[1].floor() as i32..max[1].ceil() as i32 {
            for z in min[2].floor() as i32..max[2].ceil() as i32 {
                let pos = Pos { x, y, z };
                let Some((surface, lava)) = fluid(pos)? else {
                    continue;
                };
                if surface < min[1] {
                    continue;
                }
                let index = usize::from(lava);
                depths[index] = depths[index].max(surface - min[1]);
                let depth = depths[index];
                let scale = if depth < 0.4 { depth } else { 1. };
                let velocity = flow(pos)?;
                let sum = combined[index].get_or_insert([0.; 3]);
                for axis in 0..3 {
                    sum[axis] += velocity[axis] * scale;
                }
            }
        }
    }
    let [water, lava] = combined;
    Some(Currents { water, lava })
}

fn apply_current(velocity: [f64; 3], current: Option<[f64; 3]>, speed: f64) -> [f64; 3] {
    let Some(current) = current else {
        return velocity;
    };
    let length = current.iter().map(|n| n * n).sum::<f64>().sqrt();
    if length < 1e-8 {
        return velocity;
    }
    let scale = if velocity[0].abs() < 0.003 && velocity[2].abs() < 0.003 && speed < 0.0045 {
        0.0045
    } else {
        speed
    } / length;
    std::array::from_fn(|axis| velocity[axis] + current[axis] * scale)
}

// Flowing water takes precedence when both kinds overlap the carrier's top.
fn submerged(plane: (f64, f64), top: f64) -> Option<Medium> {
    if plane.1 > top {
        Some(Medium::Flowing)
    } else if plane.0 > top {
        Some(Medium::Source)
    } else {
        None
    }
}

fn water_plane(
    hull: CollisionBox,
    y: f64,
    read: impl Fn(Pos) -> Option<Option<(f64, bool)>>,
) -> Option<(f64, f64)> {
    let mut result = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for x in (hull.min[0].floor() as i32)..(hull.max[0].ceil() as i32) {
        for z in (hull.min[2].floor() as i32)..(hull.max[2].ceil() as i32) {
            if let Some((surface, still)) = read(Pos {
                x,
                y: y.floor() as i32,
                z,
            })? {
                if still {
                    result.0 = result.0.max(surface);
                } else {
                    result.1 = result.1.max(surface);
                }
            }
        }
    }
    Some(result)
}

fn bottom_surface(bottom: f64, plane: impl Fn(f64) -> Option<(f64, f64)>) -> Option<Option<f64>> {
    let mut surface = f64::NEG_INFINITY;
    for y in (bottom.floor() as i32)..((bottom + EPSILON).ceil() as i32) {
        let (source, flow) = plane(f64::from(y))?;
        surface = surface.max(source).max(flow);
    }
    Some((surface > bottom).then_some(surface))
}

fn water_above(
    hull: CollisionBox,
    last_y: f64,
    read: impl Fn(Pos) -> Option<Option<(f64, bool)>>,
) -> Option<f64> {
    let top = hull.max[1];
    let end = (top - last_y).ceil() as i32;
    for y in (top.floor() as i32)..end {
        let (source, flow) = water_plane(hull, f64::from(y), &read)?;
        let surface = source.max(flow);
        if surface < f64::from(y + 1) {
            return Some(surface.max(f64::from(y)));
        }
    }
    Some(f64::from(end + 1))
}

fn ground_friction(api: &Interfaces, world: World<'_>, hull: CollisionBox) -> Option<Option<f32>> {
    let min = [hull.min[0], hull.min[1] - EPSILON, hull.min[2]];
    let max = [hull.max[0], hull.min[1], hull.max[2]];
    if !api
        .volumes
        .inspect(world, min, max, 0., &["minecraft:lily_pad"])?
        .blocked
    {
        return Some(None);
    }
    let lo = min.map(|v| v.floor() as i32 - 1);
    let hi = max.map(|v| v.ceil() as i32);
    let lily = api.content.state("minecraft:lily_pad")?;
    let mut total = 0.;
    let mut count = 0u16;
    for x in lo[0]..=hi[0] {
        for z in lo[2]..=hi[2] {
            let edges = u8::from(x == lo[0] || x == hi[0]) + u8::from(z == lo[2] || z == hi[2]);
            if edges == 2 {
                continue;
            }
            for y in (lo[1] + i32::from(edges))..=(hi[1] - i32::from(edges)) {
                let pos = Pos { x, y, z };
                let offset = [x, y, z].map(f64::from);
                if !world.collision_shape(pos)?.iter().any(|shape| {
                    (0..3).all(|axis| {
                        shape.min[axis] + offset[axis] < max[axis]
                            && shape.max[axis] + offset[axis] > min[axis]
                    })
                }) {
                    continue;
                }
                let mut state = [0];
                if !world.read(&[pos], &mut state) {
                    return None;
                }
                if state[0] != lily {
                    total += api.physics.block_slipperiness(world, pos)?;
                    count += 1;
                }
            }
        }
    }
    Some((count != 0).then(|| total / f32::from(count)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_contact_distinguishes_flowing_and_source_columns() {
        let hull = placement::immersion_bounds(3.5, [0., 20.5, 0.], 0., HEIGHT);
        let plane = water_plane(hull, 21.751, |pos| {
            Some(if pos.x == -1 {
                Some((21.82, true))
            } else {
                Some((21.74, false))
            })
        })
        .unwrap();
        assert_eq!(submerged(plane, 21.751), Some(Medium::Source));
        assert_eq!(submerged(plane, 21.73), Some(Medium::Flowing));
        assert_eq!(submerged(plane, 21.82), None);
        assert_eq!(bottom_surface(20.5, |_| Some((20.5, 20.45))), Some(None));
        assert_eq!(
            bottom_surface(20.5, |_| Some((20.6, 20.68))),
            Some(Some(20.68))
        );
        assert_eq!(water_plane(hull, 21.751, |_| None), None);
    }

    #[test]
    fn currents_join_contacting_cells_and_keep_water_and_lava_separate() {
        let hull = CollisionBox {
            min: [0.5, 10.2, 0.],
            max: [1.5, 11.45, 1.],
        };
        let water = |pos: Pos| Some((pos.y == 10).then_some((10.7, false)));
        assert_eq!(
            fluid_currents(hull, water, |pos| Some([f64::from(2 * pos.x - 1), 0., 0.])),
            Some(Currents {
                water: Some([0.; 3]),
                lava: None
            })
        );
        let currents = fluid_currents(
            hull,
            |pos| Some((pos.y == 10).then_some((10.7, pos.x == 1))),
            |pos| Some([0., f64::from(2 * pos.x - 1), 0.]),
        )
        .unwrap();
        assert_eq!(
            apply_current([0.; 3], currents.water, WATER_PUSH_SPEED),
            [0., -WATER_PUSH_SPEED, 0.]
        );
        assert_eq!(
            apply_current([0.; 3], currents.lava, HOT_LAVA_PUSH_SPEED),
            [0., HOT_LAVA_PUSH_SPEED, 0.]
        );
        assert_eq!(
            apply_current([0.; 3], currents.lava, LAVA_PUSH_SPEED),
            [0., 0.0045, 0.]
        );
        assert_eq!(
            fluid_currents(
                hull,
                |_| Some(Some((10.2, false))),
                |_| panic!("dry cell sampled")
            ),
            Some(Currents::default())
        );
        assert_eq!(fluid_currents(hull, water, |_| None), None);
    }

    #[test]
    fn boat_uses_medium_specific_friction_gravity_and_buoyancy() {
        let start = [0.3, 0., -0.2];
        let ice = Medium::Ground(0.98).apply(start);
        let stone = Medium::Ground(0.6).apply(start);
        assert!(ice[0] > stone[0]);
        assert_eq!(ice[1], -0.04);
        assert!(Medium::Surface(1.).apply(start)[1] > 0.);
        assert!(Medium::Surface(0.1).apply(start)[1] < 0.);
        assert_eq!(Medium::Flowing.apply(start)[1], -0.0007);
        assert!(Medium::Source.apply(start)[0] < Medium::Flowing.apply(start)[0]);
    }

    #[test]
    fn clipped_motion_loses_inertia_and_submerged_eyes_add_lift() {
        let step = Step {
            wet: true,
            motion: [0.; 3],
            entry: 0.,
            airborne: false,
            eye_submerged: true,
        };
        let next = step.finish([0.3, -0.1, 0.2], [0.1, 0., 0.2], 0.);
        assert_eq!(next.velocity, [0., 0.2, 0.2]);
    }
}
