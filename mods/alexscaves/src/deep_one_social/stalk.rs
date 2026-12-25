//! The released loaded stalking reaction: check the observer, then sample a path.

use moddedmc_api::{
    abi::{EntityView, MobNavigator},
    entities::Entity,
    mob_ai::MobAi,
    mobs,
};

use crate::{
    deep_one_mage,
    deep_one_reputation::{STALKED, distance2},
    mob_catalog,
};

const GAZE_ANGLE: f64 = 1.200_000_047_683_715_8;
const TOWARD_CONE: f64 = 1.570_796_370_506_286_6;

#[derive(Default)]
pub(super) struct Stalking {
    being_watched: bool,
    look_delay: i16,
    chase_ticks: u8,
    execution: u16,
    move_target: Option<[f64; 3]>,
    swimming: Option<bool>,
}

impl Stalking {
    pub(super) fn start(&mut self) {
        self.chase_ticks = 0;
        self.execution = 0;
        self.swimming = None;
    }

    pub(super) fn stop(&mut self) {
        self.start();
        self.being_watched = false;
        self.move_target = None;
    }

    fn steer(&mut self, mob: Entity<'_>, ai: MobAi, swimming: bool) {
        if self.swimming != Some(swimming)
            && ai.set_navigator(
                mob,
                if swimming {
                    MobNavigator::AmphibiousSwimmer
                } else {
                    MobNavigator::Ground
                },
            )
        {
            self.swimming = Some(swimming);
        }
    }

    /// Returns whether the released corner threshold was reached this tick.
    pub(super) fn tick(&mut self, mob: Entity<'_>, player: Entity<'_>, ai: MobAi) -> bool {
        let (Some(at), Some(own), Some(eye), Some(body)) =
            (player.view(), mob.view(), mob.eye_height(), mob.body())
        else {
            return false;
        };
        self.execution = self.execution.saturating_add(1);
        let distance_squared = distance2(at.position, own.position);
        if distance_squared <= 64. && self.being_watched {
            self.chase_ticks = self.chase_ticks.saturating_add(1);
        }
        if distance_squared > 1600. {
            self.chase_ticks = 0;
        }
        let last_attacker = ai
            .last_hurt_by(mob)
            .is_some_and(|(id, _)| player.id() == id);
        if self.chase_ticks >= if last_attacker { 10 } else { 60 } {
            return true;
        }
        let recheck = self.look_delay < 0;
        self.look_delay -= 1;
        if recheck {
            let now = player.eye_height().is_some_and(|observer_height| {
                gaze(
                    at,
                    observer_height,
                    [own.position[0], body.min[1] + eye, own.position[2]],
                    distance_squared.sqrt(),
                ) && ai.eye_visibility(player, mob)
            });
            if self.being_watched != now {
                ai.stop(mob);
                self.move_target = None;
                if self.execution > 20
                    && distance_squared < 400.
                    && let Ok(api) = mobs::require()
                {
                    api.fire_criterion_trigger(player, STALKED, "{}");
                }
            }
            self.being_watched = now;
            self.look_delay = 5 + i16::try_from(mob.combat_random_int(5).unwrap_or(0)).unwrap_or(0);
        }
        ai.set_sprinting(mob, false);
        let wet = mob.water_contact().is_some_and(|wet| wet.0);
        if self.swimming.is_none() {
            self.steer(mob, ai, wet && !own.on_ground);
        }
        let away = self.being_watched || mob.combat_random_int(100) == Some(0);
        let mage = mob_catalog::logical_entity_id(mob) == deep_one_mage::ID;
        let horizontal_distance = distance2(
            [at.position[0], own.position[1], at.position[2]],
            own.position,
        )
        .sqrt() as f32;
        for _ in 0..10 {
            if self
                .move_target
                .is_some_and(|target| distance2(target, own.position) >= 9.)
            {
                break;
            }
            if away {
                self.move_target = ai.random_ground_away(mob, 40, 15, at.position);
            } else if let Some(mut target) =
                ai.random_ground_toward(mob, 15, 15, at.position, TOWARD_CONE)
            {
                let mage_offset = if mage {
                    1. + f64::from(mob.combat_random_int(2).unwrap_or(0))
                } else {
                    0.
                };
                if horizontal_distance < 20. {
                    target[1] = at.position[1] + mage_offset;
                }
                self.move_target = Some(target);
            }
        }
        if !away {
            if let Some(eye) = player.eye_height() {
                let [x, y, z] = at.position;
                ai.look_at(mob, [x, y + eye, z]);
            }
            if distance_squared < 144. {
                ai.stop(mob);
                if own.on_ground {
                    self.steer(mob, ai, false);
                }
            }
        }
        if let Some(mut target) = self.move_target
            && distance2(target, own.position) > 9.
            && (self.being_watched || distance_squared >= 144.)
        {
            if target[1] > own.position[1] + 1. {
                self.steer(mob, ai, wet);
            }
            if mage {
                target[1] += 2.;
            }
            ai.walk_to(mob, target, if self.being_watched { 2. } else { 1. });
        }
        false
    }
}

fn gaze(observer: EntityView, eye: f64, focus: [f64; 3], distance: f64) -> bool {
    let yaw = f64::from(observer.yaw).to_radians();
    let pitch = f64::from(observer.pitch).to_radians();
    let forward = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let delta = [
        focus[0] - observer.position[0],
        focus[1] - observer.position[1] - eye,
        focus[2] - observer.position[2],
    ];
    let length = delta[0].hypot(delta[1]).hypot(delta[2]);
    if length < 1.0e-4 {
        return false;
    }
    let dot = forward
        .into_iter()
        .zip(delta)
        .map(|(facing, offset)| facing * offset)
        .sum::<f64>()
        / length;
    dot > 1. - GAZE_ANGLE * (1. + distance * 0.1) / length
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_eye_dot_uses_yaw_pitch_and_not_collision_inflation() {
        let at = EntityView::default();
        assert!(gaze(at, 1.6, [0., 1.6, 13.], 13.));
        assert!(!gaze(at, 1.6, [0., 1.6, -13.], 13.));
        assert!(!gaze(at, 1.6, [13., 1.6, 0.], 13.));
        let up = EntityView { pitch: -70., ..at };
        assert!(gaze(up, 1.6, [0., 13.6, 4.], 12.6));
        assert!(!gaze(at, 1.6, [0., 13.6, 4.], 12.6));
    }
}
