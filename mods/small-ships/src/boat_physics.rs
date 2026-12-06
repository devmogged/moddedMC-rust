//! Ship-specific contact, collision response and eye lift around native boat physics.

use crate::{Interfaces, placement, ship::Ship};
use moddedmc_api::content::World;

pub(crate) const HEIGHT: f64 = 1.25;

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
    ) -> Option<Step> {
        let hull = placement::immersion_bounds(ship.kind, at, 0., HEIGHT)?;
        let eye = [at[0], at[1] + HEIGHT * f64::from(0.85_f32) - 1. / 9., at[2]];
        let step = api
            .boat_physics
            .step(world, hull, self.velocity, self.was_airborne, eye)?;
        Some(Step {
            wet: placement::in_water(world, ship, at)?,
            motion: step.motion.0,
            entry: step.entry,
            airborne: step.airborne,
            eye_submerged: step.eye_submerged,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
