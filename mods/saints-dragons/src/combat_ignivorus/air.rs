//! Ignivorus aerial combat phases from the 0.9.88 brain.
use super::{Attack, State, add, forward, learning, length, now, scale, sub, unit, wet};
use crate::{
    ENTITIES, MOB_AI, MOBS,
    ai::random,
    combat::air as shared,
    flight::{FlightSpace, cell, clear_body},
    flight_route,
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

type Point = [f64; 3];
const SPEED: f64 = 0.35;
const FIRING_RANGE: f64 = 96.0 * 0.65;
const TAKEOFF_TICKS: i64 = 27;

fn ranged_opening(
    breath: bool,
    fireball: bool,
    airborne: bool,
    favor: bool,
    weights: [f64; 2],
    roll: f64,
) -> Option<Attack> {
    let base = if favor { 0.50 } else { 0.35 };
    let [breath_weight, fireball_weight] = weights;
    let chance = base * fireball_weight / (base * fireball_weight + (1.0 - base) * breath_weight);
    if fireball && (!breath || !airborne && roll < chance) {
        Some(Attack::Fireball)
    } else if breath {
        Some(Attack::Breath)
    } else {
        None
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Chase,
    Approach,
    BreathPass,
    FireballPass,
    BitePass,
    Egress,
}

#[derive(Clone, Copy, Default)]
enum RouteLeg {
    #[default]
    Tactical,
    Chase,
    Dive,
    Surface,
}

impl RouteLeg {
    // IgnivorusAirCombatBehaviour.java:133,197-199,266,380,509;
    // DragonSurfaceAttackFlight.java:137-142.
    fn request(self, phase: Phase) -> (bool, bool, f64, shared::AirPurpose) {
        match self {
            Self::Chase => (false, false, 0.0, shared::AirPurpose::Track),
            Self::Dive => (false, true, 0.0, shared::AirPurpose::Dive),
            Self::Surface => (false, false, 1.5, shared::AirPurpose::Maneuver),
            Self::Tactical => (
                !matches!(phase, Phase::BreathPass | Phase::BitePass | Phase::Egress),
                false,
                3.0,
                if matches!(phase, Phase::Approach | Phase::FireballPass) {
                    shared::AirPurpose::Track
                } else {
                    shared::AirPurpose::Maneuver
                },
            ),
        }
    }
}

#[derive(Default)]
struct Flight {
    uuid: Option<[u8; 16]>,
    target: i32,
    touched: i64,
    phase: Phase,
    since: i64,
    side: f64,
    next_attack: i64,
    next_approach: i64,
    route: Option<Point>,
    route_leg: RouteLeg,
    route_speed: f64,
    route_at: i64,
    approach: Option<Point>,
    run: Option<Point>,
    blocked: bool,
    next_course: i64,
    tactic: shared::TacticalFlight,
    target_air: bool,
    flying: bool,
    takeoff_until: i64,
    maneuver_until: i64,
    landing: bool,
    last_visible: Option<Point>,
    space: FlightSpace,
}

static FLIGHTS: Mutex<Option<HashMap<i32, Flight>>> = Mutex::new(None);

pub(super) fn active(mob: Entity<'_>) -> bool {
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&mob.id()))
        .is_some_and(|f| f.flying)
}

pub(super) fn collision_phase(mob: Entity<'_>) -> (bool, bool, bool) {
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&mob.id()))
        .map_or((false, false, false), |f| {
            (f.flying, f.taking_off(now()), f.landing)
        })
}

pub(super) fn reset(mob: Entity<'_>) {
    if let Some(all) = FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        && all.remove(&mob.id()).is_some_and(|f| f.flying)
    {
        shared::stop(mob);
    }
}

pub(super) enum Tick {
    Ground,
    Moved,
    AdvanceAttack,
}

fn horizontal(v: Point, fallback: Point) -> Point {
    let h = [v[0], 0.0, v[2]];
    if length(h) < 1e-6 { fallback } else { unit(h) }
}
fn dot(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn lateral(v: Point) -> Point {
    [-v[2], 0.0, v[0]]
}
fn turned(from: Point, toward: Point, max_degrees: f64) -> Point {
    let a = from[2].atan2(from[0]);
    let b = toward[2].atan2(toward[0]);
    let d = (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let angle = a + d.clamp(-max_degrees.to_radians(), max_degrees.to_radians());
    [angle.cos(), 0.0, angle.sin()]
}

// DragonCombatAim.flightPassSpeed uses the actual flight-speed attribute and
// the current target position, not the predicted steering waypoint.
fn breath_pass_speed(
    view: EntityView,
    target: Point,
    target_motion: Point,
    flight_speed: f64,
) -> f64 {
    let delta = sub(target, view.position);
    let toward = horizontal(delta, forward(view.body_yaw));
    let target_speed = dot(target_motion, toward);
    let closing = (dot(view.motion, toward) - target_speed).max(0.0);
    let braking = closing * 6.0 + closing * closing / 0.24;
    let gap = delta[0].hypot(delta[2]) - 30.0 - braking;
    let flight_speed = flight_speed.max(0.01);
    (flight_speed * 2.8).min((target_speed + gap * 0.1).max(0.2)) / flight_speed
}

fn fireball_approach(
    view: EntityView,
    target: Point,
    target_height: f64,
    target_motion: Point,
    spacing: f64,
    side: f64,
) -> Point {
    let center = add(target, [0.0, target_height + 2.0, 0.0]);
    let delta = sub(center, view.position);
    let motion = [target_motion[0], 0.0, target_motion[2]];
    let course = if dot(motion, motion) > 0.09 && dot(motion, delta) > 0.0 {
        unit(motion)
    } else {
        horizontal(delta, forward(view.yaw))
    };
    add(
        sub(add(center, scale(motion, 3.0)), scale(course, spacing)),
        scale(lateral(course), side),
    )
}

fn fireball_pass_speed(flight_speed: f64, needs_alignment: bool) -> f64 {
    2.4_f64.min(if needs_alignment { 0.4 } else { 0.65 } / flight_speed.max(0.01))
}

// DragonCombatAim.applyFacing/flightYaw: the shot owns the head and pitch,
// while the torso approaches the same heading at six degrees per tick.
fn breath_facing(yaw: f32, direction: Point) -> (f32, f32, f32) {
    let head = (-direction[0]).atan2(direction[2]).to_degrees() as f32;
    let pitch = (-direction[1])
        .atan2(direction[0].hypot(direction[2]))
        .to_degrees() as f32;
    let delta = (head - yaw + 180.0).rem_euclid(360.0) - 180.0;
    (yaw + delta.clamp(-6.0, 6.0), head, pitch)
}

fn high_above_floor(world: World<'_>, at: Point) -> bool {
    (1..=3).all(|dy| {
        world
            .collision_shape(cell(add(at, [0.0, -f64::from(dy), 0.0])))
            .is_some_and(|s| s.is_empty())
    })
}

fn dive_chase_range(dragon: Point, target_center: Point, destination: Point) -> bool {
    let [dx, dy, dz] = sub(dragon, target_center);
    dy >= 10.0 && dx * dx + dz * dz <= 48.0 * 48.0 && destination[1] < dragon[1] - 2.0
}

impl Flight {
    fn taking_off(&self, tick: i64) -> bool {
        tick < self.takeoff_until
    }

    fn hold_flight(&mut self, tick: i64, duration: i64) {
        self.maneuver_until = self.maneuver_until.max(tick + duration);
    }

    fn clear_route(&mut self) {
        self.route = None;
        self.approach = None;
        self.run = None;
        self.blocked = false;
        self.phase(Phase::Chase);
    }

    fn takeoff_step(&mut self, world: World<'_>, mob: Entity<'_>, view: EntityView) {
        self.steer(world, mob, view, None);
        // DragonTakeoff sustains 0.12 upward velocity while its animation runs.
        if let (Some(body), Some(current)) = (mob.body(), mob.view()) {
            let mut motion = current.motion;
            motion[1] = motion[1].max(0.12);
            if flight_route::motion_clear(world, mob, body, current.position, motion) {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        }
    }
    fn phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = now();
    }
    fn age(&self) -> i64 {
        now() - self.since
    }
    fn issue(&mut self, destination: Option<Point>, speed: f64) {
        if self
            .route
            .zip(destination)
            .is_none_or(|(a, b)| length(sub(a, b)) > 0.5)
        {
            self.route_at = now();
            self.blocked = false;
        }
        self.route = destination;
        self.route_leg = RouteLeg::Tactical;
        self.route_speed = speed;
    }
    fn failed(&self) -> bool {
        self.route.is_none() || self.blocked && now() - self.route_at > 3
    }
    fn reached(&self, at: Point) -> bool {
        self.route.is_some_and(|r| length(sub(r, at)) <= 4.0)
    }
    fn observe(&mut self, target: EntityView, visible: bool) {
        if visible {
            self.last_visible = Some(target.position);
        }
    }
    fn fit(
        &self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        mut at: Point,
        feet: Point,
        height: f64,
    ) -> Option<Point> {
        if !self.target_air {
            at[1] = feet[1] + height;
        }
        let body = mob.body()?;
        // Preserve local ceiling: never fit a destination above a roof above our present column.
        let ceiling = (1..=32).find(|dy| !clear_body(world, body, [0.0, f64::from(*dy), 0.0]));
        if let Some(ceiling) = ceiling {
            at[1] = at[1].min(view.position[1] + f64::from(ceiling) - 2.0);
        }
        for dy in [0, 1, -1, 2, -2, 3, -3] {
            let dest = add(at, [0.0, f64::from(dy), 0.0]);
            if flight_route::box_clear(world, mob, body, view.position, sub(dest, view.position)) {
                return Some(dest);
            }
        }
        None
    }
    fn steer(&mut self, world: World<'_>, mob: Entity<'_>, view: EntityView, aim: Option<Point>) {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        if let Some(mobs) = MOBS.get() {
            mobs.set_no_gravity(mob, true);
        }
        let Some(destination) = self.route else {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
            return;
        };
        let (brake, diving, tolerance, purpose) = self.route_leg.request(self.phase);
        self.blocked = !shared::steer_flight(
            world,
            mob,
            view,
            destination,
            aim,
            self.route_speed * shared::flight_speed(mob, "ignivorus", SPEED),
            6.0,
            brake,
            diving,
            tolerance,
            purpose,
        );
    }
    fn steer_breath(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        direction: Point,
    ) {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        if let Some(mobs) = MOBS.get() {
            mobs.set_no_gravity(mob, true);
        }
        let (motion, clear) = self.route.map_or(([0.0; 3], false), |destination| {
            shared::route_motion(
                world,
                mob,
                view,
                destination,
                self.route_speed * shared::flight_speed(mob, "ignivorus", SPEED),
                false,
                false,
                3.0,
                shared::AirPurpose::Maneuver,
            )
        });
        self.blocked = !clear;
        let (yaw, head_yaw, pitch) = breath_facing(view.yaw, direction);
        // The movement executor only turns the body when moving horizontally;
        // applyFacing also turns it when the dragon is nearly stationary.
        let yaw = if motion[0].hypot(motion[2]) > 0.01 || view.motion[0].hypot(view.motion[2]) < 0.1
        {
            yaw
        } else {
            view.yaw
        };
        mob.reset_fall_distance();
        mob.change(&EntityChange {
            mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            motion,
            yaw,
            body_yaw: yaw,
            head_yaw,
            ..Default::default()
        });
        mob.set_pitch(pitch);
    }
    fn egress(&mut self, world: World<'_>, mob: Entity<'_>, view: EntityView, feet: Point) {
        self.phase(Phase::Egress);
        self.hold_flight(now(), 20);
        let heading = self
            .run
            .unwrap_or_else(|| horizontal(view.motion, forward(view.body_yaw)));
        let mut at = add(
            add(view.position, scale(heading, 28.0)),
            scale(lateral(heading), 8.0 * self.side),
        );
        if self.target_air {
            at[1] = feet[1] + (view.position[1] - feet[1]).clamp(-3.0, 3.0);
        }
        self.issue(self.fit(world, mob, view, at, feet, 12.0), 3.5);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tick(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    s: &mut State,
    target: i32,
    feet: Point,
    width: f64,
    visible: bool,
    expectation: learning::Expectation,
) -> Tick {
    let Some(tv) = ENTITIES
        .get()
        .and_then(|e| e.with_entity(world, target, |e| e.view()))
        .flatten()
    else {
        return Tick::Ground;
    };
    let uuid = MOBS.get().and_then(|m| m.uuid(mob));
    let mut flight = {
        let mut all = FLIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        let all = all.get_or_insert_default();
        all.retain(|_, f| now().saturating_sub(f.touched) < 200);
        all.remove(&mob.id()).unwrap_or_default()
    };
    if flight.uuid != uuid || flight.touched == 0 {
        flight = Flight {
            uuid,
            target,
            side: if random(2) == 0 { -1.0 } else { 1.0 },
            since: now(),
            ..Default::default()
        };
    } else if flight.target != target {
        flight.target = target;
        flight.side = if random(2) == 0 { -1.0 } else { 1.0 };
        flight.next_approach = 0;
        flight.last_visible = None;
        if !flight.taking_off(now()) {
            flight.clear_route();
        }
    }
    flight.touched = now();
    let anchor = shared::movement_view(world, target, tv);
    let surface =
        visible && crate::combat_volitans::water::anchor(world, target).is_some_and(|a| a.wet);
    flight.observe(anchor, visible);
    let prey = super::bite_only_prey(world, mob, target);
    let ranged = !prey && s.ranged_flight_ready(now());
    let tactic = flight.tactic.plan(
        world,
        mob,
        view,
        target,
        tv,
        visible,
        s.attack.is_some()
            || flight.taking_off(now())
            || now() < flight.maneuver_until
            || now() < s.locked_until
            || s.bulldoze
            || now() < s.leap.recovery_until
            || s.skyfall_wait_landing
            || (view.on_ground && !prey && super::skyfall::wild_ready(mob, s)),
        ranged,
        prey,
        surface,
        shared::FlightProfile::ignivorus(s.phase_two),
    );
    flight.target_air = flight.tactic.target_air();
    let result = tick_flight(
        world,
        mob,
        view,
        s,
        &mut flight,
        feet,
        if surface {
            let mut point = anchor.position;
            point[1] = shared::surface_height(world, point).unwrap_or(view.position[1] - 14.0);
            point
        } else {
            anchor.position
        },
        anchor.motion,
        width,
        visible,
        expectation,
        tactic,
    );
    FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .insert(mob.id(), flight);
    result
}

#[allow(clippy::too_many_arguments)]
fn tick_flight(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    s: &mut State,
    f: &mut Flight,
    feet: Point,
    movement_anchor: Point,
    target_motion: Point,
    width: f64,
    visible: bool,
    expectation: learning::Expectation,
    tactic: shared::Tactic,
) -> Tick {
    if wet(world, mob)
        || s.attack
            .is_some_and(|a| !matches!(a, Attack::Breath | Attack::Fireball | Attack::Bite))
    {
        if f.flying {
            shared::stop(mob);
        }
        f.flying = false;
        f.takeoff_until = 0;
        f.landing = false;
        f.clear_route();
        return Tick::Ground;
    }
    let Some(body) = mob.body() else {
        return Tick::Ground;
    };
    let own_width = body.max[0] - body.min[0];
    let height = body.max[1] - body.min[1];
    let gap = (length(sub(feet, view.position)) - (own_width + width) * 0.5).max(0.0);
    let target_range = length(sub(feet, view.position));
    let target_motion = if visible { target_motion } else { [0.0; 3] };
    let prey = super::bite_only_prey(world, mob, f.target);
    let favor = !prey
        && !f.target_air
        && !crate::combat_volitans::water::anchor(world, f.target).is_some_and(|a| a.wet);
    let breath_ready = !prey
        && now() >= s.air_major_ready
        && now() >= s.air_cadence_ready
        && s.ready[Attack::Breath.index()] <= now()
        && s.can_start_ai_breath();
    let fireball_ready = !prey
        && (s.phase_two || favor)
        && now() >= s.air_major_ready
        && now() >= s.air_cadence_ready
        && s.ready[Attack::Fireball.index()] <= now();
    let ranged = breath_ready || fireball_ready;
    if f.taking_off(now()) {
        if view.on_ground || clear_body(world, body, [0.0, 1.5, 0.0]) {
            f.takeoff_step(world, mob, view);
            return Tick::Moved;
        }
        f.takeoff_until = now();
    }
    if f.takeoff_until != 0 {
        f.takeoff_until = 0;
        f.clear_route();
        if view.on_ground {
            f.flying = false;
            shared::stop(mob);
        }
    }
    if tactic == shared::Tactic::Land && !view.on_ground && s.attack.is_none() {
        f.tactic.land(
            world,
            mob,
            view,
            movement_anchor,
            2.4 * shared::flight_speed(mob, "ignivorus", SPEED),
        );
        f.flying = true;
        f.landing = true;
        f.route = None;
        return Tick::Moved;
    }
    if f.landing {
        f.landing = false;
        f.clear_route();
        if view.on_ground {
            f.flying = false;
            shared::stop(mob);
            // Shared landing recovery owns the subsequent 18/20-tick lock.
            crate::landing::note_descent(mob);
            return Tick::Moved;
        }
    }
    if view.on_ground && tactic != shared::Tactic::Air && f.flying && s.attack.is_none() {
        shared::stop(mob);
        f.flying = false;
        f.route = None;
        f.phase(Phase::Chase);
        return Tick::Ground;
    }
    if view.on_ground && !f.flying {
        if tactic != shared::Tactic::Air
            || !visible
            || s.attack.is_some()
            || !crate::combat::air::takeoff_clear(world, mob, view)
        {
            return Tick::Ground;
        }
        let Some(dest) = [
            add(
                add(
                    view.position,
                    scale(
                        horizontal(sub(movement_anchor, view.position), forward(view.yaw)),
                        16.0,
                    ),
                ),
                [0.0, 10.0, 0.0],
            ),
            add(view.position, [0.0, 10.0, 0.0]),
        ]
        .into_iter()
        .find(|p| {
            flight_route::motion_clear(world, mob, body, view.position, sub(*p, view.position))
        }) else {
            return Tick::Ground;
        };
        f.flying = true;
        f.takeoff_until = now() + TAKEOFF_TICKS;
        f.issue(Some(dest), 2.4);
        f.takeoff_step(world, mob, view);
        return Tick::Moved;
    }
    if !f.flying && !crate::flight::active(mob.id()) && !high_above_floor(world, view.position) {
        return Tick::Ground;
    }
    f.flying = true;
    if visible
        && !prey
        && s.attack.is_none()
        && now() >= s.air_major_ready
        && now() >= s.air_cadence_ready
        && super::skyfall::wild_ready(mob, s)
    {
        super::begin_ai_attack(
            world,
            mob,
            s,
            Attack::Skyfall,
            f.target,
            view,
            gap,
            length(target_motion),
            expectation,
            true,
        );
        s.record_air_attack(Attack::Skyfall, now(), favor);
        return Tick::Moved;
    }
    let focus = if visible {
        movement_anchor
    } else {
        f.last_visible.unwrap_or(view.position)
    };
    let target_air = f.target_air;
    let predicted = |ticks| {
        let center = if movement_anchor != feet {
            shared::predict(focus, target_motion, ticks, 12.0)
        } else {
            learning::predict(mob, ticks, 12.0).unwrap_or(add(focus, scale(target_motion, ticks)))
        };
        [
            center[0],
            if target_air {
                center[1] - height * 0.5
            } else {
                focus[1]
            },
            center[2],
        ]
    };
    let heading = horizontal(view.motion, forward(view.body_yaw));
    let toward = horizontal(sub(focus, view.position), heading);
    let bite_aligned = dot(
        super::look_direction(view.head_yaw, view.pitch),
        unit(sub(
            ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, f.target, |e| e.body()))
                .flatten()
                .map_or(focus, |b| scale(add(b.min, b.max), 0.5)),
            scale(add(body.min, body.max), 0.5),
        )),
    ) > 0.1;
    let breath_shot = s.attack.is_none()
        && visible
        && breath_ready
        && gap >= 10.0 + expectation.spacing()
        && super::ai_breath_shot(world, mob, s, f.target, true, FIRING_RANGE)
            .is_some_and(|shot| shot.0);
    let fireball_shot = s.attack.is_none()
        && visible
        && fireball_ready
        && super::fireball_shot_ready(world, mob, s, f.target);
    let bite_ready = now() >= s.air_cadence_ready && s.ready[Attack::Bite.index()] <= now();
    let mut start = None;
    let opening = |f: &mut Flight| {
        if !visible || now() < f.next_attack {
            return None;
        }
        if !breath_shot && !fireball_shot {
            return None;
        }
        f.next_attack = now() + 16;
        let fw = learning::projectile_expectation(mob, true).weight();
        let bw = expectation.weight();
        ranged_opening(
            breath_shot,
            fireball_shot,
            f.target_air,
            favor,
            [bw, fw],
            random(10_000) as f64 / 10_000.0,
        )
    };
    if let Some(attack) = s.attack {
        match attack {
            Attack::Breath => {
                if f.phase != Phase::BreathPass {
                    f.phase(Phase::BreathPass);
                    f.next_course = 0;
                }
                if f.age() >= 170 || f.failed() && f.age() > 3 {
                    super::finish_ai_breath(
                        world,
                        mob,
                        s,
                        if f.failed() {
                            learning::Outcome::Blocked
                        } else {
                            learning::Outcome::Completed
                        },
                    );
                    f.egress(world, mob, view, focus);
                } else if visible {
                    let speed = breath_pass_speed(
                        view,
                        feet,
                        target_motion,
                        shared::flight_speed(mob, "ignivorus", SPEED),
                    );
                    if now() >= f.next_course {
                        f.next_course = now() + 6;
                        f.run = Some(heading);
                        let look = (view.motion[0].hypot(view.motion[2]) * 16.0).clamp(16.0, 32.0);
                        let delta = sub(predicted(3.0), view.position);
                        let h = delta[0].hypot(delta[2]);
                        let shot_heading = s.breath_visual_direction.map_or(heading, |direction| {
                            if direction[0].hypot(direction[2]) > 0.001 {
                                horizontal(direction, heading)
                            } else {
                                heading
                            }
                        });
                        let course = turned(
                            heading,
                            horizontal(
                                add(
                                    scale(shot_heading, look.max(h)),
                                    scale(lateral(shot_heading), 6.0 * f.side),
                                ),
                                shot_heading,
                            ),
                            36.0,
                        );
                        let rise = (delta[1] * (look / h.max(1.0)).min(1.0))
                            .clamp(-look * 0.5, look * 0.5);
                        let destination =
                            add(add(view.position, scale(course, look)), [0.0, rise, 0.0]);
                        f.issue(f.fit(world, mob, view, destination, focus, 12.0), speed);
                    } else {
                        f.route_speed = speed;
                    }
                }
            }
            Attack::Fireball => {
                f.hold_flight(now(), 20);
                if f.phase != Phase::FireballPass {
                    f.phase(Phase::FireballPass);
                    f.next_course = 0;
                }
                if visible && now() >= f.next_course {
                    f.next_course = now() + 10;
                    let heading = if view.motion[0].hypot(view.motion[2]) > 0.2 {
                        horizontal(view.motion, forward(view.body_yaw))
                    } else {
                        forward(view.body_yaw)
                    };
                    let dest = if dot(heading, toward) < 0.0 {
                        Some(add(
                            view.position,
                            scale(turned(heading, toward, 45.0), 22.0),
                        ))
                    } else {
                        ENTITIES.get().and_then(|entities| {
                            entities
                                .with_entity(world, f.target, |target| {
                                    let v = target.view()?;
                                    let b = target.body()?;
                                    Some(fireball_approach(
                                        view,
                                        v.position,
                                        b.max[1] - b.min[1],
                                        v.motion,
                                        28.0 + own_width * 0.5,
                                        f.side * 6.0,
                                    ))
                                })
                                .flatten()
                        })
                    };
                    f.issue(
                        dest.and_then(|dest| f.fit(world, mob, view, dest, focus, 14.0)),
                        2.4,
                    );
                }
                if visible {
                    f.route_speed = fireball_pass_speed(
                        shared::flight_speed(mob, "ignivorus", SPEED),
                        s.fireball_needs_alignment,
                    );
                }
                if f.failed() && f.age() > 3 {
                    learning::finish(mob, learning::Outcome::Cancelled);
                    s.attack = None;
                    s.finish_ai_cooldown(Attack::Fireball, now());
                    f.egress(world, mob, view, focus);
                }
            }
            Attack::Bite => {
                if f.phase == Phase::BitePass
                    && (f.failed() || f.reached(view.position) || f.age() >= 32)
                {
                    f.egress(world, mob, view, focus);
                }
            }
            _ => unreachable!(),
        }
        if f.phase == Phase::BreathPass
            && let Some(direction) = s.breath_visual_direction
        {
            f.steer_breath(world, mob, view, direction);
        } else {
            f.steer(world, mob, view, visible.then_some(feet));
        }
        return if s.attack.is_some() {
            Tick::AdvanceAttack
        } else {
            Tick::Moved
        };
    }
    if matches!(f.phase, Phase::BreathPass | Phase::FireballPass) {
        f.egress(world, mob, view, focus);
        f.steer(world, mob, view, visible.then_some(feet));
        return Tick::Moved;
    }
    if f.phase == Phase::Egress
        && (f.failed()
            || f.age() >= 55
            || f.age() >= 16 && f.reached(view.position)
            || target_range > FIRING_RANGE + 12.0)
    {
        f.phase(Phase::Chase);
        f.route = None;
        f.run = None;
        f.side = -f.side;
    }
    if f.phase == Phase::Approach && f.target_air {
        f.clear_route();
    }
    match f.phase {
        Phase::Chase => {
            if f.target_air && gap >= 10.0 && target_range <= FIRING_RANGE && ranged {
                start = opening(f);
            }
            if start.is_none() {
                if visible
                    && crate::combat_volitans::water::anchor(world, f.target).is_some_and(|a| a.wet)
                {
                    if f.route.is_none() || f.reached(view.position) || now() >= f.next_approach {
                        f.next_approach = now() + 20;
                        f.issue(
                            shared::surface_lane(world, mob, view, focus, 32.0, 14.0, f.side),
                            0.7 / SPEED,
                        );
                        f.route_leg = RouteLeg::Surface;
                    }
                    start = opening(f);
                } else if visible
                    && favor
                    && gap < 10.0 + expectation.spacing()
                    && now() >= f.next_approach
                    && ranged
                {
                    f.next_approach = now() + 20;
                    f.egress(world, mob, view, focus);
                } else if visible && gap <= 7.0 {
                    f.phase(Phase::BitePass);
                    f.run = Some(toward);
                    let dest = add(predicted(4.0), scale(toward, 14.0));
                    f.issue(f.fit(world, mob, view, dest, focus, 5.0), 3.5);
                    if bite_aligned && bite_ready {
                        start = Some(Attack::Bite);
                    }
                } else if !f.target_air
                    && visible
                    && now() >= f.next_approach
                    && gap >= 10.0
                    && target_range <= FIRING_RANGE
                    && ranged
                {
                    let away = scale(toward, -1.0);
                    let dest = add(
                        add(
                            predicted(4.0),
                            scale(away, 30.0 + own_width * 0.5 + expectation.spacing()),
                        ),
                        add(
                            scale(lateral(away), f.side * 12.0),
                            scale(lateral(toward), expectation.air_side()),
                        ),
                    );
                    f.phase(Phase::Approach);
                    f.approach = Some(focus);
                    f.issue(f.fit(world, mob, view, dest, focus, 14.0), 2.4);
                    if f.route.is_none() {
                        f.next_approach = now() + 120;
                        s.ranged_flight_deferred_until =
                            s.ranged_flight_deferred_until.max(f.next_approach);
                        f.egress(world, mob, view, focus);
                    }
                } else if visible || f.route.is_none() {
                    let mut dest = f.fit(
                        world,
                        mob,
                        view,
                        predicted(5.0),
                        focus,
                        if ranged { 14.0 } else { 6.0 },
                    );
                    let dive = visible
                        && f.target_air
                        && dest.as_mut().is_some_and(|dest| {
                            let Some(target) =
                                crate::combat_volitans::water::anchor(world, f.target)
                            else {
                                return false;
                            };
                            if !dive_chase_range(view.position, target.center, *dest) {
                                return false;
                            }
                            // IgnivorusAirCombatBehaviour.tickChase adds six blocks of clearance
                            // above a known floor, then rechecks that the request still descends.
                            if let Some(floor) = f.space.floor_at(
                                world,
                                *dest,
                                body,
                                view.position,
                                moddedmc_api::tick_count(),
                            ) {
                                dest[1] = dest[1].max(floor + 6.0);
                            }
                            dest[1] < view.position[1] - 2.0
                        });
                    f.issue(dest, if dive { 7.0 } else { 6.25 });
                    f.route_leg = if dive {
                        RouteLeg::Dive
                    } else {
                        RouteLeg::Chase
                    };
                }
            }
        }
        Phase::Approach => {
            if f.target_air {
                f.phase(Phase::Chase);
            } else if f.age() >= 80
                || f.failed()
                || !visible
                || !ranged
                || gap < 8.0
                || f.approach.is_none_or(|p| length(sub(p, focus)) > 20.0)
            {
                f.next_approach = now() + 120;
                s.ranged_flight_deferred_until =
                    s.ranged_flight_deferred_until.max(f.next_approach);
                f.egress(world, mob, view, focus);
            } else {
                start = opening(f);
                let flight_speed = shared::flight_speed(mob, "ignivorus", SPEED).max(0.01);
                f.route_speed = if f.route.is_some_and(|p| {
                    let delta = sub(p, view.position);
                    length(delta) > 1.0 && dot(unit(delta), unit(sub(focus, view.position))) < 0.6
                }) {
                    0.4 / flight_speed
                } else {
                    2.4
                };
            }
        }
        Phase::BitePass => {
            if visible && gap <= 7.0 && bite_aligned && bite_ready {
                start = Some(Attack::Bite);
            }
            if f.failed() || f.reached(view.position) || f.age() >= 32 {
                f.egress(world, mob, view, focus);
            }
        }
        _ => {}
    }
    if let Some(a) = start {
        super::begin_ai_attack(
            world,
            mob,
            s,
            a,
            f.target,
            view,
            gap,
            length(target_motion),
            expectation,
            true,
        );
        s.record_air_attack(a, now(), favor);
        match a {
            Attack::Breath => {
                f.hold_flight(now(), 40);
                s.breath_air_target = f.target_air;
                f.phase(Phase::BreathPass);
                f.next_course = 0;
            }
            Attack::Fireball => {
                f.hold_flight(now(), 60);
                f.phase(Phase::FireballPass);
                f.next_course = 0;
            }
            _ => {}
        }
    }
    if f.phase == Phase::BreathPass
        && let Some(direction) = s.breath_visual_direction
    {
        f.steer_breath(world, mob, view, direction);
    } else {
        f.steer(world, mob, view, visible.then_some(feet));
    }
    Tick::Moved
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chase_and_tactical_routes_use_distinct_arrival_distances() {
        // IgnivorusAirCombatBehaviour.java:197-199,266,380,509.
        assert_eq!(
            RouteLeg::Chase.request(Phase::Chase),
            (false, false, 0.0, shared::AirPurpose::Track)
        );
        assert_eq!(
            RouteLeg::Dive.request(Phase::Chase),
            (false, true, 0.0, shared::AirPurpose::Dive)
        );
        assert_eq!(
            RouteLeg::Tactical.request(Phase::Approach),
            (true, false, 3.0, shared::AirPurpose::Track)
        );
        assert_eq!(
            RouteLeg::Tactical.request(Phase::Egress),
            (false, false, 3.0, shared::AirPurpose::Maneuver)
        );
        assert_eq!(
            RouteLeg::Tactical.request(Phase::BreathPass),
            (false, false, 3.0, shared::AirPurpose::Maneuver)
        );
    }

    #[test]
    fn ranged_pass_speed_uses_the_configured_flight_attribute() {
        let view = EntityView {
            position: [0.0, 64.0, 0.0],
            motion: [1.0, 0.0, 0.0],
            ..Default::default()
        };
        let target = [40.0, 64.0, 0.0];
        let speed = breath_pass_speed(view, target, [0.0; 3], 0.5);
        assert!((speed - 0.4).abs() < 1e-9);
        let speed = breath_pass_speed(view, [100.0, 64.0, 0.0], [0.0; 3], 0.5);
        assert!((speed - 2.8).abs() < 1e-9);
        assert!((fireball_pass_speed(0.5, true) - 0.8).abs() < 1e-9);
        assert!((fireball_pass_speed(0.5, false) - 1.3).abs() < 1e-9);
        assert!((fireball_pass_speed(0.1, false) - 2.4).abs() < 1e-9);
    }

    #[test]
    fn fireball_approach_follows_a_fleeing_targets_horizontal_course() {
        let view = EntityView {
            position: [0.0, 64.0, 0.0],
            ..Default::default()
        };
        let target = [40.0, 80.0, 10.0];
        let approach = fireball_approach(view, target, 2.0, [0.0, -2.0, 1.0], 30.0, 6.0);
        assert_eq!(approach, [34.0, 84.0, -17.0]);
    }

    #[test]
    fn breath_pass_head_and_pitch_follow_shot_while_body_turns_six_degrees() {
        let direction = super::super::look_direction(-170.0, 35.0);
        let (body, head, pitch) = breath_facing(175.0, direction);
        assert!((body - 181.0).abs() < 1e-4);
        assert!((head + 170.0).abs() < 1e-4);
        assert!((pitch - 35.0).abs() < 1e-4);
        let (body, _, _) = breath_facing(-173.0, direction);
        assert!((body + 170.0).abs() < 1e-4);
    }
    #[test]
    fn java_takeoff_and_maneuver_windows_do_not_expire_early() {
        let mut f = Flight {
            takeoff_until: 100 + TAKEOFF_TICKS,
            ..Default::default()
        };
        assert!(f.taking_off(126));
        assert!(!f.taking_off(127));
        f.hold_flight(127, 60);
        f.hold_flight(130, 20);
        assert_eq!(f.maneuver_until, 187);
        f.hold_flight(180, 20);
        assert_eq!(f.maneuver_until, 200);
    }

    #[test]
    fn fireball_cooldown_is_measured_from_start_and_repeat_is_per_ability() {
        let mut s = State::default();
        s.record_air_attack(Attack::Fireball, 100, true);
        assert_eq!(s.ready[Attack::Fireball.index()], 340);
        assert_eq!(s.ready[Attack::Bite.index()], 0);
        s.finish_ai_cooldown(Attack::Fireball, 140);
        assert_eq!(s.ready[Attack::Fireball.index()], 340);
        assert_eq!(s.air_major_ready, 160);
        assert_eq!(s.air_cadence_ready, 150);
    }
    #[test]
    fn java_ranged_opening_uses_independent_shots_and_air_target_priority() {
        assert_eq!(
            ranged_opening(false, true, true, false, [1.0, 1.0], 0.99),
            Some(Attack::Fireball)
        );
        assert_eq!(
            ranged_opening(true, true, true, false, [1.0, 10.0], 0.0),
            Some(Attack::Breath)
        );
        assert_eq!(
            ranged_opening(true, true, false, true, [1.0, 1.0], 0.49),
            Some(Attack::Fireball)
        );
        assert_eq!(
            ranged_opening(true, true, false, true, [1.0, 1.0], 0.50),
            Some(Attack::Breath)
        );
        assert_eq!(
            ranged_opening(true, true, false, false, [1.0, 2.0], 0.50),
            Some(Attack::Fireball)
        );
        assert_eq!(
            ranged_opening(false, false, false, true, [1.0, 1.0], 0.0),
            None
        );
    }
    #[test]
    fn air_course_turn_is_bounded() {
        let heading = [1.0, 0.0, 0.0];
        let next = turned(heading, [-1.0, 0.0, 0.0], 45.0);
        assert!((dot(heading, next) - 45_f64.to_radians().cos()).abs() < 1e-10);
    }

    #[test]
    fn dive_uses_horizontal_range_and_the_targets_current_center() {
        let dragon = [0.0, 30.0, 0.0];
        let destination = [48.0, 25.0, 0.0];
        assert!(dive_chase_range(dragon, [48.0, 20.0, 0.0], destination));
        assert!(!dive_chase_range(dragon, [48.01, 20.0, 0.0], destination));
        assert!(!dive_chase_range(dragon, [0.0, 20.01, 0.0], destination));
        assert!(!dive_chase_range(
            dragon,
            [0.0, 20.0, 0.0],
            [0.0, 28.0, 0.0]
        ));
    }
}
