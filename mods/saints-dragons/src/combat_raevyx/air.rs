//! Raevyx's committed aerial runs, orbit, beam alignment and flyby egress.
use super::{Attack, BeamShot, State, learning};
use crate::{
    ai::random,
    combat::air as f,
    flight::{add, offset},
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityView},
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Chase,
    Orbit,
    BeamSetup,
    MeleeCommit,
    MeleeStrike,
    BeamPass,
    RoarPass,
    Breakaway,
    Evade,
}

struct Course {
    target: i32,
    phase: Phase,
    since: u64,
    side: f64,
    height: f64,
    pass_height: f64,
    route: Option<f::Point>,
    anchor: f::Point,
    intercept: f::Point,
    run: f::Point,
    last: f::Point,
    last_anchor: f::Point,
    surface_height: Option<f64>,
    last_velocity: f::Point,
    blocked: u8,
    contained: u8,
    aligned: u8,
    next_beam: u64,
    next_roar: u64,
    next_roar_roll: u64,
    next_water_bite: u64,
    water_until: u64,
    make_space: bool,
    tactic: f::TacticalFlight,
}

impl Course {
    fn new(
        target: i32,
        view: EntityView,
        tv: EntityView,
        center: f::Point,
        now: u64,
        wet: bool,
    ) -> Self {
        let phase = if !view.on_ground && tv.on_ground && !wet {
            Phase::Orbit
        } else {
            Phase::Chase
        };
        Self {
            target,
            phase,
            since: now,
            side: if random(2) == 0 { -1.0 } else { 1.0 },
            height: 22.0 + random(12001) as f64 / 1000.0,
            pass_height: random(6001) as f64 / 1000.0 - 3.0,
            route: None,
            anchor: center,
            intercept: center,
            run: f::forward(view.yaw),
            last: center,
            last_anchor: center,
            surface_height: None,
            last_velocity: [0.0; 3],
            blocked: 0,
            contained: 0,
            aligned: 0,
            next_beam: 0,
            next_roar: 0,
            next_roar_roll: 0,
            next_water_bite: now + 200,
            water_until: if wet { now + 10 } else { 0 },
            make_space: false,
            tactic: f::TacticalFlight::default(),
        }
    }
    fn enter(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
        self.route = None;
        self.blocked = 0;
        self.contained = 0;
        self.aligned = 0;
    }
    fn ground_height(
        &self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        p: f::Point,
        y: f64,
    ) -> f::Point {
        let Some(body) = mob.body() else {
            return p;
        };
        // Do not place a ground attack lane over a ceiling in the current column.
        let ceiling = (1..=36)
            .find(|&dy| !crate::flight::clear_body(world, body, [0.0, f64::from(dy), 0.0]))
            .map_or(y, |dy| y.min(view.position[1] + f64::from(dy) - 2.0));
        [p[0], ceiling, p[2]]
    }
    #[allow(clippy::too_many_arguments)]
    fn escape(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        feet: f::Point,
        target_air: bool,
        surface: bool,
        from: f::Point,
        now: u64,
    ) {
        let run = f::horizontal(self.run, f::forward(view.yaw));
        let mut dest = add(
            add(from, f::scale(run, 30.0)),
            f::scale(f::side(run), self.side * 6.0),
        );
        if target_air {
            dest[1] = feet[1] + (view.position[1] - feet[1]).clamp(-4.0, 4.0);
        } else {
            dest = self.ground_height(
                world,
                mob,
                view,
                dest,
                feet[1] + if surface { 10.0 } else { self.height },
            );
        }
        self.enter(Phase::Breakaway, now);
        self.route = f::fit(world, mob, view, dest).or(Some(dest));
    }
}

static COURSES: Mutex<Option<HashMap<i32, Course>>> = Mutex::new(None);
struct Dodge {
    uuid: Option<[u8; 16]>,
    start: u64,
    velocity: f::Point,
    clip: &'static str,
    rider_direction: Option<&'static str>,
}
static DODGES: Mutex<Option<HashMap<i32, Dodge>>> = Mutex::new(None);

fn dodge_active(mob: Entity<'_>, age: u64) -> bool {
    let uuid = crate::MOBS.get().and_then(|m| m.uuid(mob));
    DODGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|d| d.get(&mob.id()))
        .is_some_and(|d| d.uuid == uuid && tick_count().saturating_sub(d.start) < age)
}

pub(super) fn dodge_immune(mob: Entity<'_>) -> bool {
    dodge_active(mob, 8)
}

pub(super) fn course_landing(mob: Entity<'_>) -> Option<bool> {
    COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|c| c.get(&mob.id()))
        .map(|c| c.tactic.is_landing())
}

pub(super) fn start_dodge(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    let course_landing = course_landing(mob);
    if view.on_ground
        || mob
            .water_contact()
            .is_some_and(|(water, _, lava)| water || lava)
        || f::water(world, view.position)
        || world
            .fluid_id(crate::flight::cell(view.position))
            .is_some_and(|s| s.ends_with("lava"))
        || dodge_active(mob, 12)
        || crate::flight::autonomous_takeoff(mob.id())
        || course_landing.or_else(|| crate::flight::landing(mob.id())) != Some(false)
    {
        return false;
    }
    let Some(body) = mob.body() else { return false };
    let Some((left, velocity)) = air_dodge_motion(view.yaw, random(2) == 0, |motion| {
        crate::flight_route::motion_clear(world, mob, body, view.position, motion)
    }) else {
        return false;
    };
    let now = tick_count();
    let mut all = DODGES.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.get_or_insert_default();
    all.retain(|_, d| now.saturating_sub(d.start) < 60);
    all.insert(
        mob.id(),
        Dodge {
            uuid: crate::MOBS.get().and_then(|m| m.uuid(mob)),
            start: now,
            velocity,
            clip: if left {
                "dodge_air_left"
            } else {
                "dodge_air_right"
            },
            rider_direction: None,
        },
    );
    crate::flight_route::forget(mob.id());
    if cfg!(feature = "original-assets") {
        crate::audio::moving(world, mob, "saintsdragons:raevyx_dodge", 1.6, 1.0);
    }
    true
}

fn air_dodge_motion(
    yaw: f32,
    first_left: bool,
    mut clear: impl FnMut(f::Point) -> bool,
) -> Option<(bool, f::Point)> {
    [first_left, !first_left].into_iter().find_map(|left| {
        let (velocity, _) = rider_dodge_motion(yaw, true, if left { "left" } else { "right" })?;
        clear(f::scale(velocity, 12.0)).then_some((left, velocity))
    })
}

#[test]
fn ai_air_dodge_checks_requested_direction_then_opposite() {
    let mut checked = Vec::new();
    let (left, velocity) = air_dodge_motion(0.0, true, |motion| {
        checked.push(motion[0]);
        motion[0] < 0.0
    })
    .unwrap();
    assert!(!left);
    assert!((checked[0] - 30.0).abs() < 1e-9);
    assert!((checked[1] + 30.0).abs() < 1e-9);
    assert!((velocity[0] + 2.5).abs() < 1e-9);
    assert!(air_dodge_motion(0.0, true, |_| false).is_none());
}

fn ground_dodge_direction(distance_squared: Option<f64>, roll: u64, left: bool) -> &'static str {
    if distance_squared.is_some_and(|d| d < 36.0) && roll < 35 {
        "back"
    } else if left {
        "left"
    } else {
        "right"
    }
}

pub(super) fn start_ground_dodge(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    distance_squared: Option<f64>,
) -> bool {
    if !view.on_ground
        || mob.water_contact().is_some_and(|(water, _, _)| water)
        || f::water(world, view.position)
        || dodge_active(mob, 12)
    {
        return false;
    }
    let direction = ground_dodge_direction(distance_squared, random(100), random(2) == 0);
    let Some((velocity, clip)) = rider_dodge_motion(view.yaw, false, direction) else {
        return false;
    };
    let now = tick_count();
    let mut all = DODGES.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.get_or_insert_default();
    all.retain(|_, d| now.saturating_sub(d.start) < 60);
    all.insert(
        mob.id(),
        Dodge {
            uuid: crate::MOBS.get().and_then(|m| m.uuid(mob)),
            start: now,
            velocity,
            clip,
            rider_direction: None,
        },
    );
    true
}

#[test]
fn ground_dodge_uses_backward_only_for_close_threats_and_low_rolls() {
    assert_eq!(ground_dodge_direction(Some(35.9), 34, true), "back");
    assert_eq!(ground_dodge_direction(Some(36.0), 34, true), "left");
    assert_eq!(ground_dodge_direction(Some(1.0), 35, false), "right");
    assert_eq!(ground_dodge_direction(None, 0, false), "right");
}

fn rider_dodge_motion(yaw: f32, aerial: bool, direction: &str) -> Option<(f::Point, &'static str)> {
    let forward = f::forward(yaw);
    // DragonMotionMath.horizontalRight points towards positive X at yaw zero.
    let side = f::scale(f::side(forward), -1.0);
    let speed = if aerial { 30.0 } else { 10.0 } / 12.0;
    let (velocity, clip) = match direction {
        "left" => (
            f::scale(side, speed),
            if aerial {
                "dodge_air_left"
            } else {
                "dodge_left"
            },
        ),
        "right" => (
            f::scale(side, -speed),
            if aerial {
                "dodge_air_right"
            } else {
                "dodge_right"
            },
        ),
        "back" => (
            f::scale(forward, -speed),
            if aerial {
                "dodge_air_right"
            } else {
                "dash_backward"
            },
        ),
        _ => return None,
    };
    Some((velocity, clip))
}

pub(super) fn start_rider_dodge(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    direction: &'static str,
) -> bool {
    if dodge_active(mob, 30) {
        return false;
    }
    let Some((velocity, clip)) = rider_dodge_motion(view.yaw, !view.on_ground, direction) else {
        return false;
    };
    let now = tick_count();
    let mut all = DODGES.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.get_or_insert_default();
    all.retain(|_, d| now.saturating_sub(d.start) < 60);
    all.insert(
        mob.id(),
        Dodge {
            uuid: crate::MOBS.get().and_then(|m| m.uuid(mob)),
            start: now,
            velocity,
            clip,
            rider_direction: Some(direction),
        },
    );
    if cfg!(feature = "original-assets") {
        crate::audio::moving(world, mob, "saintsdragons:raevyx_dodge", 1.6, 1.0);
    }
    true
}

pub(super) fn rider_dodging(mob: Entity<'_>) -> bool {
    dodge_active(mob, 12)
}

fn steer_rider_dodge(velocity: f::Point, yaw: f32, direction: &str) -> f::Point {
    let Some((steered, _)) = rider_dodge_motion(yaw, false, direction) else {
        return velocity;
    };
    let [x, y, z] = velocity;
    let speed = x.hypot(z) / steered[0].hypot(steered[2]);
    [steered[0] * speed, y, steered[2] * speed]
}

#[test]
fn rider_dodge_steers_sideways_at_its_original_speed() {
    let steered = steer_rider_dodge([2.5, 0.125, 0.0], 90.0, "left");
    assert!(steered[0].abs() < 1e-6);
    assert!((steered[1] - 0.125).abs() < 1e-6);
    assert!((steered[2] - 2.5).abs() < 1e-6);
    let back = steer_rider_dodge([0.0, 0.0, -2.5], 90.0, "back");
    assert!((back[0] - 2.5).abs() < 1e-6);
    assert!(back[2].abs() < 1e-6);
}

pub(super) fn tick_dodge(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> Option<&'static str> {
    let all = DODGES.lock().unwrap_or_else(PoisonError::into_inner);
    let d = all.as_ref()?.get(&mob.id())?;
    if tick_count().saturating_sub(d.start) >= 12
        || d.uuid != crate::MOBS.get().and_then(|m| m.uuid(mob))
        || (d.rider_direction.is_none() && view.on_ground && d.clip.starts_with("dodge_air_"))
        || (d.rider_direction.is_some()
            && !crate::MOBS
                .get()
                .is_some_and(|m| !m.passengers(mob).is_empty()))
    {
        return None;
    }
    let body = mob.body()?;
    let steered = d.rider_direction.map_or(d.velocity, |direction| {
        steer_rider_dodge(d.velocity, view.yaw, direction)
    });
    let mut velocity =
        if crate::flight_route::motion_clear(world, mob, body, view.position, steered) {
            steered
        } else {
            [0.0; 3]
        };
    if view.on_ground {
        velocity[1] = view.motion[1].min(0.0);
    }
    if let Some(ai) = crate::MOB_AI.get() {
        ai.stop(mob);
    }
    mob.reset_fall_distance();
    mob.change(&moddedmc_api::entities::EntityChange {
        mask: moddedmc_api::entities::SET_MOTION,
        motion: velocity,
        ..Default::default()
    });
    Some(d.clip)
}

#[cfg(test)]
#[test]
fn rider_dodge_distance_and_clips_match_release() {
    let (ground, clip) = rider_dodge_motion(0.0, false, "back").unwrap();
    assert_eq!(clip, "dash_backward");
    assert!((ground[2] * 12.0 + 10.0).abs() < 1e-9);
    let (air, clip) = rider_dodge_motion(0.0, true, "left").unwrap();
    assert_eq!(clip, "dodge_air_left");
    assert!((air[0] * 12.0 - 30.0).abs() < 1e-9);
    let (right, clip) = rider_dodge_motion(0.0, true, "right").unwrap();
    assert_eq!(clip, "dodge_air_right");
    assert!((right[0] * 12.0 + 30.0).abs() < 1e-9);
    let (left, _) = rider_dodge_motion(90.0, false, "left").unwrap();
    assert!((left[2] * 12.0 - 10.0).abs() < 1e-9);
    assert!(rider_dodge_motion(0.0, false, "forward").is_none());
}
#[derive(Clone, Copy)]
pub(super) enum Control {
    Ground,
    Flying(Option<Attack>),
}
/// Raevyx.usesAiAirBeamPacing: airborne targets and surface passes use
/// the shorter cooldown; merely flying above a ground target does not.
pub(super) fn uses_air_target_pacing(
    world: World<'_>,
    mob: Entity<'_>,
    target: i32,
    aerial: bool,
) -> bool {
    if !aerial {
        return false;
    }
    let confirmed_air_target = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|courses| courses.get(&mob.id()))
        .filter(|c| c.tactic.target_air())
        .map(|c| c.target);
    // The route's ten-tick surface grace is for navigation, not ability pacing.
    let target_wet = crate::combat_volitans::water::anchor(world, target).is_some_and(|a| a.wet);
    air_target_pacing(aerial, target, confirmed_air_target, target_wet)
}

pub(super) fn air_target_pacing(
    aerial: bool,
    target: i32,
    confirmed_air_target: Option<i32>,
    target_wet: bool,
) -> bool {
    aerial && (confirmed_air_target == Some(target) || target_wet)
}

pub(super) fn reset(mob: Entity<'_>) {
    let old = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .remove(&mob.id());
    if old.is_some() {
        f::stop(mob);
    }
}

pub(super) fn cancel_for_stun(mob: Entity<'_>) {
    reset(mob);
    if let Some(dodges) = DODGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        dodges.remove(&mob.id());
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tick(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    id: i32,
    target: EntityView,
    center: f::Point,
    visible: bool,
    beam_ok: bool,
    expected: learning::Expectation,
    state: &State,
) -> Control {
    let wet = f::water(world, view.position);
    let anchor = f::movement_view(world, id, target);
    let target_wet =
        visible && crate::combat_volitans::water::anchor(world, id).is_some_and(|a| a.wet);
    let now = tick_count();
    let mut course = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .remove(&mob.id())
        .filter(|c| c.target == id)
        .unwrap_or_else(|| {
            Course::new(
                id,
                view,
                target,
                if visible { center } else { view.position },
                now,
                target_wet,
            )
        });
    if visible {
        course.last = center;
        course.last_anchor = anchor.position;
        course.last_velocity = anchor.motion;
        if target_wet {
            course.water_until = now + 10;
            course.surface_height = f::surface_height(world, anchor.position);
        }
    }
    if dodge_active(mob, 12) && !view.on_ground {
        if course.phase != Phase::Evade {
            course.enter(Phase::Evade, now);
        }
        COURSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(mob.id(), course);
        return Control::Flying(None);
    }
    let prey = super::bite_only_prey(world, mob, id);
    let ranged = state.ai_beam_ready() && beam_ok;
    let was_landing = course.tactic.is_landing();
    let tactic = course.tactic.plan(
        world,
        mob,
        view,
        id,
        target,
        visible,
        state.active.is_some(),
        ranged,
        prey,
        now < course.water_until,
        f::FlightProfile::RAEVYX,
    );
    let takeoff = view.on_ground && tactic == f::Tactic::Air;
    if wet || view.on_ground && !takeoff {
        if was_landing || course.route.is_some() || course.phase != Phase::Chase {
            f::stop(mob);
            course.enter(Phase::Chase, now);
        }
        COURSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(mob.id(), course);
        return Control::Ground;
    }
    if tactic == f::Tactic::Land {
        course.tactic.land(world, mob, view, anchor.position, 0.65);
        course.enter(Phase::Chase, now);
        COURSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(mob.id(), course);
        return Control::Flying(None);
    }
    let chosen = if takeoff {
        let forward = f::horizontal(offset(center, view.position), f::forward(view.yaw));
        let lift = add(view.position, [0.0, 8.0, 0.0]);
        let side = f::scale(f::side(forward), course.side * 6.0);
        let lane = [
            add(add(lift, f::scale(forward, 12.0)), side),
            add(add(lift, f::scale(forward, 12.0)), f::scale(side, -1.0)),
            lift,
        ]
        .into_iter()
        .find_map(|p| f::fit(world, mob, view, p));
        if let Some(lane) = lane {
            // RaevyxAirCombatBehaviour.java:344: takeoff tracks within two blocks.
            f::steer_flight(
                world,
                mob,
                view,
                lane,
                Some(center),
                2.0,
                12.0,
                true,
                false,
                2.0,
                f::AirPurpose::Track,
            );
        }
        None
    } else {
        tick_course(
            world,
            mob,
            view,
            id,
            visible,
            beam_ok,
            expected,
            state,
            &mut course,
            now,
        )
    };
    COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(mob.id(), course);
    Control::Flying(chosen)
}

#[allow(clippy::too_many_arguments)]
fn tick_course(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    id: i32,
    visible: bool,
    beam_ok: bool,
    expected: learning::Expectation,
    state: &State,
    c: &mut Course,
    now: u64,
) -> Option<Attack> {
    let surface = now < c.water_until;
    let target_air = c.tactic.target_air() && !surface;
    let prey = super::bite_only_prey(world, mob, id);
    let mut feet = c.last_anchor;
    if surface {
        feet[1] = c.surface_height.unwrap_or(view.position[1] - 10.0);
    }
    let center = c.last;
    let velocity = c.last_velocity;
    let delta = offset(center, view.position);
    let radial = f::horizontal(f::scale(delta, -1.0), f::forward(view.yaw));
    let tangent = f::scale(f::side(radial), c.side);
    let distance = f::length(offset(feet, view.position));
    let maneuver = if target_air {
        distance
    } else {
        delta[0].hypot(delta[2])
    };
    let flee = f::dot(
        velocity,
        if target_air {
            f::unit(delta)
        } else {
            f::scale(radial, -1.0)
        },
    ) >= 0.10;
    let ready_beam = state.active.is_none() && state.ai_beam_ready() && now >= c.next_beam && !prey;
    let beam_open = ready_beam && beam_ok && visible && (16.0..=54.4).contains(&distance);
    let facing = f::dot(
        f::forward(view.yaw),
        f::horizontal(delta, f::forward(view.yaw)),
    );
    let age = now.saturating_sub(c.since);
    let mut attack = None;
    if c.phase == Phase::Evade {
        if distance > 46.0 || flee {
            c.enter(Phase::Chase, now);
        } else {
            c.escape(
                world,
                mob,
                view,
                feet,
                target_air,
                surface,
                view.position,
                now,
            );
        }
    }

    if !visible && surface {
        f::hold(mob);
        return None;
    }
    // An already active attack owns its pass even if the target moves outside the orbit.
    if state.active == Some(Attack::Beam) && c.phase != Phase::BeamPass {
        c.enter(Phase::BeamPass, now);
    } else if state.active.is_none()
        && maneuver > 46.0
        && !matches!(c.phase, Phase::Chase | Phase::BeamSetup | Phase::BeamPass)
    {
        c.enter(Phase::Chase, now);
    }
    if matches!(c.phase, Phase::Chase | Phase::Orbit) && state.active.is_none() {
        let opening = surface || age >= 10;
        if opening && beam_open && (target_air || surface) {
            c.enter(Phase::BeamSetup, now);
        } else if opening
            && !prey
            && visible
            && (7.0..=40.0).contains(&distance)
            && state.ready(Attack::Roar)
            && now >= c.next_roar
            && now >= c.next_roar_roll
        {
            c.next_roar_roll = now + 40 + random(21);
            if random(100) < if ready_beam { 30 } else { 45 } {
                c.next_roar = now + 160 + random(41);
                c.enter(Phase::RoarPass, now);
                attack = Some(Attack::Roar);
            } else if beam_open {
                c.enter(Phase::BeamSetup, now);
            }
        } else if opening && beam_open {
            c.enter(Phase::BeamSetup, now);
        }
    }
    let age = now.saturating_sub(c.since);
    let reached = c
        .route
        .is_some_and(|r| f::length(offset(r, view.position)) <= 5.0);
    let failed = c.blocked >= 12;
    let mut speed = 0.0;
    // Resolve one immediate phase transition per tick; committed waypoints survive target motion.
    match c.phase {
        Phase::Chase => {
            let dive = !surface && f::dive(view, feet);
            let mut dest = if visible {
                f::predict(feet, velocity, if dive { 3.0 } else { 6.0 }, 12.0)
            } else {
                feet
            };
            if surface {
                dest = if now.is_multiple_of(20) || c.route.is_none() {
                    f::surface_lane(world, mob, view, feet, 24.0, 10.0, c.side)
                        .unwrap_or(view.position)
                } else {
                    c.route.unwrap_or(view.position)
                };
            } else if !target_air && !dive {
                dest = c.ground_height(
                    world,
                    mob,
                    view,
                    dest,
                    feet[1] + if ready_beam { c.height } else { 6.0 },
                );
            }
            c.route = Some(dest);
            speed = if dive { 12.5 } else { 11.0 } * 0.5;
            if state.active.is_none() && visible {
                if !surface && distance <= 7.0 && facing >= 0.10 && state.ready(Attack::Bite) {
                    attack = Some(Attack::Bite);
                } else if ready_beam
                    && distance < 18.0
                    && target_air
                    && f::dot(velocity, radial) > 0.15
                {
                    c.run = f::scale(radial, 1.0);
                    c.escape(
                        world,
                        mob,
                        view,
                        feet,
                        target_air,
                        surface,
                        view.position,
                        now,
                    );
                    c.make_space = true;
                    speed = 6.5 * 0.5;
                } else {
                    c.contained = if !flee && maneuver <= 18.0 {
                        c.contained.saturating_add(1)
                    } else {
                        0
                    };
                    if age >= 12 && c.contained >= 12 {
                        c.enter(Phase::Orbit, now);
                    } else if age >= 12
                        && !beam_open
                        && maneuver <= 32.0
                        && (!flee || maneuver <= 18.0)
                    {
                        c.enter(Phase::MeleeCommit, now);
                    }
                }
            }
        }
        Phase::Orbit => {
            if maneuver > 32.0 || flee || failed {
                c.enter(Phase::Chase, now);
            } else if age >= 20 && (!beam_open || reached || age >= 40) {
                c.enter(Phase::MeleeCommit, now);
            } else {
                if c.route.is_none()
                    || reached
                    || (age.is_multiple_of(10) && f::length(offset(c.anchor, center)) > 10.0)
                {
                    let direction = add(
                        f::scale(radial, 58f64.to_radians().cos()),
                        f::scale(tangent, 58f64.to_radians().sin()),
                    );
                    let mut dest = add(
                        f::predict(feet, velocity, 4.0, 8.0),
                        f::scale(direction, if surface { 24.0 } else { 22.0 }),
                    );
                    dest[1] += c.pass_height;
                    if !target_air {
                        dest = c.ground_height(
                            world,
                            mob,
                            view,
                            dest,
                            feet[1] + if surface { 10.0 } else { c.height },
                        );
                    }
                    c.route = Some(dest);
                    c.anchor = center;
                }
                speed = 4.0 * 0.5;
            }
        }
        Phase::BeamSetup => {
            if !beam_open
                || age >= if surface { 100 } else { 60 }
                || failed
                || (!target_air && c.route.is_some() && f::length(offset(c.anchor, center)) > 12.0)
            {
                c.next_beam = now + if surface { 40 } else { 100 };
                c.enter(
                    if maneuver <= 32.0 {
                        Phase::MeleeCommit
                    } else {
                        Phase::Chase
                    },
                    now,
                );
            } else {
                if c.route.is_none() || target_air {
                    let spacing = if target_air {
                        expected.air_spacing()
                    } else {
                        expected.air_spacing().max(c.height * 1.25)
                    };
                    let mut dest = add(
                        add(
                            f::predict(feet, velocity, 3.0, 6.0),
                            f::scale(radial, spacing),
                        ),
                        f::scale(f::side(radial), c.side * 4.0 - expected.air_side()),
                    );
                    if !target_air {
                        dest = c.ground_height(
                            world,
                            mob,
                            view,
                            dest,
                            feet[1] + if surface { 10.0 } else { c.height * 0.75 },
                        );
                    }
                    if c.route.is_none() {
                        c.anchor = center;
                    }
                    c.route = f::fit(world, mob, view, dest);
                }
                speed = if target_air {
                    (velocity[0].hypot(velocity[2]) + 0.35).clamp(0.5, 5.5)
                } else {
                    0.35
                };
            }
        }
        Phase::MeleeCommit => {
            if surface
                && (now < c.next_water_bite
                    || !visible
                    || c.surface_height.is_none()
                    || center[1] < feet[1] - 1.0)
            {
                c.run = radial;
                c.escape(
                    world,
                    mob,
                    view,
                    feet,
                    target_air,
                    surface,
                    view.position,
                    now,
                );
                speed = 6.5 * 0.5;
            } else {
                if c.route.is_none() {
                    c.intercept = f::predict(feet, velocity, 8.0, 16.0);
                    if surface {
                        c.intercept[1] = feet[1] + 0.75;
                        c.next_water_bite = now + 200;
                    }
                    c.run = f::unit(offset(c.intercept, view.position));
                    c.route = Some(c.intercept);
                }
                speed = if f::dive(view, feet) && !surface {
                    7.5
                } else {
                    6.0
                } * 0.5;
                if failed || age > 8 && f::length(offset(feet, c.intercept)) > 18.0 {
                    c.enter(Phase::Chase, now);
                } else if f::dot(c.run, offset(c.intercept, view.position)) < -2.0 || age >= 50 {
                    c.escape(
                        world,
                        mob,
                        view,
                        feet,
                        target_air,
                        surface,
                        view.position,
                        now,
                    );
                    speed = 6.5 * 0.5;
                } else if state.active.is_none()
                    && visible
                    && distance <= 7.0
                    && facing >= 0.15
                    && state.ready(Attack::Bite)
                {
                    attack = Some(Attack::Bite);
                    c.escape(
                        world,
                        mob,
                        view,
                        feet,
                        target_air,
                        surface,
                        c.intercept,
                        now,
                    );
                    c.phase = Phase::MeleeStrike;
                    speed = 6.5 * 0.5;
                }
            }
        }
        Phase::MeleeStrike => {
            speed = 6.5 * 0.5;
            if age >= 10 || (age >= 5 && state.active != Some(Attack::Bite)) {
                c.phase = Phase::Breakaway;
                c.since = now;
            }
        }
        Phase::BeamPass => {
            if (state.active != Some(Attack::Beam) && age >= 8)
                || age >= 110
                || (surface && age >= 60)
            {
                c.run = f::horizontal(view.motion, radial);
                c.escape(
                    world,
                    mob,
                    view,
                    feet,
                    target_air,
                    surface,
                    view.position,
                    now,
                );
                speed = 6.5 * 0.5;
            } else if failed {
                c.enter(Phase::Chase, now);
            } else {
                if visible && (c.route.is_none() || age.is_multiple_of(6) || reached) {
                    let course = f::horizontal(velocity, f::scale(radial, -1.0));
                    let mut dest = add(
                        add(f::predict(feet, velocity, 3.0, 6.0), f::scale(radial, 26.0)),
                        f::scale(f::side(course), c.side * 4.0),
                    );
                    if !target_air {
                        dest = c.ground_height(
                            world,
                            mob,
                            view,
                            dest,
                            feet[1] + if surface { 10.0 } else { c.height * 0.75 },
                        );
                    }
                    c.route = Some(dest);
                }
                speed = (velocity[0].hypot(velocity[2]) + 0.35).clamp(0.35, 5.5);
            }
        }
        Phase::RoarPass => {
            if c.route.is_none() {
                let mut dest = add(
                    add(
                        f::predict(feet, velocity, 4.0, 10.0),
                        f::scale(radial, -22.0),
                    ),
                    f::scale(tangent, 12.0),
                );
                if !target_air {
                    dest = c.ground_height(
                        world,
                        mob,
                        view,
                        dest,
                        feet[1] + if surface { 10.0 } else { 6.0 },
                    );
                }
                c.run = f::unit(offset(dest, view.position));
                c.route = Some(dest);
            }
            speed = 4.75 * 0.5;
            if reached || failed || age >= 40 || (age >= 5 && state.active != Some(Attack::Roar)) {
                c.escape(
                    world,
                    mob,
                    view,
                    feet,
                    target_air,
                    surface,
                    view.position,
                    now,
                );
                speed = 6.5 * 0.5;
            }
        }
        Phase::Evade => return None,
        Phase::Breakaway => {
            if c.route.is_none() {
                c.escape(
                    world,
                    mob,
                    view,
                    feet,
                    target_air,
                    surface,
                    view.position,
                    now,
                );
            }
            speed = 6.5 * 0.5;
            if failed
                || age >= 14
                    && (distance >= if c.make_space { 22.0 } else { 34.0 } || reached || age >= 60)
            {
                c.side = -c.side;
                c.make_space = false;
                c.enter(Phase::Chase, now);
            }
        }
    }
    if let Some(dest) = c.route {
        let aim = if matches!(c.phase, Phase::MeleeStrike | Phase::Breakaway) {
            dest
        } else {
            center
        };
        let speed = speed * f::flight_speed(mob, "raevyx", 0.5) / 0.5;
        let diving = c.phase == Phase::Chase && !surface && f::dive(view, feet);
        let (brake, tolerance) = combat_arrival(c.phase, surface);
        if f::steer_flight(
            world,
            mob,
            view,
            dest,
            Some(aim),
            speed,
            12.0,
            brake,
            diving,
            tolerance,
            if diving {
                f::AirPurpose::Dive
            } else if c.phase == Phase::Chase || (c.phase == Phase::BeamSetup && !surface) {
                f::AirPurpose::Track
            } else {
                f::AirPurpose::Maneuver
            },
        ) {
            c.blocked = 0;
        } else {
            c.blocked = c.blocked.saturating_add(1);
        }
    } else {
        f::hold(mob);
    }
    // Steering changes the body heading. Restore the independently tracked beam
    // head and check the actual mouth ray after that update.
    if c.phase == Phase::BeamSetup && beam_open {
        let origin = super::beam_fallback(view);
        let wanted = super::unit(offset(
            learning::predict(mob, 0.0, 2.0).unwrap_or(center),
            origin,
        ));
        let direction = super::ai_beam_aim(
            super::aim_angles(f64::from(view.head_yaw), f64::from(view.pitch)),
            wanted,
            f64::from(view.body_yaw),
            true,
        );
        let steered = mob.view().unwrap_or(view);
        super::apply_ai_beam_facing(mob, steered, wanted, direction, true);
        let origin = super::beam_fallback(mob.view().unwrap_or(steered));
        let shot = crate::ENTITIES
            .get()
            .and_then(|entities| entities.with_entity(world, id, |t| t.body()))
            .flatten()
            .map_or(BeamShot::Blocked, |body| {
                super::assess_beam_shot(origin, direction, body, super::RANGE * 0.85, |point| {
                    super::clear_line(world, mob, origin, point)
                })
            });
        c.aligned = beam_alignment(c.aligned, shot);
        let in_position = !surface
            || reached
            || c.route
                .is_some_and(|r| f::length(offset(r, view.position)) <= 8.0);
        if shot.obstructed() && in_position {
            c.next_beam = now + if surface { 40 } else { 100 };
            c.enter(
                if maneuver <= 32.0 {
                    Phase::MeleeCommit
                } else {
                    Phase::Chase
                },
                now,
            );
        } else if c.aligned >= 3 && in_position {
            c.enter(Phase::BeamPass, now);
            attack = Some(Attack::Beam);
        }
    }
    attack
}

fn beam_alignment(previous: u8, shot: BeamShot) -> u8 {
    if shot == BeamShot::Aligned {
        previous.saturating_add(1)
    } else {
        0
    }
}

#[test]
fn beam_setup_requires_three_consecutive_contact_shots() {
    let mut aligned = beam_alignment(0, BeamShot::Aligned);
    aligned = beam_alignment(aligned, BeamShot::Aligned);
    assert_eq!(aligned, 2);
    for lost in [BeamShot::Aligning, BeamShot::Blocked, BeamShot::OutOfRange] {
        assert_eq!(beam_alignment(aligned, lost), 0);
    }
    assert_eq!(beam_alignment(aligned, BeamShot::Aligned), 3);
}

// RaevyxAirCombatBehaviour.java:369-391,769-826,854,973-998:
// pursuit uses the default, beam tracking uses two blocks, and committed
// maneuvers use sqrt(ROUTE_ARRIVAL_DISTANCE_SQR) = five blocks (line 52).
fn combat_arrival(phase: Phase, surface: bool) -> (bool, f64) {
    match phase {
        Phase::Chase => (false, 0.0),
        Phase::BeamSetup if !surface => (true, 2.0),
        Phase::BeamPass if !surface => (false, 2.0),
        _ => (false, 5.0),
    }
}

#[cfg(test)]
mod arrival_tests {
    use super::*;

    #[test]
    fn request_purpose_selects_arrival_mode_and_tolerance() {
        assert_eq!(combat_arrival(Phase::Chase, false), (false, 0.0));
        assert_eq!(combat_arrival(Phase::BeamSetup, false), (true, 2.0));
        assert_eq!(combat_arrival(Phase::BeamPass, false), (false, 2.0));
        assert_eq!(combat_arrival(Phase::BeamPass, true), (false, 5.0));
        assert_eq!(combat_arrival(Phase::Orbit, false), (false, 5.0));
        assert_eq!(combat_arrival(Phase::Breakaway, false), (false, 5.0));
    }
}
