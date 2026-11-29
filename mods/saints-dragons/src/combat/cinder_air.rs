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
    grounded_since: Option<u64>,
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
        let target_view = ENTITIES
            .get()
            .and_then(|e| e.with_entity(world, id, |t| t.view()))
            .flatten();
        let anchor = target_view.map(|v| air::movement_view(world, id, v));
        let mut feet = anchor.map_or(feet, |a| a.position);
        let velocity = anchor.map_or(velocity, |a| a.motion);
        let surface =
            visible && crate::combat_volitans::water::anchor(world, id).is_some_and(|a| a.wet);
        let surface_height = if surface {
            air::surface_height(world, feet)
        } else {
            None
        };
        if surface {
            feet[1] = surface_height.unwrap_or(view.position[1] - 6.0);
        }
        let target_air = target_view.is_some_and(|v| air::target_airborne(world, id, v, 2.0));
        let takeoff = view.on_ground
            && (surface || anchor.is_some_and(|v| air::target_high(world, view, v)))
            && visible
            && !abilities.busy()
            && air::takeoff_clear(world, mob, view)
            && air::prefers_air(false, true, gap, false);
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
        if visible && !target_air && !surface && !takeoff {
            let since = *self.grounded_since.get_or_insert(now);
            if now.saturating_sub(since) >= 30 {
                let separation = mob
                    .body()
                    .map_or(5.0, |b| ((b.max[0] - b.min[0]) * 0.5 + 3.0).max(5.0));
                if crate::landing::choose(world, mob, view, feet, separation).is_some() {
                    air::land(world, mob, view, feet, 0.45);
                    return true;
                }
            }
        } else {
            self.grounded_since = None;
        }
        if takeoff {
            air::steer(
                world,
                mob,
                view,
                add(view.position, [0.0, 8.0, 0.0]),
                center,
                air::flight_speed(mob, "cindervane", 0.60),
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
        let (dest, speed) = if surface {
            (
                air::surface_lane(world, mob, view, feet, 12.0, 6.0, 1.0).unwrap_or(view.position),
                0.7,
            )
        } else if visible && gap <= 5.75 {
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
        let diving = visible && !surface && gap > 5.75 && air::dive(view, feet);
        air::steer_flight(
            world,
            mob,
            view,
            dest,
            visible.then_some(center),
            speed * air::flight_speed(mob, "cindervane", 0.60) / 0.60,
            30.0,
            !diving,
            diving,
        );
        true
    }
}
