//! Cindervane 0.9.88 aerial chase, melee alignment, fire stance and ability hold.
use super::{Abilities, air};
use crate::{
    ENTITIES,
    flight::{add, offset},
    hunt,
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityView},
    tick_count,
};

#[derive(Default)]
pub(super) struct Course {
    target: Option<i32>,
    decision: u64,
    next_bomb: u64,
    next_chase: u64,
    was_busy: bool,
    last_seen: Option<air::Point>,
}

impl Course {
    pub(super) fn active(&self) -> bool {
        self.target.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        id: i32,
        feet: air::Point,
        center: air::Point,
        velocity: air::Point,
        gap: f64,
        visible: bool,
        abilities: &mut Abilities,
    ) -> bool {
        let wet = air::water(world, view.position);
        let target_air = ENTITIES
            .get()
            .and_then(|e| {
                e.with_entity(world, id, |t| {
                    t.view()
                        .is_some_and(|v| !v.on_ground && !air::water(world, v.position))
                })
            })
            .unwrap_or(false);
        let takeoff = view.on_ground
            && target_air
            && visible
            && feet[1] - view.position[1] > 4.5
            && air::prefers_air(false, true, gap, false)
            && air::fit(world, mob, view, add(view.position, [0.0, 4.0, 0.0])).is_some();
        if wet || (view.on_ground && !takeoff) {
            if self.active() {
                air::stop(mob);
                *self = Self::default();
            }
            return false;
        }
        let now = tick_count();
        if self.target != Some(id) {
            *self = Self {
                target: Some(id),
                next_bomb: now + 160,
                ..Self::default()
            };
        }
        if visible {
            self.last_seen = Some(feet);
        }
        if abilities.air_fire(now, gap, visible, wet) {
            crate::audio::fire_body_start(world, mob);
            air::hold(mob);
            return true;
        }
        if abilities.busy() {
            self.was_busy = true;
            air::hold(mob);
            return true;
        }
        if self.was_busy {
            self.was_busy = false;
            self.next_chase = now + 8;
        }
        if takeoff {
            air::steer(
                world,
                mob,
                view,
                add(view.position, [0.0, 8.0, 0.0]),
                center,
                0.60,
                30.0,
            );
            return true;
        }
        let prey = ENTITIES
            .get()
            .and_then(|e| e.with_entity(world, id, |t| hunt::prey_type("cindervane", t.type_id())))
            .unwrap_or(false);
        let delta = offset(feet, view.position);
        let facing = air::dot(
            air::forward(view.yaw),
            air::horizontal(delta, air::forward(view.yaw)),
        );
        let surface = air::water(world, feet);
        let bomb = surface && now >= self.next_bomb;
        if bomb {
            self.next_bomb = now + 100;
        }
        if visible
            && !prey
            && bomb
            && (-18.0..=-4.0).contains(&delta[1])
            && delta[0].hypot(delta[2]) <= 12.0
            && facing >= 0.35
            && abilities.air_attack(now, id, gap, true, false, true)
        {
            self.was_busy = true;
            if let Some(attack) = abilities.active() {
                crate::audio::attack(world, mob, attack);
            }
            air::hold(mob);
            return true;
        }
        if visible && now >= self.decision && now >= self.next_chase {
            self.decision = now + 6;
            if abilities.air_attack(now, id, gap, facing >= 0.25, prey, false) {
                self.was_busy = true;
                if let Some(attack) = abilities.active() {
                    crate::audio::attack(world, mob, attack);
                }
                air::hold(mob);
                return true;
            }
        }
        let (dest, speed) = if visible && gap <= 5.75 {
            (air::melee(view, feet), 1.2 * 0.60)
        } else if visible && air::dive(view, feet) {
            (
                add(air::predict(feet, velocity, 3.0, 12.0), [0.0, -0.25, 0.0]),
                3.5 * 0.60,
            )
        } else if visible {
            (
                add(air::predict(feet, velocity, 4.0, 12.0), [0.0, 0.5, 0.0]),
                2.3 * 0.60,
            )
        } else if let Some(last) = self.last_seen {
            (last, 2.3 * 0.60)
        } else {
            air::hold(mob);
            return true;
        };
        air::steer(
            world,
            mob,
            view,
            dest,
            if visible { center } else { dest },
            speed,
            30.0,
        );
        true
    }
}
