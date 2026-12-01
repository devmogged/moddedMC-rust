//! Cindervane 0.9.88 aerial chase, melee alignment, fire stance and ability hold.
use super::{Abilities, air};
use crate::{
    ENTITIES,
    flight::{add, offset},
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityChange, EntityView, SET_MOTION},
    tick_count,
};

const TAKEOFF_TICKS: u64 = 23;
const POST_ABILITY_CHASE_TICKS: u64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlightPhase {
    Launch,
    Cruise,
    Dive,
    Landing,
}

#[derive(Default)]
pub(super) struct Course {
    target: Option<i32>,
    decision: u64,
    next_bomb: u64,
    next_chase: u64,
    was_busy: bool,
    last_seen: Option<air::Point>,
    grounded_since: Option<u64>,
    launch_until: Option<u64>,
    landing: bool,
    diving: bool,
}

impl Course {
    pub(super) fn active(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn phase(&self, now: u64) -> Option<FlightPhase> {
        self.active().then_some({
            if self.launching(now) {
                FlightPhase::Launch
            } else if self.landing {
                FlightPhase::Landing
            } else if self.diving {
                FlightPhase::Dive
            } else {
                FlightPhase::Cruise
            }
        })
    }

    fn launching(&self, now: u64) -> bool {
        self.launch_until.is_some_and(|end| now < end)
    }

    pub(super) fn attack_finished(&mut self, now: u64) {
        if self.active() {
            self.was_busy = false;
            self.next_chase = now + POST_ABILITY_CHASE_TICKS;
        }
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
        let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
            || air::water(world, view.position);
        let target_view = ENTITIES
            .get()
            .and_then(|e| e.with_entity(world, id, |t| t.view()))
            .flatten();
        let anchor = target_view.map(|v| air::movement_view(world, id, v));
        let target_position = target_view.map_or(feet, |v| v.position);
        let mut feet = anchor.map_or(feet, |a| a.position);
        let velocity = anchor.map_or(velocity, |a| a.motion);
        let movement_anchor = crate::combat_volitans::water::anchor(world, id);
        let surface = visible && movement_anchor.is_some_and(|a| a.wet);
        let center_y = movement_anchor
            .filter(|a| a.id != id)
            .and_then(|a| {
                ENTITIES
                    .get()?
                    .with_entity(world, a.id, |e| e.body())
                    .flatten()
            })
            .map_or(center[1], |b| (b.min[1] + b.max[1]) * 0.5);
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
                crate::landing::forget(mob.id());
                abilities.end_ai_fire();
                *self = Self::default();
            }
            return false;
        }
        let now = tick_count();
        if self.target != Some(id) {
            abilities.end_ai_fire();
            *self = Self {
                target: Some(id),
                next_bomb: now + 160,
                ..Self::default()
            };
        }
        if visible {
            self.last_seen = Some(feet);
        }
        if takeoff && self.launch_until.is_none() {
            self.launch_until = Some(now + TAKEOFF_TICKS);
        }
        if self.launch_until.is_some() {
            if self.launching(now) && launch_lift(world, mob, view) {
                return true;
            }
            self.launch_until = None;
            if view.on_ground {
                air::stop(mob);
                *self = Self::default();
                return false;
            }
        }
        // Once a landing has been accepted, the flight handoff owns movement.
        // No new attack or Fire Body activation may interrupt the descent.
        if self.landing {
            if !target_air && !surface && landing_available(world, mob, view, feet) {
                air::land(world, mob, view, feet, 0.45);
                return true;
            }
            self.landing = false;
            self.grounded_since = None;
            crate::landing::forget(mob.id());
        }
        self.diving = false;
        let prey = super::bite_only_prey(world, mob, id);
        if prey || surface {
            abilities.update_ai_fire(now, gap, visible, wet, true);
        } else if abilities.air_fire(now, gap, visible, wet) {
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
            self.attack_finished(now);
        }
        if visible && !target_air && !surface && !takeoff {
            let since = *self.grounded_since.get_or_insert(now);
            if now.saturating_sub(since) >= 30 && landing_available(world, mob, view, feet) {
                self.landing = true;
                self.diving = false;
                abilities.end_ai_fire();
                air::land(world, mob, view, feet, 0.45);
                return true;
            }
        } else {
            self.grounded_since = None;
        }
        let delta = offset(target_position, view.position);
        let origin = mob.body().map_or(view.position, |body| {
            std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5)
        });
        let facing = aim_dot(view.head_yaw, view.pitch, offset(center, origin));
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
        if visible && now >= self.decision && now >= self.next_chase && abilities.ai_ready(now) {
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
        let diving = can_dive(view, feet, center_y, target_air, visible, surface, gap);
        let (dest, speed) = if surface {
            (
                air::surface_lane(world, mob, view, feet, 12.0, 6.0, 1.0).unwrap_or(view.position),
                0.7,
            )
        } else if visible && gap <= 5.75 {
            (air::melee(view, feet), 1.2 * 0.60)
        } else if diving {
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
        self.diving = diving;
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

/// DragonTakeoff applies a 0.12 upward floor for its 23-tick sequence.
/// A blocked ceiling ends the lift rather than pushing into it.
fn launch_lift(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    let Some(body) = mob.body() else { return false };
    if !crate::flight_route::motion_clear(world, mob, body, view.position, [0.0, 1.5, 0.0]) {
        return false;
    }
    if let Some(ai) = crate::MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(mobs) = crate::MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0, view.motion[1].max(0.12), 0.0],
        ..Default::default()
    });
    true
}

fn landing_available(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    feet: air::Point,
) -> bool {
    let separation = mob
        .body()
        .map_or(5.0, |b| ((b.max[0] - b.min[0]) * 0.5 + 3.0).max(5.0));
    crate::landing::choose(world, mob, view, feet, separation).is_some()
}

/// DragonAirCombatHelper.shouldDiveChase requires an airborne target and
/// measures height advantage to the movement anchor's center, not its feet.
fn can_dive(
    view: EntityView,
    feet: air::Point,
    center_y: f64,
    target_air: bool,
    visible: bool,
    surface: bool,
    gap: f64,
) -> bool {
    target_air && visible && !surface && gap > 5.75 && air::dive(view, [feet[0], center_y, feet[2]])
}

/// CindervaneAirCombatMovementBehaviour.isFacingTarget: head yaw and pitch
/// versus the target's center, not just the horizontal body heading.
fn aim_dot(yaw: f32, pitch: f32, delta: air::Point) -> f64 {
    if air::length(delta) <= 1e-3 {
        return 1.0;
    }
    let (sin, cos) = f64::from(pitch).to_radians().sin_cos();
    let forward = air::forward(yaw);
    air::dot([forward[0] * cos, -sin, forward[2] * cos], air::unit(delta))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_target_requires_pitch_as_well_as_yaw() {
        assert!(aim_dot(0.0, 75.0, [0.0, -12.0, 3.0]) > 0.99);
        assert!(aim_dot(0.0, 0.0, [0.0, -12.0, 3.0]) < 0.35);
        assert!(aim_dot(0.0, -75.0, [0.0, -12.0, 3.0]) < 0.0);
        assert_eq!(aim_dot(90.0, 30.0, [0.0; 3]), 1.0);
    }

    #[test]
    fn dive_requires_airborne_target_and_center_height_advantage() {
        let view = EntityView {
            position: [0.0, 20.0, 0.0],
            ..Default::default()
        };
        let feet = [42.0, 12.0, 0.0];
        assert!(can_dive(view, feet, 13.0, true, true, false, 20.0));
        assert!(!can_dive(view, feet, 13.1, true, true, false, 20.0));
        assert!(!can_dive(view, feet, 13.0, false, true, false, 20.0));
        assert!(!can_dive(view, feet, 13.0, true, false, false, 20.0));
        assert!(!can_dive(
            view,
            [42.1, 12.0, 0.0],
            13.0,
            true,
            true,
            false,
            20.0
        ));
    }

    #[test]
    fn launch_expiry_and_post_attack_chase_are_tick_exact() {
        let mut course = Course {
            target: Some(1),
            launch_until: Some(123),
            ..Default::default()
        };
        assert_eq!(course.phase(100), Some(FlightPhase::Launch));
        assert_eq!(course.phase(122), Some(FlightPhase::Launch));
        assert_eq!(course.phase(123), Some(FlightPhase::Cruise));
        course.diving = true;
        assert_eq!(course.phase(124), Some(FlightPhase::Dive));
        course.landing = true;
        assert_eq!(course.phase(125), Some(FlightPhase::Landing));
        course.attack_finished(130);
        assert_eq!(course.next_chase, 138);
        assert!(!course.was_busy);
    }
}
