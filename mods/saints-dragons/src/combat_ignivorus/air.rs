//! Ignivorus aerial combat phases from the 0.9.88 brain.
use super::{Attack, State, add, forward, learning, length, now, scale, sub, unit, wet};
use crate::{
    ENTITIES, MOB_AI, MOBS,
    ai::random,
    combat::air as shared,
    flight::{cell, clear_body},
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
    route_speed: f64,
    route_at: i64,
    approach: Option<Point>,
    run: Option<Point>,
    blocked: bool,
    next_course: i64,
    tactic: shared::TacticalFlight,
    target_air: bool,
    flying: bool,
    last_visible: Option<Point>,
}

static FLIGHTS: Mutex<Option<HashMap<i32, Flight>>> = Mutex::new(None);

pub(super) fn reset(mob: Entity<'_>) {
    if let Some(all) = FLIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        if all.remove(&mob.id()).is_some_and(|f| f.flying) {
            shared::stop(mob);
        }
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

fn high_above_floor(world: World<'_>, at: Point) -> bool {
    (1..=3).all(|dy| {
        world
            .collision_shape(cell(add(at, [0.0, -f64::from(dy), 0.0])))
            .is_some_and(|s| s.is_empty())
    })
}

impl Flight {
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
        let Some(body) = mob.body() else { return };
        let Some(destination) = self.route else {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
            return;
        };
        let exhausted = flight_route::exhausted(mob.id(), destination);
        let waypoint = flight_route::waypoint(world, mob, view.position, destination, false);
        let exhausted = exhausted || flight_route::exhausted(mob.id(), destination);
        let delta = sub(waypoint, view.position);
        let speed = self.route_speed * SPEED;
        let desired = crate::combat::air::flight_velocity(
            view.motion,
            delta,
            speed,
            length(sub(waypoint, destination)) < 0.1
                && !matches!(self.phase, Phase::BitePass | Phase::Egress),
            matches!(self.phase, Phase::BitePass | Phase::Egress),
            view.on_ground,
            !view.on_ground && delta[1] < -7.0,
        );
        let motion =
            if !exhausted && flight_route::motion_clear(world, mob, body, view.position, desired) {
                self.blocked = false;
                desired
            } else {
                self.blocked = true;
                if !exhausted {
                    flight_route::blocked(mob.id());
                }
                [0.0; 3]
            };
        let wanted = aim.map_or(delta, |p| sub(p, view.position));
        let current = forward(view.body_yaw);
        let heading = turned(current, horizontal(wanted, current), 6.0);
        let yaw = (-heading[0]).atan2(heading[2]).to_degrees() as f32;
        let pitch = -wanted[1].atan2(wanted[0].hypot(wanted[2])).to_degrees() as f32;
        let change = (pitch - view.pitch + 180.0).rem_euclid(360.0) - 180.0;
        if change.abs() >= 3.5 {
            mob.set_pitch(view.pitch + change.clamp(-2.5, 2.5));
        }
        mob.reset_fall_distance();
        mob.change(&EntityChange {
            mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            motion,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..Default::default()
        });
        crate::combat::air::update_pitch(mob, view, motion, !view.on_ground && delta[1] < -7.0);
    }
    fn egress(&mut self, world: World<'_>, mob: Entity<'_>, view: EntityView, feet: Point) {
        self.phase(Phase::Egress);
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
    if flight.uuid != uuid || flight.target != target {
        flight = Flight {
            uuid,
            target,
            side: if random(2) == 0 { -1.0 } else { 1.0 },
            since: now(),
            ..Default::default()
        };
    }
    flight.touched = now();
    let anchor = shared::movement_view(world, target, tv);
    let surface =
        visible && crate::combat_volitans::water::anchor(world, target).is_some_and(|a| a.wet);
    flight.observe(anchor, visible);
    let ranged = s.ready[Attack::Breath.index()] <= now() && s.breath_used <= 144.0
        || s.ready[Attack::Fireball.index()] <= now();
    let tactic = flight.tactic.plan(
        world,
        mob,
        view,
        target,
        tv,
        visible,
        s.attack.is_some(),
        ranged,
        false,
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
    let favor = !f.target_air && world.fluid_id(cell(feet)).as_deref() == Some("minecraft:empty");
    let breath_ready = s.ready[Attack::Breath.index()] <= now() && s.can_start_ai_breath();
    let fireball_ready = (s.phase_two || favor) && s.ready[Attack::Fireball.index()] <= now();
    let ranged = breath_ready || fireball_ready;
    if s.attack.is_none()
        && !s.ultimate_used
        && !crate::taming::is_tamed(mob)
        && MOBS
            .get()
            .and_then(|m| m.health(mob))
            .is_some_and(|(hp, max)| hp <= max * 0.6)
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
        );
        return Tick::Moved;
    }
    if tactic == shared::Tactic::Land && !view.on_ground && s.attack.is_none() {
        shared::land(world, mob, view, movement_anchor, 0.45);
        f.flying = true;
        f.route = None;
        return Tick::Moved;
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
        .find(|p| flight_route::box_clear(world, mob, body, view.position, sub(*p, view.position))) else {
            return Tick::Ground;
        };
        f.flying = true;
        f.issue(Some(dest), 2.4);
        f.steer(world, mob, view, None);
        return Tick::Moved;
    }
    if !f.flying && !crate::flight::active(mob.id()) && !high_above_floor(world, view.position) {
        return Tick::Ground;
    }
    f.flying = true;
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
    let aligned = dot(forward(view.body_yaw), toward) >= 0.1;
    let mut start = None;
    let opening = |f: &mut Flight| {
        if !visible || now() < f.next_attack || !aligned {
            return None;
        }
        let breath =
            breath_ready && gap >= 10.0 + expectation.spacing() && target_range <= FIRING_RANGE;
        let fireball = fireball_ready && target_range <= 64.0;
        if !breath && !fireball {
            return None;
        }
        f.next_attack = now() + 16;
        let base = if favor { 0.50 } else { 0.35 };
        let fw = learning::projectile_expectation(mob, true).weight();
        let bw = expectation.weight();
        let chance = base * fw / (base * fw + (1.0 - base) * bw);
        Some(
            if fireball && (!breath || !f.target_air && random(10_000) as f64 / 10_000.0 < chance) {
                Attack::Fireball
            } else {
                Attack::Breath
            },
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
                } else if visible && now() >= f.next_course {
                    f.next_course = now() + 6;
                    f.run = Some(heading);
                    let look = (view.motion[0].hypot(view.motion[2]) * 16.0).clamp(16.0, 32.0);
                    let delta = sub(predicted(3.0), view.position);
                    let h = delta[0].hypot(delta[2]);
                    let course = turned(
                        heading,
                        horizontal(
                            add(
                                scale(toward, look.max(h)),
                                scale(lateral(toward), 6.0 * f.side),
                            ),
                            toward,
                        ),
                        36.0,
                    );
                    let rise =
                        (delta[1] * (look / h.max(1.0)).min(1.0)).clamp(-look * 0.5, look * 0.5);
                    let destination =
                        add(add(view.position, scale(course, look)), [0.0, rise, 0.0]);
                    let target_speed = dot(target_motion, toward);
                    let closing = (dot(view.motion, toward) - target_speed).max(0.0);
                    let braking = closing * 6.0 + closing * closing / 0.24;
                    let speed = (SPEED * 2.8)
                        .min((target_speed + (h - 30.0 - braking) * 0.1).max(0.2))
                        / SPEED;
                    f.issue(f.fit(world, mob, view, destination, focus, 12.0), speed);
                }
            }
            Attack::Fireball => {
                if f.phase != Phase::FireballPass {
                    f.phase(Phase::FireballPass);
                    f.next_course = 0;
                }
                if visible && now() >= f.next_course {
                    f.next_course = now() + 10;
                    let dest = if dot(heading, toward) < 0.0 {
                        add(view.position, scale(turned(heading, toward, 45.0), 22.0))
                    } else {
                        add(
                            sub(predicted(3.0), scale(toward, 28.0 + own_width * 0.5)),
                            scale(lateral(toward), f.side * 6.0),
                        )
                    };
                    f.issue(
                        f.fit(world, mob, view, dest, focus, 14.0),
                        if aligned { 0.65 / SPEED } else { 0.4 / SPEED },
                    );
                }
                if f.failed() && f.age() > 3 {
                    learning::finish(mob, learning::Outcome::Cancelled);
                    s.attack = None;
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
        f.steer(world, mob, view, visible.then_some(feet));
        return if s.attack.is_some() {
            Tick::AdvanceAttack
        } else {
            Tick::Moved
        };
    }
    if matches!(f.phase, Phase::BreathPass | Phase::FireballPass) {
        f.egress(world, mob, view, focus);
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
    match f.phase {
        Phase::Chase => {
            if f.target_air && gap >= 10.0 && ranged {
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
                    if aligned && s.ready[Attack::Bite.index()] <= now() {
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
                } else if visible || f.route.is_none() {
                    let dest = predicted(5.0);
                    let dive =
                        f.target_air && view.position[1] - dest[1] > 10.0 && target_range <= 48.0;
                    f.issue(
                        f.fit(
                            world,
                            mob,
                            view,
                            dest,
                            focus,
                            if ranged { 14.0 } else { 6.0 },
                        ),
                        if dive { 7.0 } else { 6.25 },
                    );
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
                f.egress(world, mob, view, focus);
            } else {
                start = opening(f);
            }
        }
        Phase::BitePass => {
            if visible && gap <= 7.0 && aligned && s.ready[Attack::Bite.index()] <= now() {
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
        );
        match a {
            Attack::Breath => {
                s.breath_air_target = f.target_air;
                f.phase(Phase::BreathPass);
                f.next_course = 0;
            }
            Attack::Fireball => {
                f.phase(Phase::FireballPass);
                f.next_course = 0;
            }
            _ => {}
        }
    }
    f.steer(world, mob, view, visible.then_some(feet));
    Tick::Moved
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn air_course_turn_is_bounded() {
        let heading = [1.0, 0.0, 0.0];
        let next = turned(heading, [-1.0, 0.0, 0.0], 45.0);
        assert!((dot(heading, next) - 45_f64.to_radians().cos()).abs() < 1e-10);
    }
}
