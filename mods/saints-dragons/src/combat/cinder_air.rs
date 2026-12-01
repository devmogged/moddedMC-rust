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
    grounded_since: Option<u64>,
    launch_until: Option<u64>,
    landing: Option<air::Point>,
    diving: bool,
    surface: Option<SurfaceCourse>,
}

impl Course {
    pub(super) fn active(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn busy_uses_course(&self, target_surface: bool) -> bool {
        self.active() && (target_surface || self.surface.is_some() || self.landing.is_some())
    }

    pub(super) fn phase(&self, now: u64) -> Option<FlightPhase> {
        self.active().then_some({
            if self.launching(now) {
                FlightPhase::Launch
            } else if self.landing.is_some() {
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

    fn restart_decisions(&mut self, now: u64, abilities: &mut Abilities) {
        self.next_bomb = now + 160;
        self.decision = now;
        self.next_chase = 0;
        self.was_busy = false;
        abilities.reset_decision_history();
        abilities.reset_fire_decision_age(now);
    }

    fn engage(&mut self, now: u64, id: i32, abilities: &mut Abilities) {
        if !self.active() {
            abilities.end_ai_fire(now);
            self.restart_decisions(now, abilities);
        }
        // A valid replacement target does not restart the released behavior.
        self.target = Some(id);
    }

    // The shared surface helper is scoped to the attack target, independently
    // of the outer combat goal and its attack pacing.
    fn reset_surface_target(
        &mut self,
        now: u64,
        target: SurfaceTarget,
        side: impl FnOnce() -> f64,
    ) -> bool {
        if self.surface.as_ref().is_some_and(|s| s.target == target) {
            return false;
        }
        self.surface = Some(SurfaceCourse::new(now, target, side()));
        true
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
        let feet = anchor.map_or(feet, |a| a.position);
        let velocity = anchor.map_or(velocity, |a| a.motion);
        let movement_anchor = crate::combat_volitans::water::anchor(world, id);
        let surface = movement_anchor.is_some_and(|a| a.wet);
        let anchor_height = movement_anchor
            .and_then(|a| {
                ENTITIES
                    .get()?
                    .with_entity(world, a.id, |e| e.body())
                    .flatten()
            })
            .map_or((center[1] - target_position[1]).max(0.0) * 2.0, |b| {
                b.max[1] - b.min[1]
            });
        let center_y = feet[1] + anchor_height * 0.5;
        let target_air = target_view.is_some_and(|v| air::target_airborne(world, id, v, 2.0));
        let takeoff = view.on_ground
            && (surface || anchor.is_some_and(|v| air::target_high(world, view, v)))
            && visible
            && !abilities.busy()
            && air::takeoff_clear(world, mob, view)
            && air::prefers_air(false, true, gap, false);
        let now = tick_count();
        if wet || (view.on_ground && (!takeoff || self.landing.is_some())) {
            if self.active() {
                air::stop(mob);
                crate::landing::forget(mob.id());
                abilities.end_ai_fire(now);
                *self = Self::default();
            }
            return false;
        }
        self.engage(now, id, abilities);
        if takeoff && self.launch_until.is_none() {
            self.launch_until = Some(now + TAKEOFF_TICKS);
        }
        if self.launch_until.is_some() {
            if self.launching(now) && launch_lift(world, mob, view) {
                abilities.update_ai_fire(now, gap, visible, wet, true);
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
        if let Some(landing_anchor) = self.landing {
            if landing_available(world, mob, view, landing_anchor) {
                air::land(world, mob, view, landing_anchor, 0.45);
                return true;
            }
            self.landing = None;
            self.grounded_since = None;
            crate::landing::forget(mob.id());
        }
        self.diving = false;
        let prey = super::bite_only_prey(world, mob, id);
        if surface {
            self.grounded_since = None;
            let target = ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, id, |t| crate::MOBS.get()?.uuid(t)))
                .flatten()
                .map_or(SurfaceTarget::Entity(id), SurfaceTarget::Uuid);
            if self.reset_surface_target(now, target, || {
                if crate::ai::random(2) == 0 { 1.0 } else { -1.0 }
            }) {
                crate::flight_route::forget(mob.id());
            }
            let course = self.surface.as_mut().expect("surface target initialized");
            if visible {
                course.tick(
                    world,
                    mob,
                    view,
                    id,
                    feet,
                    target_position,
                    center,
                    prey,
                    now,
                    &mut self.next_bomb,
                    abilities,
                );
            }
            return true;
        }
        if self.surface.take().is_some() {
            crate::flight_route::forget(mob.id());
            self.restart_decisions(now, abilities);
        }
        abilities.update_ai_fire(now, gap, visible, wet, true);
        if abilities.busy() {
            self.was_busy = true;
            air::hold(mob);
            return true;
        }
        if self.was_busy {
            self.attack_finished(now);
        }
        // The stance precedes attack selection and claims no movement intent.
        // DragonCombatHandler rejects a new non-bite ability against prey.
        if !prey && abilities.air_fire(now, gap, wet) {
            crate::audio::fire_body_start(world, mob);
            return true;
        }
        if visible && !target_air && !surface && !takeoff {
            let since = *self.grounded_since.get_or_insert(now);
            if now.saturating_sub(since) >= 30 && landing_available(world, mob, view, feet) {
                self.landing = Some(feet);
                self.diving = false;
                air::land(world, mob, view, feet, 0.45);
                return true;
            }
        } else {
            self.grounded_since = None;
        }
        let origin = mob.body().map_or(view.position, |body| {
            std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5)
        });
        let facing = aim_dot(view.head_yaw, view.pitch, offset(center, origin));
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
        let age = mob.age().map_or(now as f64, f64::from);
        let (dest, speed, diving) = if visible && gap <= 5.75 {
            let Some((dest, speed)) = melee_intent(view.position, [feet[0], center_y, feet[2]])
            else {
                air::hold(mob);
                return true;
            };
            (dest, speed, false)
        } else if can_dive(view, feet, center_y, target_air, surface) {
            let predicted = chase_destination(feet, anchor_height, velocity, age, true);
            let floor = mob
                .body()
                .and_then(|body| dive_floor(world, body, view.position, predicted));
            let (dest, diving) = clamp_dive(predicted, view.position[1], floor);
            (dest, 3.5, diving)
        } else {
            (
                chase_destination(feet, anchor_height, velocity, age, false),
                2.3,
                false,
            )
        };
        self.diving = diving;
        air::steer_flight(
            world,
            mob,
            view,
            dest,
            Some(center),
            speed * air::flight_speed(mob, "cindervane", 0.60),
            30.0,
            !diving,
            diving,
        );
        true
    }
}

const SURFACE_BITE_INTERVAL: u64 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfacePhase {
    Reposition,
    Approach,
    Strike,
    Egress,
}

#[derive(Clone, Copy)]
struct SurfacePass {
    entry: air::Point,
    strike: air::Point,
    exit: air::Point,
    heading: air::Point,
}

impl SurfacePass {
    fn plan(at: air::Point, focus: air::Point, fallback: air::Point) -> Self {
        let heading = air::horizontal(offset(focus, at), fallback);
        let strike = add(focus, [0.0, 0.75, 0.0]);
        Self {
            entry: add(add(strike, air::scale(heading, -12.0)), [0.0, 6.0, 0.0]),
            strike,
            exit: add(add(strike, air::scale(heading, 12.0)), [0.0, 6.0, 0.0]),
            heading,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceTarget {
    Uuid([u8; 16]),
    Entity(i32),
}

struct SurfaceCourse {
    target: SurfaceTarget,
    phase: SurfacePhase,
    phase_since: u64,
    next_bite: u64,
    next_position: u64,
    next_validation: u64,
    side: f64,
    destination: Option<air::Point>,
    pass: Option<SurfacePass>,
    bitten: bool,
}

impl SurfaceCourse {
    fn new(now: u64, target: SurfaceTarget, side: f64) -> Self {
        Self {
            target,
            phase: SurfacePhase::Reposition,
            phase_since: now,
            next_bite: now + 20,
            next_position: 0,
            next_validation: 0,
            side,
            destination: None,
            pass: None,
            bitten: false,
        }
    }

    fn finish(&mut self, now: u64) {
        self.phase = SurfacePhase::Reposition;
        self.destination = None;
        self.pass = None;
        self.next_position = 0;
        self.next_bite = now + SURFACE_BITE_INTERVAL;
    }

    fn begin(&mut self, now: u64, pass: SurfacePass) {
        self.phase = SurfacePhase::Approach;
        self.phase_since = now;
        self.next_validation = now + 10;
        self.destination = Some(pass.entry);
        self.pass = Some(pass);
        self.bitten = false;
    }

    fn expired(&self, now: u64, focus: air::Point) -> bool {
        self.pass.is_some_and(|p| {
            let moved = offset(focus, p.strike);
            now.saturating_sub(self.phase_since) >= 120 || moved[0].hypot(moved[2]) > 8.0
        })
    }

    fn advance(&mut self, now: u64, at: air::Point, mut bite: impl FnMut() -> bool) {
        let Some(p) = self.pass else { return };
        if self.phase == SurfacePhase::Approach && air::length(offset(at, p.entry)) < 3.0 {
            self.phase = SurfacePhase::Strike;
            self.phase_since = now;
            self.destination = Some(p.strike);
        }
        if self.phase == SurfacePhase::Strike {
            if !self.bitten {
                self.bitten = bite();
            }
            if air::length(offset(at, p.strike)) < 2.0
                || air::dot(offset(at, p.strike), p.heading) >= 0.0
            {
                self.phase = SurfacePhase::Egress;
                self.phase_since = now;
                self.destination = Some(p.exit);
            }
        }
        if self.phase == SurfacePhase::Egress && air::length(offset(at, p.exit)) < 3.0 {
            self.finish(now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        id: i32,
        anchor: air::Point,
        target: air::Point,
        center: air::Point,
        prey: bool,
        now: u64,
        next_bomb: &mut u64,
        abilities: &mut Abilities,
    ) {
        let Some(body) = mob.body() else {
            air::hold(mob);
            return;
        };
        let Some((eye_y, target_width)) = ENTITIES.get().and_then(|entities| {
            entities
                .with_entity(world, id, |e| {
                    let b = e.body()?;
                    Some((
                        target[1] + e.eye_height().unwrap_or(center[1] - target[1]),
                        b.max[0] - b.min[0],
                    ))
                })
                .flatten()
        }) else {
            air::hold(mob);
            return;
        };
        let radii = (body.max[0] - body.min[0] + target_width) * 0.5;
        let gap = (air::length(offset(target, view.position)) - radii).max(0.0);
        let surface = air::surface_height(world, anchor);
        let focus = [
            anchor[0],
            surface.unwrap_or(view.position[1] - 6.0),
            anchor[2],
        ];
        let near_surface = surface.is_some_and(|y| eye_y >= y - 1.0);
        let corridor = |from, to| {
            let shift = offset(from, view.position);
            let shifted = moddedmc_api::entities::EntityBody {
                min: add(body.min, shift),
                max: add(body.max, shift),
                ..body
            };
            crate::flight_route::motion_clear(world, mob, shifted, from, offset(to, from))
        };
        if self.pass.is_some() {
            let blocked = if now >= self.next_validation {
                self.next_validation = now + 10;
                self.destination
                    .is_none_or(|dest| !corridor(view.position, dest))
            } else {
                false
            };
            if self.expired(now, focus)
                || !near_surface
                || blocked
                || self
                    .destination
                    .is_some_and(|d| crate::flight_route::exhausted(mob.id(), d))
            {
                self.finish(now);
            }
        }
        let origin = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
        let facing = aim_dot(view.head_yaw, view.pitch, offset(center, origin));
        if self.phase == SurfacePhase::Reposition {
            abilities.update_ai_fire(now, gap, true, false, true);
            let delta = offset(target, view.position);
            let mut ranged = abilities.active() == Some(crate::abilities::Attack::MagmaVolley);
            if !ranged && now >= *next_bomb {
                *next_bomb = now + 100;
                ranged = !prey
                    && (-18.0..=-4.0).contains(&delta[1])
                    && delta[0].hypot(delta[2]) <= 12.0
                    && facing >= 0.35
                    && abilities.air_attack(now, id, gap, true, false, true);
                if ranged {
                    crate::audio::attack(world, mob, crate::abilities::Attack::MagmaVolley);
                }
            }
            if !ranged && !abilities.busy() && now >= self.next_bite {
                self.next_bite = now + SURFACE_BITE_INTERVAL;
                let pass = SurfacePass::plan(view.position, focus, air::forward(view.yaw));
                let reach = 3.0 + radii;
                if near_surface
                    && air::length(offset(pass.strike, target)) <= reach
                    && [pass.entry, pass.strike, pass.exit].into_iter().all(|p| {
                        crate::flight_route::box_clear(
                            world,
                            mob,
                            body,
                            view.position,
                            offset(p, view.position),
                        )
                    })
                    && corridor(view.position, pass.entry)
                    && corridor(pass.entry, pass.strike)
                    && corridor(pass.strike, pass.exit)
                {
                    self.begin(now, pass);
                }
            }
            if self.phase == SurfacePhase::Reposition
                && (now >= self.next_position
                    || self
                        .destination
                        .is_some_and(|p| air::length(offset(p, view.position)) < 4.0))
            {
                self.next_position = now + 20;
                self.destination = None;
                for side in [self.side, -self.side] {
                    let radial =
                        air::horizontal(offset(view.position, focus), air::forward(view.yaw));
                    let preferred = add(
                        add(
                            add(focus, air::scale(radial, 8.4)),
                            air::scale(air::side(radial), side * 8.4),
                        ),
                        [0.0, 6.0, 0.0],
                    );
                    if let Some(p) = air::fit(world, mob, view, preferred)
                        .filter(|p| p[1] >= focus[1] + 0.75 && corridor(view.position, *p))
                    {
                        self.destination = Some(p);
                        self.side = side;
                        break;
                    }
                }
            }
        }
        self.advance(now, view.position, || {
            let started =
                gap <= 3.0 && facing > 0.1 && abilities.air_attack(now, id, gap, true, true, false);
            if started {
                crate::audio::attack(world, mob, crate::abilities::Attack::Bite);
            }
            started
        });
        if let Some(dest) = self.destination {
            let speed = if self.phase == SurfacePhase::Strike {
                0.45
            } else {
                0.7
            };
            air::steer_flight_with_arrival(
                world,
                mob,
                view,
                dest,
                Some(center),
                speed,
                30.0,
                false,
                false,
                Some(1.5),
            );
        } else {
            air::hold(mob);
        }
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
    surface: bool,
) -> bool {
    target_air && !surface && air::dive(view, [feet[0], center_y, feet[2]])
}

/// Released melee positioning uses the movement anchor's center and a 3D
/// stand-off measured from the dragon's feet.
fn melee_intent(at: air::Point, center: air::Point) -> Option<(air::Point, f64)> {
    let delta = offset(center, at);
    let distance = air::length(delta);
    if distance < 1e-4 {
        return None;
    }
    let dest = add(center, air::scale(delta, -3.5 / distance));
    Some((dest, if distance > 3.5 { 1.2 } else { 0.7 }))
}

fn chase_destination(
    feet: air::Point,
    height: f64,
    velocity: air::Point,
    age: f64,
    diving: bool,
) -> air::Point {
    let (ticks, lift, frequency, amplitude) = if diving {
        (3.0, -0.25, 0.08, 0.12)
    } else {
        (4.0, 0.5, 0.15, 0.35)
    };
    [
        feet[0] + velocity[0] * ticks,
        feet[1]
            + height
            + lift
            + (age * frequency).sin() * amplitude
            + if diving { velocity[1] * ticks } else { 0.0 },
        feet[2] + velocity[2] * ticks,
    ]
}

/// Find the highest collision surface below the predicted body footprint.
/// Unknown cells cannot establish a floor; normal route steering still checks
/// the destination and swept body for obstacles.
fn dive_floor(
    world: World<'_>,
    body: moddedmc_api::entities::EntityBody,
    at: air::Point,
    dest: air::Point,
) -> Option<f64> {
    let shift = offset(dest, at);
    let min = add(body.min, shift);
    let max = add(body.max, shift);
    let lo = crate::flight::cell(min);
    let hi = crate::flight::cell(max.map(|v| v - 1e-5));
    let lower = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?
        .0;
    for y in ((lo.y - 32).max(lower)..=lo.y).rev() {
        let mut floor: Option<f64> = None;
        for x in lo.x..=hi.x {
            for z in lo.z..=hi.z {
                for shape in world.collision_shape(moddedmc_api::Pos { x, y, z })? {
                    let top = f64::from(y) + shape.max[1];
                    if top <= min[1] + 1e-4
                        && f64::from(x) + shape.max[0] > min[0]
                        && f64::from(x) + shape.min[0] < max[0]
                        && f64::from(z) + shape.max[2] > min[2]
                        && f64::from(z) + shape.min[2] < max[2]
                    {
                        floor = Some(floor.map_or(top, |old| old.max(top)));
                    }
                }
            }
        }
        if floor.is_some() {
            return floor;
        }
    }
    None
}

fn clamp_dive(mut dest: air::Point, current_y: f64, floor: Option<f64>) -> (air::Point, bool) {
    if let Some(floor) = floor {
        dest[1] = dest[1].max(floor + 6.0);
    }
    (dest, dest[1] < current_y - 2.0)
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
    fn surface_pass_keeps_entry_strike_and_exit_with_one_bite() {
        let mut course = SurfaceCourse::new(100, SurfaceTarget::Entity(1), 1.0);
        assert_eq!(course.next_bite, 120);
        let pass = SurfacePass::plan([-20.0, 8.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(pass.entry, [-12.0, 6.75, 0.0]);
        assert_eq!(pass.strike, [0.0, 0.75, 0.0]);
        assert_eq!(pass.exit, [12.0, 6.75, 0.0]);
        course.begin(120, pass);
        assert_eq!(course.next_validation, 130);
        let mut attempts = 0;
        course.advance(121, pass.entry, || {
            attempts += 1;
            false
        });
        assert_eq!(course.phase, SurfacePhase::Strike);
        course.advance(122, [-3.0, 1.0, 0.0], || {
            attempts += 1;
            true
        });
        course.advance(123, [-2.5, 1.0, 0.0], || panic!("second bite in one pass"));
        assert_eq!(attempts, 2);
        course.advance(124, pass.strike, || panic!("second bite in one pass"));
        assert_eq!(course.phase, SurfacePhase::Egress);
        assert_eq!(course.destination, Some(pass.exit));
        course.advance(130, pass.exit, || panic!("bite during egress"));
        assert_eq!(course.phase, SurfacePhase::Reposition);
        assert_eq!(course.next_bite, 210);
        assert_eq!(course.destination, None);
    }

    #[test]
    fn surface_pass_expires_on_phase_timeout_or_target_movement() {
        let mut course = SurfaceCourse::new(0, SurfaceTarget::Entity(1), 1.0);
        let focus = [0.0; 3];
        course.begin(
            20,
            SurfacePass::plan([-20.0, 8.0, 0.0], focus, [0.0, 0.0, 1.0]),
        );
        assert!(!course.expired(139, [8.0, 0.0, 0.0]));
        assert!(course.expired(140, focus));
        assert!(course.expired(21, [8.01, 0.0, 0.0]));
        course.finish(21);
        assert_eq!(course.next_bite, 101);
        assert!(!course.expired(200, focus));
    }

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
        assert!(can_dive(view, feet, 13.0, true, false));
        assert!(!can_dive(view, feet, 13.1, true, false));
        assert!(!can_dive(view, feet, 13.0, false, false));
        assert!(!can_dive(view, feet, 13.0, true, true));
        assert!(!can_dive(view, [42.1, 12.0, 0.0], 13.0, true, false));
    }

    #[test]
    fn melee_approach_is_three_dimensional_and_slows_inside_standoff() {
        assert_eq!(
            melee_intent([0.0; 3], [0.0, 7.0, 0.0]),
            Some(([0.0, 3.5, 0.0], 1.2))
        );
        assert_eq!(
            melee_intent([0.0; 3], [0.0, 2.0, 0.0]),
            Some(([0.0, -1.5, 0.0], 0.7))
        );
        assert_eq!(
            melee_intent([0.0; 3], [0.0, 3.5, 0.0]),
            Some(([0.0; 3], 0.7))
        );
        assert_eq!(melee_intent([0.0; 3], [0.0; 3]), None);
    }

    #[test]
    fn chase_predicts_anchor_top_and_dive_clamps_floor_before_selecting_mode() {
        let feet = [1.0, 10.0, 2.0];
        let velocity = [4.0, -2.0, 1.0];
        assert_eq!(
            chase_destination(feet, 3.0, velocity, 0.0, false),
            [17.0, 13.5, 6.0]
        );
        let bobbed = chase_destination(
            feet,
            3.0,
            velocity,
            std::f64::consts::FRAC_PI_2 / 0.15,
            false,
        );
        assert!((bobbed[1] - 13.85).abs() < 1e-9);
        let dive = chase_destination(feet, 3.0, velocity, 0.0, true);
        assert_eq!(dive, [13.0, 6.75, 5.0]);
        assert_eq!(clamp_dive(dive, 16.0, None), (dive, true));
        assert_eq!(clamp_dive(dive, 16.0, Some(7.5)), ([13.0, 13.5, 5.0], true));
        assert_eq!(
            clamp_dive(dive, 16.0, Some(8.0)),
            ([13.0, 14.0, 5.0], false)
        );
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
        course.landing = Some([0.0; 3]);
        assert_eq!(course.phase(125), Some(FlightPhase::Landing));
        course.attack_finished(130);
        assert_eq!(course.next_chase, 138);
        assert!(!course.was_busy);
    }

    #[test]
    fn air_decisions_restart_on_entry_and_surface_exit_but_not_retarget() {
        let mut abilities = Abilities::default();
        assert!(abilities.ground_prey_bite(10, 1, 2.0));
        let mut course = Course::default();
        course.engage(12, 1, &mut abilities);
        assert_eq!(course.next_bomb, 172);
        assert!(abilities.debug_snapshot(12)["decisionLast"].is_null());
        course.decision = 40;
        course.next_chase = 44;
        course.was_busy = true;
        course.engage(20, 2, &mut abilities);
        assert_eq!(course.target, Some(2));
        assert_eq!(course.next_bomb, 172);
        assert_eq!(course.decision, 40);
        assert_eq!(course.next_chase, 44);
        assert!(course.was_busy);
        assert!(abilities.busy());
        course.restart_decisions(50, &mut abilities);
        assert_eq!(course.next_bomb, 210);
        assert_eq!(course.decision, 50);
        assert_eq!(course.next_chase, 0);
        assert!(!course.was_busy);
        assert!(abilities.busy());
    }

    #[test]
    fn surface_retarget_discards_pass_before_visibility_without_resetting_air_pacing() {
        let mut abilities = Abilities::default();
        let mut course = Course::default();
        course.engage(100, 1, &mut abilities);
        let first = SurfaceTarget::Uuid([1; 16]);
        let replacement = SurfaceTarget::Uuid([2; 16]);
        assert!(course.reset_surface_target(100, first, || 1.0));
        let pass = SurfacePass::plan([-20.0, 8.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0]);
        let surface = course.surface.as_mut().unwrap();
        surface.begin(120, pass);
        surface.advance(121, pass.entry, || true);
        assert!(surface.bitten);
        assert!(!course.reset_surface_target(122, first, || panic!("same target")));
        assert_eq!(course.surface.as_ref().unwrap().phase, SurfacePhase::Strike);
        course.decision = 150;
        course.next_chase = 160;
        course.engage(123, 2, &mut abilities);
        assert!(course.reset_surface_target(123, replacement, || -1.0));
        let surface = course.surface.as_ref().unwrap();
        assert_eq!(surface.target, replacement);
        assert_eq!(surface.phase, SurfacePhase::Reposition);
        assert_eq!(surface.phase_since, 123);
        assert_eq!(surface.next_bite, 143);
        assert_eq!(surface.next_position, 0);
        assert_eq!(surface.next_validation, 0);
        assert_eq!(surface.side, -1.0);
        assert!(surface.destination.is_none() && surface.pass.is_none() && !surface.bitten);
        assert_eq!(course.next_bomb, 260);
        assert_eq!(course.decision, 150);
        assert_eq!(course.next_chase, 160);
    }

    #[test]
    fn busy_flight_runs_surface_entry_exit_and_accepted_landing() {
        let mut course = Course::default();
        assert!(!course.busy_uses_course(true));
        course.target = Some(1);
        assert!(!course.busy_uses_course(false));
        assert!(course.busy_uses_course(true));
        course.reset_surface_target(100, SurfaceTarget::Entity(1), || 1.0);
        assert!(course.busy_uses_course(false));
        course.surface = None;
        course.landing = Some([1.0, 2.0, 3.0]);
        assert!(course.busy_uses_course(false));
        course.engage(101, 2, &mut Abilities::default());
        assert_eq!(course.landing, Some([1.0, 2.0, 3.0]));
    }
}
