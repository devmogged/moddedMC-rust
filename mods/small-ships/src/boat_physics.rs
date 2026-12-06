//! Ship-specific contact, collision response and eye lift around native boat physics.

use crate::{Interfaces, placement, ship::Ship};
use moddedmc_api::{Pos, abi::CollisionBox, content::World};

pub(crate) const HEIGHT: f64 = 1.25;
const EPSILON: f64 = 0.001;
const WATER_PUSH_SPEED: f64 = 0.014;
const HOT_LAVA_PUSH_SPEED: f64 = 0.007;
const LAVA_PUSH_SPEED: f64 = 0.002_333_333;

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
        let eye = [at[0], at[1] + HEIGHT * f64::from(0.85_f32) - 1. / 9., at[2]];
        let step = api
            .boat_physics
            .step(world, hull, velocity, self.was_airborne, eye)?;
        Some(Step {
            wet: placement::in_water(world, ship, at)?,
            motion: step.motion.0,
            entry: step.entry,
            airborne: step.airborne,
            eye_submerged: step.eye_submerged,
        })
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
