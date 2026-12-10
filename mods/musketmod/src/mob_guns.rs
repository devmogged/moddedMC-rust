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
