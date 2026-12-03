//! VolitansRiderController: movement input and mounted flight transitions.
use super::{Entity, EntityView, Medium, World, tick_count};
use crate::rider_flight::{Input, Throttle, volitans_velocity};

#[derive(Default)]
pub(super) struct Movement {
    throttle: Throttle,
    initialized: bool,
    flying: bool,
    ascend_down: bool,
    lift_at: u64,
    takeoff_until: u64,
    recovery_takeoff: bool,
    landing_until: u64,
    landing_blend: bool,
    airborne_ticks: u32,
    water_ticks: u32,
    water_budget: f64,
    pub(super) clip: Option<&'static str>,
}

pub(super) struct Controls {
    pub input: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub up: bool,
    pub down: bool,
    pub sprint: bool,
    pub key_pitch: bool,
    pub burrowing: bool,
}

pub(super) fn yaw(current: f32, target: f32) -> f32 {
    current + ((target - current + 180.0).rem_euclid(360.0) - 180.0) * 0.18
}

fn input(medium: Medium, raw: [f64; 3]) -> (f64, f64) {
    let (strafe, forward) = match medium {
        Medium::Ground => (0.4, 0.8),
        Medium::Air => (0.45, 0.9),
        Medium::Water => (0.6, 1.0),
    };
    (
        raw[0] * strafe,
        raw[2] * forward * if raw[2] < 0.0 { 0.5 } else { 1.0 },
    )
}

fn swim(current: [f64; 3], c: &Controls, speed: f64) -> [f64; 3] {
    let (strafe, forward) = input(Medium::Water, c.input);
    let pitch = if c.key_pitch {
        if c.up {
            -25.0
        } else if c.down {
            25.0
        } else {
            0.0
        }
    } else {
        f64::from(c.pitch)
    }
    .to_radians();
    let (sin, cos) = f64::from(c.yaw).to_radians().sin_cos();
    let dir = [
        -sin * pitch.cos() * forward + cos * strafe * 0.5,
        if c.up || c.down {
            0.0
        } else {
            -pitch.sin() * forward * 0.65
        },
        cos * pitch.cos() * forward + sin * strafe * 0.5,
    ];
    let len = super::length_squared(dir).sqrt();
    let desired = if (forward.abs() > 0.01 || strafe.abs() > 0.01) && len > 0.01 {
        dir.map(|x| x / len * speed)
    } else {
        [0.0, current[1] * 0.9, 0.0]
    };
    let mut next = std::array::from_fn(|i| {
        (current[i] + (desired[i] - current[i]) * 0.28) * if i == 1 { 0.96 } else { 0.92 }
    });
    if c.up {
        next[1] = (next[1] + 0.18).min(0.55);
    } else if c.down {
        next[1] = (next[1] - 0.20).max(-0.55);
    }
    next
}

fn ground(current: [f64; 3], c: &Controls) -> [f64; 3] {
    let (strafe, forward) = input(Medium::Ground, c.input);
    let speed = if c.burrowing {
        0.40
    } else if c.sprint {
        0.34
    } else {
        0.24
    };
    let (sin, cos) = f64::from(c.yaw).to_radians().sin_cos();
    [
        (current[0] + (cos * strafe - sin * forward) * speed) * 0.82,
        current[1].min(0.0),
        (current[2] + (sin * strafe + cos * forward) * speed) * 0.82,
    ]
}

impl Movement {
    fn observe_medium(&mut self, grounded: bool, wet: bool) {
        if !self.initialized {
            self.flying = !grounded && !wet;
            self.initialized = true;
        }
    }

    fn recover_fall(
        &mut self,
        now: u64,
        grounded: bool,
        wet: bool,
        c: &Controls,
        fall_distance: f32,
        vertical: f64,
    ) {
        if !self.flying
            && !grounded
            && !wet
            && c.up
            && !c.burrowing
            && (fall_distance >= 1.0 || vertical <= -0.08)
        {
            self.flying = true;
            self.lift_at = now + 15;
            self.takeoff_until = now + 20;
            self.recovery_takeoff = true;
        }
    }

    pub(super) fn aerial(&self) -> bool {
        self.flying
    }

    pub(super) fn landing(&self) -> bool {
        self.landing_blend
    }

    pub(super) fn locked(&self, now: u64) -> bool {
        now < self.lift_at || now < self.landing_until
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        v: EntityView,
        medium: Medium,
        c: Controls,
    ) -> [f64; 3] {
        let now = tick_count();
        let contact = mob.water_contact();
        let wet =
            medium == Medium::Water || contact.is_some_and(|(wet, eyes, lava)| wet || eyes || lava);
        let grounded = medium == Medium::Ground && !wet;
        self.observe_medium(grounded, wet);
        if self.flying && grounded && now >= self.takeoff_until {
            let landed = touchdown(self.landing_blend, self.airborne_ticks, v.motion[1]);
            *self = Self {
                initialized: true,
                landing_until: if landed { now + 20 } else { 0 },
                ascend_down: self.ascend_down,
                ..Self::default()
            };
        }
        if now < self.landing_until {
            self.ascend_down = false;
            self.clip = Some("landed");
            return [0.0, v.motion[1].min(0.0), 0.0];
        }
        let takeoff_pressed = c.up && !self.ascend_down;
        self.ascend_down = c.up;
        self.recover_fall(
            now,
            grounded,
            wet,
            &c,
            crate::EFFECTS
                .get()
                .and_then(|e| e.fall_distance(mob))
                .unwrap_or(0.0),
            v.motion[1],
        );
        if !self.flying
            && takeoff_surface(v.on_ground, wet, contact)
            && if wet { c.up } else { takeoff_pressed }
            && !c.burrowing
            && mob.body().is_some_and(|body| {
                crate::flight_route::motion_clear(
                    world,
                    mob,
                    body,
                    v.position,
                    [0.0, if wet { 1.0 } else { 3.0 }, 0.0],
                )
            })
        {
            self.flying = true;
            self.lift_at = now + 15;
            self.takeoff_until = now + 31;
        }
        if self.flying && now < self.lift_at {
            self.clip = Some("takeoff");
            return [0.0; 3];
        }
        if self.flying && wet && now >= self.takeoff_until {
            self.landing_blend = false;
            if self.water_ticks == 0 {
                self.water_budget = super::length_squared(v.motion).sqrt();
            }
            if self.water_ticks >= 100
                || (self.water_ticks >= 55
                    && self
                        .water_budget
                        .max(super::length_squared(v.motion).sqrt())
                        <= 0.12)
            {
                *self = Self {
                    initialized: true,
                    ..Self::default()
                };
            } else {
                self.water_ticks += 1;
                let progress = f64::from(self.water_ticks) / 100.0;
                self.water_budget *= 0.98 - 0.015 * progress;
                let mut next = [
                    v.motion[0] * (0.99 - 0.03 * progress),
                    v.motion[1] * (0.97 - 0.05 * progress),
                    v.motion[2] * (0.99 - 0.03 * progress),
                ];
                let len = super::length_squared(next).sqrt();
                let cap = self.water_budget.max(0.06);
                if len > cap {
                    next = next.map(|x| x * cap / len);
                }
                if c.up || (!c.key_pitch && c.input[2] > 0.01 && c.pitch < -10.0) {
                    next[1] = next[1].max(0.72);
                }
                self.clip = Some("fly_glide");
                return next;
            }
        } else if !wet {
            self.water_ticks = 0;
        }
        if self.flying {
            if !grounded && !wet {
                self.airborne_ticks = self.airborne_ticks.saturating_add(1);
            }
            if !wet && now >= self.takeoff_until && !self.landing_blend {
                self.landing_blend = v.motion[1] < -0.02
                    && landing_blend(
                        v.motion[1],
                        crate::multipart::volitans_landing_altitude(world, mob, v),
                    );
            }
            let (strafe, forward) = input(Medium::Air, c.input);
            let speed = crate::combat::air::flight_speed(mob, "volitans", 0.38);
            let mut current = v.motion;
            let recovering = self.recovery_takeoff && now < self.takeoff_until;
            if self.lift_at != 0 && now == self.lift_at {
                current[1] = current[1].max(if recovering { 0.11 } else { 0.12 });
            }
            let mut next = volitans_velocity(
                &mut self.throttle,
                current,
                Input {
                    strafe,
                    forward,
                    yaw: f64::from(c.yaw),
                    pitch: f64::from(c.pitch),
                    sprint: c.sprint,
                    up: c.up,
                    down: c.down,
                    grounded,
                    launch_clear: false,
                    near_terrain: false,
                    terrain_altitude: f64::INFINITY,
                    raw_forward: c.input[2],
                    raw_strafe: c.input[0],
                    wet,
                    submerged: false,
                    key_pitch: c.key_pitch,
                    flight_speed: None,
                },
                speed,
                c.key_pitch,
            );
            if recovering {
                next[1] = next[1].max(0.11);
            } else if now == self.lift_at && self.lift_at != 0 {
                next[1] = next[1].max(0.12);
            }
            self.clip = Some(if now < self.takeoff_until {
                "takeoff"
            } else if self.landing_blend {
                "landing"
            } else if c.sprint && forward > 0.01 {
                "sprint_flap"
            } else if strafe.abs() <= 0.01 && forward.abs() <= 0.01 && !c.up && !c.down {
                "fly_idle"
            } else if next[1] > 0.1 {
                "flap"
            } else {
                "fly_glide"
            });
            return next;
        }
        self.throttle = Throttle::default();
        if wet {
            mob.set_air_supply(300);
            let speed = crate::dragon_config::extra("volitans", "rider_swim_speed", 1.42).max(0.0)
                * if c.sprint { 1.6 } else { 1.0 };
            let next = swim(v.motion, &c, speed);
            self.clip = Some(if swimming_moving(c.input, next) {
                "swim"
            } else {
                "swim_idle"
            });
            next
        } else {
            let next = ground(v.motion, &c);
            self.clip = Some(if c.sprint && c.input[2] > 0.05 {
                "run"
            } else if next[0].hypot(next[2]) > 0.035 {
                "walk"
            } else {
                "idle"
            });
            next
        }
    }
}

fn touchdown(blend: bool, airborne_ticks: u32, vertical: f64) -> bool {
    blend || (airborne_ticks >= 2 && vertical <= 0.25)
}

fn landing_blend(vertical: f64, altitude: f64) -> bool {
    vertical < -0.02 && altitude <= 8.0
}

fn swimming_moving(input: [f64; 3], motion: [f64; 3]) -> bool {
    input[0].abs() > 0.03
        || input[2].abs() > 0.03
        || motion[0] * motion[0] + motion[2] * motion[2] > 0.0025
}

fn takeoff_surface(grounded: bool, wet: bool, contact: Option<(bool, bool, bool)>) -> bool {
    grounded || contact.is_some_and(|(_, eyes, lava)| (wet && !eyes) || lava)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_blend_and_touchdown_match_volitans_thresholds() {
        assert!(!landing_blend(-0.02, 8.0));
        assert!(!landing_blend(-0.03, 8.01));
        assert!(landing_blend(-0.03, 8.0));
        assert!(!touchdown(false, 1, -0.5));
        assert!(touchdown(false, 2, 0.25));
        assert!(!touchdown(false, 2, 0.26));
        assert!(touchdown(true, 1, 0.26));
    }

    fn controls() -> Controls {
        Controls {
            input: [0.0, 0.0, 1.0],
            yaw: 0.0,
            pitch: 45.0,
            up: false,
            down: false,
            sprint: false,
            key_pitch: false,
            burrowing: false,
        }
    }

    #[test]
    fn inputs_and_wrapped_yaw_match_controller() {
        assert_eq!(input(Medium::Ground, [1.0, 0.0, -1.0]), (0.4, -0.4));
        assert_eq!(input(Medium::Water, [1.0, 0.0, -1.0]), (0.6, -0.5));
        assert_eq!(input(Medium::Air, [1.0, 0.0, -1.0]), (0.45, -0.45));
        assert!((yaw(179.0, -179.0) - 179.36).abs() < 0.001);
    }

    #[test]
    fn swim_pitch_and_vertical_keys_are_independent() {
        let mut c = controls();
        assert!(swim([0.0; 3], &c, 1.42)[1] < 0.0);
        c.up = true;
        let next = swim([0.0; 3], &c, 1.42);
        assert!((next[1] - 0.18).abs() < 1e-9);
        c.up = false;
        c.key_pitch = true;
        assert_eq!(swim([0.0; 3], &c, 1.42)[1], 0.0);
    }

    #[test]
    fn ground_motion_applies_acceleration_and_drag() {
        let c = controls();
        let next = ground([0.0, 0.0, 0.1], &c);
        assert!((next[2] - (0.1 + 0.8 * 0.24) * 0.82).abs() < 1e-9);
    }

    #[test]
    fn swimming_motion_threshold_matches_entity() {
        assert!(!swimming_moving([0.03, 0.0, -0.03], [0.0, 1.0, 0.0]));
        assert!(swimming_moving([0.031, 0.0, 0.0], [0.0; 3]));
        assert!(swimming_moving([0.0; 3], [0.04, 0.0, 0.04]));
        assert!(!swimming_moving([0.0; 3], [0.049, 0.0, 0.0]));
    }

    #[test]
    fn takeoff_accepts_ground_water_surface_and_lava() {
        assert!(takeoff_surface(true, false, None));
        assert!(takeoff_surface(false, true, Some((true, false, false))));
        assert!(!takeoff_surface(false, true, Some((true, true, false))));
        assert!(takeoff_surface(false, false, Some((false, false, true))));
        assert!(!takeoff_surface(false, false, Some((false, false, false))));
    }

    #[test]
    fn established_ground_ride_requires_ascend_to_recover_from_fall() {
        let mut movement = Movement::default();
        let mut c = controls();
        movement.observe_medium(true, false);
        movement.observe_medium(false, false);
        movement.recover_fall(10, false, false, &c, 2.0, -0.5);
        assert!(!movement.aerial());
        c.up = true;
        movement.recover_fall(11, false, false, &c, 0.9, -0.079);
        movement.recover_fall(12, false, true, &c, 2.0, -0.5);
        assert!(!movement.aerial());
        c.burrowing = true;
        movement.recover_fall(13, false, false, &c, 2.0, -0.5);
        assert!(!movement.aerial());
        c.burrowing = false;
        movement.recover_fall(14, false, false, &c, 0.0, -0.08);
        assert!(movement.aerial());
        assert_eq!(movement.lift_at, 29);
        assert_eq!(movement.takeoff_until, 34);
        assert!(movement.recovery_takeoff);
        movement.recover_fall(15, false, false, &c, 2.0, -0.5);
        assert_eq!(movement.takeoff_until, 34);

        let mut distance = Movement::default();
        distance.observe_medium(true, false);
        distance.recover_fall(10, false, false, &c, 1.0, -0.01);
        assert!(distance.aerial());
        let mut attached = Movement::default();
        attached.observe_medium(false, false);
        assert!(attached.aerial());
    }

    #[test]
    fn flight_key_pitch_preserves_level_forward_and_adds_vertical_thrust() {
        let mut throttle = Throttle::default();
        let input = Input {
            strafe: 0.0,
            forward: 0.9,
            yaw: 0.0,
            pitch: 70.0,
            sprint: false,
            up: true,
            down: false,
            grounded: false,
            launch_clear: false,
            near_terrain: false,
            terrain_altitude: f64::INFINITY,
            raw_forward: 1.0,
            raw_strafe: 0.0,
            wet: false,
            submerged: false,
            key_pitch: true,
            flight_speed: None,
        };
        let next = volitans_velocity(&mut throttle, [0.0; 3], input, 0.38, true);
        assert!((next[1] - 0.45).abs() < 1e-9);
        assert!((next[2] - 0.38 * 4.0 * 0.975 * 0.35).abs() < 1e-9);
    }

    #[test]
    fn takeoff_and_landing_lock_end_at_exact_tick() {
        let state = Movement {
            lift_at: 115,
            landing_until: 220,
            ..Movement::default()
        };
        assert!(state.locked(114));
        assert!(state.locked(219));
        assert!(!state.locked(220));
        let state = Movement {
            lift_at: 115,
            ..Movement::default()
        };
        assert!(!state.locked(115));
    }
}
