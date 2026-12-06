//! Source rules for vanilla mob gun goals (Musket Mod 1.5.4).
pub(crate) mod runtime;

use crate::ballistics::{GRAVITY, Profile, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GunMob {
    Pillager,
    Skeleton,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

impl GunMob {
    /// The source rolls a named loot table only after the chance succeeds.
    /// The host must evaluate the actual table, including datapack overrides.
    pub fn spawn_weapon_table(
        self,
        difficulty: Difficulty,
        roll: impl FnOnce() -> f32,
    ) -> Option<&'static str> {
        // AbstractSkeletonMixin checks difficulty before drawing from the mob RNG.
        if self == Self::Skeleton && difficulty == Difficulty::Easy {
            return None;
        }
        let roll = roll();
        if !(0.0..1.0).contains(&roll) {
            return None;
        }
        let config = crate::config::get();
        match self {
            Self::Pillager if roll < config.pistol_pillager_chance as f32 => {
                Some("musketmod:pillager_weapon")
            }
            Self::Skeleton if roll < config.musket_skeleton_chance as f32 => {
                Some("musketmod:skeleton_weapon")
            }
            _ => None,
        }
    }
}

/// The gun goal aims between the target's eye and half-height, compensating
/// for predicted bullet drop using the source gun's speed.
pub fn aim_at(
    origin: Vec3,
    target: Vec3,
    target_eye_y: f64,
    target_mid_y: f64,
    distance: f64,
    gun: Profile,
) -> Option<Vec3> {
    if !distance.is_finite() || distance < 0.0 || gun.muzzle_speed <= 0.0 {
        return None;
    }
    let ticks = 20.0 * distance / gun.muzzle_speed;
    let drop = 0.5 * ticks * ticks * GRAVITY * (1.0 - gun.drop_reduction);
    Vec3([
        target.0[0] - origin.0[0],
        (target_eye_y + target_mid_y) * 0.5 + drop - origin.0[1],
        target.0[2] - origin.0[2],
    ])
    .normalized()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Movement {
    Keep,
    Stop,
    Approach(f64),
    Strafe { forward: f32, sideways: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GunAction {
    None,
    Reload,
    Fire { uniform_spread: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decision {
    pub movement: Movement,
    pub release_use: bool,
    pub action: GunAction,
}

/// Snapshot of native state before the goal makes any gameplay RNG draws.
pub struct Tick {
    pub distance: f32,
    pub visible: bool,
    pub loaded: bool,
    pub ready: bool,
    pub using_item: bool,
    pub using_gun: bool,
    pub hard: bool,
}

#[derive(Debug)]
pub struct Goal {
    mob: GunMob,
    see_time: i32,
    attack_delay: u16,
    path_delay: u16,
    strafe_time: i32,
    clockwise: bool,
    backwards: bool,
}

impl Goal {
    pub fn new(mob: GunMob) -> Self {
        Self {
            mob,
            see_time: 0,
            attack_delay: 0,
            path_delay: 0,
            strafe_time: -1,
            clockwise: false,
            backwards: false,
        }
    }

    pub fn stop(&mut self) {
        self.see_time = 0;
        if self.mob == GunMob::Skeleton {
            self.attack_delay = 0;
        }
    }

    pub fn on_ready(&mut self, hard: bool, bounded: impl FnOnce(i32) -> i32) {
        match self.mob {
            GunMob::Pillager => self.attack_delay = 20 + bounded(20) as u16,
            GunMob::Skeleton => {
                self.attack_delay = self.attack_delay.max(if hard { 20 } else { 40 });
            }
        }
    }

    /// Called only while the native goal has a live target and a usable gun.
    /// The native goal owns look control, navigation, stack mutation and firing.
    pub fn tick(
        &mut self,
        input: Tick,
        mut bounded: impl FnMut(i32) -> i32,
        mut unit: impl FnMut() -> f32,
    ) -> Decision {
        let release_use = input.using_item && input.using_gun && input.loaded;
        let loading = input.using_item && !release_use;
        let ready = input.ready || release_use;
        if release_use {
            self.on_ready(input.hard, &mut bounded);
        }
        if input.visible != (self.see_time > 0) {
            self.see_time = 0;
        }
        self.see_time = self
            .see_time
            .saturating_add(if input.visible { 1 } else { -1 });

        let (movement, action) = match self.mob {
            GunMob::Pillager => {
                let walk = (input.distance > 8.0 || self.see_time < 5) && self.attack_delay == 0;
                let movement = if walk {
                    self.path_delay = self.path_delay.saturating_sub(1);
                    if self.path_delay == 0 {
                        self.path_delay = 20 + bounded(21) as u16;
                        Movement::Approach(if ready || loading { 0.5 } else { 1.0 })
                    } else {
                        Movement::Keep
                    }
                } else {
                    self.path_delay = 0;
                    Movement::Stop
                };
                let action = if ready {
                    if self.attack_delay > 0 {
                        self.attack_delay -= 1;
                        GunAction::None
                    } else if input.visible {
                        GunAction::Fire {
                            uniform_spread: 2.0,
                        }
                    } else {
                        GunAction::None
                    }
                } else if !walk && !input.loaded && !loading {
                    GunAction::Reload
                } else {
                    GunAction::None
                };
                (movement, action)
            }
            GunMob::Skeleton => {
                if input.distance < 15.0 && self.see_time >= 20 {
                    self.strafe_time += 1;
                } else {
                    self.strafe_time = -1;
                }
                if self.strafe_time >= 20 {
                    self.clockwise ^= unit() < 0.3;
                    self.backwards ^= unit() < 0.3;
                    self.strafe_time = 0;
                }
                let movement = if self.strafe_time >= 0 {
                    if input.distance > 11.25 {
                        self.backwards = false;
                    } else if input.distance < 3.75 {
                        self.backwards = true;
                    }
                    Movement::Strafe {
                        forward: if self.backwards { -0.5 } else { 0.5 },
                        sideways: if self.clockwise { 0.5 } else { -0.5 },
                    }
                } else {
                    Movement::Approach(1.0)
                };
                if self.see_time < -60 {
                    self.attack_delay = self.attack_delay.max(20);
                }
                let action = if self.attack_delay > 0 {
                    self.attack_delay -= 1;
                    GunAction::None
                } else if ready && input.visible {
                    self.attack_delay = 10;
                    GunAction::Fire {
                        uniform_spread: if input.hard { 2.0 } else { 6.0 },
                    }
                } else if !input.loaded && !loading {
                    GunAction::Reload
                } else {
                    GunAction::None
                };
                (movement, action)
            }
        };
        Decision {
            movement,
            release_use,
            action,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(loaded: bool, using_item: bool) -> Tick {
        Tick {
            distance: 6.0,
            visible: true,
            loaded,
            ready: loaded && !using_item,
            using_item,
            using_gun: using_item,
            hard: false,
        }
    }

    #[test]
    fn equipment_chances_and_easy_skeleton_exclusion() {
        assert_eq!(
            GunMob::Pillager.spawn_weapon_table(Difficulty::Easy, || 0.199),
            Some("musketmod:pillager_weapon")
        );
        assert_eq!(
            GunMob::Pillager.spawn_weapon_table(Difficulty::Hard, || 0.2),
            None
        );
        assert_eq!(
            GunMob::Skeleton.spawn_weapon_table(Difficulty::Normal, || 0.049),
            Some("musketmod:skeleton_weapon")
        );
        assert_eq!(
            GunMob::Skeleton.spawn_weapon_table(Difficulty::Hard, || 0.05),
            None
        );
        assert_eq!(
            GunMob::Skeleton.spawn_weapon_table(Difficulty::Easy, || panic!("Easy must not draw")),
            None
        );
    }

    #[test]
    fn pillager_stops_after_five_visible_ticks_and_waits_after_reload() {
        let mut goal = Goal::new(GunMob::Pillager);
        assert_eq!(
            goal.tick(tick(false, false), |_| 0, || 0.9).movement,
            Movement::Approach(1.0)
        );
        for _ in 0..3 {
            assert_eq!(
                goal.tick(tick(false, false), |_| 0, || 0.9).action,
                GunAction::None
            );
        }
        assert_eq!(
            goal.tick(tick(false, false), |_| 0, || 0.9),
            Decision {
                movement: Movement::Stop,
                release_use: false,
                action: GunAction::Reload
            }
        );
        assert!(goal.tick(tick(true, true), |_| 0, || 0.9).release_use);
        for _ in 0..19 {
            assert_eq!(
                goal.tick(tick(true, false), |_| 0, || 0.9).action,
                GunAction::None
            );
        }
        assert_eq!(
            goal.tick(tick(true, false), |_| 0, || 0.9).action,
            GunAction::Fire {
                uniform_spread: 2.0
            }
        );
    }

    #[test]
    fn skeleton_strafes_and_uses_difficulty_dependent_ready_delay() {
        for (hard, delay, spread) in [(false, 40, 6.0), (true, 20, 2.0)] {
            let mut goal = Goal::new(GunMob::Skeleton);
            let mut input = tick(true, true);
            input.hard = hard;
            assert!(goal.tick(input, |_| 0, || 0.9).release_use);
            for _ in 1..delay {
                let mut input = tick(true, false);
                input.hard = hard;
                assert_eq!(goal.tick(input, |_| 0, || 0.9).action, GunAction::None);
            }
            let mut input = tick(true, false);
            input.hard = hard;
            input.distance = 3.0;
            let decision = goal.tick(input, |_| 0, || 0.9);
            assert_eq!(
                decision.movement,
                Movement::Strafe {
                    forward: -0.5,
                    sideways: -0.5
                }
            );
            assert_eq!(
                decision.action,
                GunAction::Fire {
                    uniform_spread: spread
                }
            );
        }
    }

    #[test]
    fn combat_random_is_drawn_only_at_source_decisions() {
        let mut pillager = Goal::new(GunMob::Pillager);
        let mut bounds = Vec::new();
        for _ in 0..5 {
            pillager.tick(
                tick(false, false),
                |bound| {
                    bounds.push(bound);
                    0
                },
                || panic!("pillager does not strafe"),
            );
        }
        assert_eq!(bounds, [21]);
        pillager.tick(
            tick(true, true),
            |bound| {
                bounds.push(bound);
                19
            },
            || panic!("pillager does not strafe"),
        );
        assert_eq!(bounds, [21, 20]);

        let mut skeleton = Goal::new(GunMob::Skeleton);
        let mut rolls = 0;
        for _ in 0..40 {
            skeleton.tick(
                tick(false, false),
                |_| panic!("skeleton has no random delay"),
                || {
                    rolls += 1;
                    0.5
                },
            );
        }
        assert_eq!(rolls, 2);
    }

    #[test]
    fn aim_compensates_drop_less_for_scoped_musket() {
        let aim = |gun| {
            aim_at(
                Vec3([0.0, 1.5, 0.0]),
                Vec3([90.0, 0.0, 0.0]),
                2.0,
                1.0,
                90.0,
                gun,
            )
            .unwrap()
        };
        let ordinary = aim(crate::ballistics::profile("musket").unwrap());
        let scoped = aim(crate::ballistics::profile("musket_with_scope").unwrap());
        assert!(ordinary.0[1] > scoped.0[1] && scoped.0[1] > 0.0);
    }

    #[test]
    fn skeleton_ready_delay_is_applied_even_before_a_target_returns() {
        let mut goal = Goal::new(GunMob::Skeleton);
        goal.on_ready(true, |_| panic!("skeleton ready must not draw"));
        for _ in 0..20 {
            assert_eq!(
                goal.tick(tick(true, false), |_| 0, || 0.9).action,
                GunAction::None
            );
        }
        assert!(matches!(
            goal.tick(tick(true, false), |_| 0, || 0.9).action,
            GunAction::Fire { .. }
        ));
    }

    #[test]
    fn foreign_item_use_slows_approach_without_releasing_or_reloading() {
        let mut goal = Goal::new(GunMob::Pillager);
        let mut input = tick(false, true);
        input.using_gun = false;
        assert_eq!(
            goal.tick(input, |_| 0, || 0.9).movement,
            Movement::Approach(0.5)
        );
        for _ in 0..4 {
            let mut input = tick(false, true);
            input.using_gun = false;
            let decision = goal.tick(input, |_| 0, || 0.9);
            assert_eq!(decision.action, GunAction::None);
            assert!(!decision.release_use);
        }
        assert_eq!(
            goal.tick(tick(false, false), |_| 0, || 0.9).action,
            GunAction::Reload
        );

        let mut input = tick(true, true);
        input.using_gun = false;
        input.ready = true;
        let decision = goal.tick(input, |_| 0, || 0.9);
        assert!(!decision.release_use);
        assert!(matches!(decision.action, GunAction::Fire { .. }));
    }
}
