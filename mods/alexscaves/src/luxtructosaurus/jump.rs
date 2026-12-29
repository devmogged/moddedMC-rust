//! Failed route leap and grounded Stomp-Jump contact gate from the 2.0.2 release.

use moddedmc_api::{
    abi::{NavigationQuery, Vec3},
    entities::Entity,
    mob_ai::MobAi,
    mobs::LivingFall,
};

pub(super) const DURATION: i64 = 45;

pub(super) fn route_failed(ai: MobAi, mob: Entity<'_>, target: [f64; 3], width: f32) -> bool {
    let query = NavigationQuery {
        target: Vec3(target),
        max_nodes: u16::MAX,
        avoid_water: false,
    };
    if let Some(route) = ai.navigation_route(mob, query) {
        return !near_terminal_node(route.endpoint.0, target, width);
    }
    // Unavailable/unloaded is not a confirmed failure. Without the raw
    // endpoint, Manhattan >3 is a safe rejection of the released square <=3.
    ai.navigation_reaches(mob, target, 3.) == Some(false)
}

fn near_terminal_node(mut endpoint: [f64; 3], target: [f64; 3], width: f32) -> bool {
    // The bounded API returns the actual body position at its native node.
    // Reverse its width offset before applying the original integer test.
    let offset = f64::from((width + 1.) as i32) * 0.5;
    endpoint[0] -= offset;
    endpoint[2] -= offset;
    endpoint
        .into_iter()
        .zip(target)
        .map(|(a, b)| (a.floor() - b.floor()).powi(2))
        .sum::<f64>()
        <= 3.
}

// LuxtructosaurusEntity and WatcherEntity override the native ground-impact
// damage check. This is not a general damage-type immunity: explicit external
// fall damage, gravity, and the released landing attack remain unchanged.
pub(super) fn living_fall(kind: &str, mut fall: LivingFall) -> LivingFall {
    if matches!(kind, super::ID | crate::watcher::ID) {
        fall.distance = 0.;
    }
    fall
}

#[derive(Clone, Copy)]
pub(super) struct Landing {
    target: [f64; 3],
    was_grounded: bool,
}

impl Landing {
    pub(super) const fn new(target: [f64; 3], was_grounded: bool) -> Self {
        Self {
            target,
            was_grounded,
        }
    }

    pub(super) fn observe_ground(&mut self, grounded: bool) -> bool {
        let landed = grounded && !self.was_grounded;
        self.was_grounded = grounded;
        landed
    }

    pub(super) fn velocity(self, position: [f64; 3], motion: [f64; 3], frame: i64) -> [f64; 3] {
        if !powered(frame) {
            // The released off-window motion subtracts 0.2 from Y, preserving X/Z.
            return [motion[0], motion[1] - 0.2, motion[2]];
        }
        let mut desired = [
            self.target[0] - position[0],
            0.,
            self.target[2] - position[2],
        ];
        if squared_length(desired).sqrt() > 250. {
            let length = squared_length(motion).sqrt();
            desired = if length < 1e-4 {
                [0.; 3]
            } else {
                motion.map(|axis| axis / length * 250.)
            };
        }
        if squared_length(desired) > 1e-7 {
            desired = std::array::from_fn(|axis| {
                desired[axis] * f64::from(0.155_f32) + motion[axis] * 0.2
            });
        }
        let lift = (10 - (frame - 10).min(10)) as f32 * 0.2;
        [
            desired[0],
            f64::from(lift) + squared_length(desired).sqrt() * f64::from(0.3_f32),
            desired[2],
        ]
    }
}

fn squared_length(vector: [f64; 3]) -> f64 {
    vector.into_iter().map(|axis| axis * axis).sum()
}

pub(super) const fn powered(frame: i64) -> bool {
    frame >= 15 && frame <= 25
}

pub(super) const fn suppress_body_contact(frame: i64, grounded: bool) -> bool {
    grounded && frame > 24 && frame < DURATION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_velocity_only_powers_frames_fifteen_through_twenty_five() {
        let jump = Landing::new([20., 180., 0.], true);
        let position = [0., 160., 0.];
        let motion = [1., 1., 0.];
        assert_eq!(jump.velocity(position, motion, 14), [1., 0.8, 0.]);
        assert!(jump.velocity(position, motion, 15)[1] > 1.);
        assert!(jump.velocity(position, motion, 25)[0] > 3.);
        assert_eq!(jump.velocity(position, motion, 26), [1., 0.8, 0.]);
    }

    #[test]
    fn released_diagonal_endpoints_are_not_manhattan_distances() {
        let target = [10.9, 200.1, 20.9];
        assert!(near_terminal_node([14.5, 201., 23.5], target, 6.));
        assert!(near_terminal_node([14.5, 201., 24.5], target, 6.));
        assert!(!near_terminal_node([15.5, 200., 23.5], target, 6.));
    }

    #[test]
    fn registered_lux_and_watcher_ignore_only_the_native_fall_distance() {
        let fall = LivingFall {
            distance: 30.,
            velocity_y: -1.,
        };
        let boss = living_fall(super::super::ID, fall);
        assert_eq!((boss.distance, boss.velocity_y), (0., -1.));
        let watcher = living_fall(crate::watcher::ID, fall);
        assert_eq!((watcher.distance, watcher.velocity_y), (0., -1.));
        for kind in ["minecraft:ravager", "minecraft:enderman"] {
            let vanilla = living_fall(kind, fall);
            assert_eq!((vanilla.distance, vanilla.velocity_y), (30., -1.));
        }
    }

    #[test]
    fn grounded_contact_gate_and_landing_are_independent() {
        let mut jump = Landing::new([0.; 3], true);
        assert!(!jump.observe_ground(true));
        assert!(!jump.observe_ground(false));
        assert!(jump.observe_ground(true));
        assert!(!jump.observe_ground(true));
        assert!(!suppress_body_contact(24, true));
        assert!(!suppress_body_contact(25, false));
        assert!(suppress_body_contact(25, true));
        assert!(!suppress_body_contact(DURATION, true));
    }
}
