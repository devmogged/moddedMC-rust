//! Grounded entity collisions from the Create 6.0.10 carriage contact path.
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use moddedmc_api::{
    InterfaceUnavailable,
    abi::SOUND_NEUTRAL,
    content::World,
    entities::{ENTITY_PLAYER, EntityChange, SET_MOTION},
    mobs::{self, MonsterCategory},
};

use crate::collider::{self, Frame};

use super::{carriage::Train, driving};

const MIN_SPEED: f64 = 0.35_f32 as f64;
const RECENT_CONTACT_TICKS: u64 = 3;
const DAMAGE: &str = crate::release_damage_keys::RUN_OVER;
static MONSTERS: OnceLock<MonsterCategory> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = MONSTERS.set(mobs::require_monster_category()?);
    Ok(())
}

pub(super) struct Step {
    pub train_id: i32,
    driver: Option<i32>,
    controlled_carriage: Option<usize>,
    before: Vec<Frame>,
}

#[derive(Default)]
pub(super) struct Contacts(HashMap<(i32, usize, i32), u64>);

impl Contacts {
    pub(super) fn begin_tick(&mut self, time: u64) {
        self.0
            .retain(|_, last| time.saturating_sub(*last) <= RECENT_CONTACT_TICKS);
    }

    fn is_new(&mut self, train: i32, car: usize, actor: i32, time: u64) -> bool {
        // Match the released carriage's recently colliding window. The push
        // from a first impact must not become a faster second hit just because
        // the entity's body is still in contact on the next tick.
        self.0
            .insert((train, car, actor), time)
            .is_none_or(|last| time.saturating_sub(last) > RECENT_CONTACT_TICKS)
    }
}

impl Step {
    pub(super) fn capture(
        train: &Train,
        driver: Option<i32>,
        controlled_carriage: Option<usize>,
    ) -> Option<Self> {
        if train.derailed
            || train.portable_definition().is_some()
            || !super::build_limits::train_impacts_enabled()
        {
            return None;
        }
        Some(Self {
            train_id: train.id,
            driver,
            controlled_carriage,
            before: train
                .carriages
                .iter()
                .map(super::carriage::Carriage::collision_frame)
                .collect(),
        })
    }

    pub(super) fn resolve(
        self,
        world: World<'_>,
        train: &Train,
        contacts: &mut Contacts,
        struck: &mut HashSet<i32>,
        time: u64,
    ) {
        for (car, (before, carriage)) in self.before.into_iter().zip(&train.carriages).enumerate() {
            let after = carriage.collision_frame();
            let movement = before.displacement_to(after);
            if length(movement) <= MIN_SPEED {
                continue;
            }
            let controller = self
                .driver
                .filter(|_| self.controlled_carriage == Some(car));
            let mut fatal = false;
            collider::grounded_train_contacts(world, &carriage.blocks, before, after, |body| {
                let Some(view) = body.view() else { return };
                if Some(body.id()) == self.driver
                    || (view.kind & ENTITY_PLAYER != 0
                        && !matches!(driving::game_mode(body), Some(0 | 2)))
                {
                    return;
                }
                if !contacts.is_new(self.train_id, car, body.id(), time) {
                    return;
                }
                let is_monster = MONSTERS.get().is_some_and(|api| api.contains(body));
                let Some((damage, motion)) = impact(movement, view.motion, is_monster) else {
                    return;
                };
                if !struck.insert(body.id()) {
                    return;
                }
                // Test the effect of real damage, not the nominal amount before
                // armor, immunity or a surviving totem.
                let alive =
                    controller.is_some() && driving::health(body).is_some_and(|hp| hp > 0.0);
                let hurt = body.hurt(DAMAGE, damage);
                fatal |= alive && hurt && driving::health(body) == Some(0.0);
                body.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..EntityChange::default()
                });
                if let Some(effects) = crate::EFFECTS.get() {
                    effects.play_sound(
                        world,
                        view.position,
                        "minecraft:entity.player.attack.crit",
                        SOUND_NEUTRAL,
                        1.0,
                        0.75,
                    );
                }
            });
            if fatal && let Some(player) = controller {
                driving::award_roadkill(world, player);
            }
        }
    }
}

fn length(vector: [f64; 3]) -> f64 {
    vector[0].hypot(vector[1]).hypot(vector[2])
}

fn impact(movement: [f64; 3], velocity: [f64; 3], monster: bool) -> Option<(f32, [f64; 3])> {
    let relative = std::array::from_fn(|i| movement[i] - velocity[i]);
    let speed = length(relative);
    // The previous hit can leave a separating body inside the swept bounds
    // for a tick (or pinned by terrain). Its outgoing knockback isn't a
    // fresh collision just because the unsigned relative speed is large.
    let closing: f64 = movement.into_iter().zip(relative).map(|(a, b)| a * b).sum();
    if !speed.is_finite() || speed <= MIN_SPEED || length(movement) <= MIN_SPEED || closing <= 0.0 {
        return None;
    }
    let speed = if monster { speed * 2.0 } else { speed };
    let flat = movement[0].hypot(movement[2]);
    let horizontal = if flat > 0.0 {
        [movement[0] / flat, 0.25, movement[2] / flat]
    } else {
        [0.0, 0.25, 0.0]
    };
    let motion = std::array::from_fn(|i| velocity[i] + horizontal[i] * speed * 4.0 + relative[i]);
    let magnitude = length(motion);
    let motion = if magnitude > 3.0 {
        motion.map(|value| value * (3.0 / magnitude))
    } else {
        motion
    };
    Some(((speed * 16.0).trunc() as i32 as f32, motion))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impact_needs_both_train_and_relative_speed() {
        assert!(impact([MIN_SPEED, 0.0, 0.0], [0.0, 0.0, 0.0], false).is_none());
        assert!(impact([0.5, 0.0, 0.0], [0.25, 0.0, 0.0], false).is_none());
        assert!(impact([0.1, 0.0, 0.0], [-1.0, 0.0, 0.0], true).is_none());
        let (passive, motion) = impact([-0.5, 0.0, 0.0], [0.0; 3], false).unwrap();
        assert_eq!(passive, 8.0);
        assert_eq!(motion, [-2.5, 0.5, 0.0]);
        let (hostile, motion) = impact([-0.5, 0.0, 0.0], [0.0; 3], true).unwrap();
        assert_eq!(hostile, 16.0);
        assert!((length(motion) - 3.0).abs() < 1e-12 && motion[0] < 0.0 && motion[1] > 0.0);
    }

    #[test]
    fn outgoing_knockback_does_not_become_another_hit() {
        assert!(impact([-0.6, 0.0, 0.0], [-2.98, 0.59, 0.0], false).is_none());
        let (head_on, _) = impact([-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], false).unwrap();
        assert_eq!(head_on, 16.0);
    }

    #[test]
    fn a_carriages_contact_rearms_only_after_three_clear_ticks() {
        let mut contacts = Contacts::default();
        assert!(contacts.is_new(10, 0, 4, 20));
        assert!(!contacts.is_new(10, 0, 4, 21));
        contacts.begin_tick(24);
        assert!(!contacts.is_new(10, 0, 4, 24));
        assert!(contacts.is_new(10, 1, 4, 24));
        contacts.begin_tick(28);
        assert!(contacts.is_new(10, 0, 4, 28));
    }
}
