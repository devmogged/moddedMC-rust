//! Shared flight request steering and target prediction for aerial combat.
use crate::{
    ENTITIES, MOB_AI, MOBS,
    flight::{add, length_squared, offset},
    flight_route,
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
};

pub(crate) use crate::flight_route::AirPurpose;

pub(crate) type Point = [f64; 3];
pub(crate) fn scale(v: Point, n: f64) -> Point {
    v.map(|x| x * n)
}
pub(crate) fn length(v: Point) -> f64 {
    length_squared(v).sqrt()
}
pub(crate) fn unit(v: Point) -> Point {
    let n = length(v);
    if n > 1e-8 {
        scale(v, 1.0 / n)
    } else {
        [0.0; 3]
    }
}
pub(crate) fn horizontal(v: Point, fallback: Point) -> Point {
    let h = [v[0], 0.0, v[2]];
    if length_squared(h) > 1e-8 {
        unit(h)
    } else {
        fallback
    }
}
pub(crate) fn forward(yaw: f32) -> Point {
    let r = f64::from(yaw).to_radians();
    [-r.sin(), 0.0, r.cos()]
}
pub(crate) fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
pub(crate) fn side(v: Point) -> Point {
    [-v[2], 0.0, v[0]]
}
pub(crate) fn predict(at: Point, motion: Point, ticks: f64, cap: f64) -> Point {
    let lead = scale(motion, ticks);
    add(at, scale(unit(lead), length(lead).min(cap)))
}

/// DragonCombatAim.steerFlightPass: bounded, shot-directed six-tick course.
pub(crate) fn ranged_pass_destination(
    view: EntityView,
    target_feet: Point,
    shot: Point,
    lateral: f64,
    turn_degrees: f64,
) -> Point {
    let speed = view.motion[0].hypot(view.motion[2]);
    let heading = if speed > 0.1 {
        horizontal(view.motion, forward(view.body_yaw))
    } else {
        forward(view.body_yaw)
    };
    let ahead = (speed * 16.0).clamp(16.0, 32.0);
    let delta = offset(target_feet, view.position);
    let distance = delta[0].hypot(delta[2]);
    let toward = horizontal(shot, heading);
    let wanted = unit(add(
        scale(toward, ahead.max(distance)),
        scale(side(toward), lateral),
    ));
    let perpendicular = side(heading);
    let angle = dot(wanted, perpendicular)
        .atan2(dot(wanted, heading))
        .clamp(-turn_degrees.to_radians(), turn_degrees.to_radians());
    let course = add(
        scale(heading, angle.cos()),
        scale(perpendicular, angle.sin()),
    );
    let height = (delta[1] * (ahead / distance.max(1.0)).min(1.0)).clamp(-ahead * 0.5, ahead * 0.5);
    add(add(view.position, scale(course, ahead)), [0.0, height, 0.0])
}

/// DragonCombatAim.flightPassSpeed, in blocks per tick (not a modifier).
pub(crate) fn ranged_pass_speed(
    view: EntityView,
    target_feet: Point,
    target_velocity: Point,
    maximum_speed: f64,
    firing_distance: f64,
) -> f64 {
    let delta = offset(target_feet, view.position);
    let toward = horizontal(delta, forward(view.body_yaw));
    let target_speed = dot(target_velocity, toward);
    let closing = (dot(view.motion, toward) - target_speed).max(0.0);
    let braking = closing * 6.0 + closing * closing / 0.24;
    let gap = delta[0].hypot(delta[2]) - firing_distance - braking;
    maximum_speed.min((target_speed + gap * 0.1).max(0.2))
}
pub(crate) fn dive(view: EntityView, target: Point) -> bool {
    view.position[1] - target[1] >= 7.0
        && (view.position[0] - target[0]).hypot(view.position[2] - target[2]) <= 42.0
}
pub(crate) fn water(world: World<'_>, p: Point) -> bool {
    world
        .fluid_id(crate::flight::cell(p))
        .is_some_and(|f| f.ends_with("water"))
}
/// Find the first non-water cell above the target without loading chunks.
pub(crate) fn surface_height(world: World<'_>, p: Point) -> Option<f64> {
    let mut pos = crate::flight::cell(p);
    if !world.fluid_id(pos)?.ends_with("water") {
        pos.y -= 1;
    }
    if !world.fluid_id(pos)?.ends_with("water") {
        return None;
    }
    for _ in 0..32 {
        if !world.fluid_id(pos)?.ends_with("water") {
            return Some(f64::from(pos.y));
        }
        pos.y += 1;
    }
    None
}

/// Reposition to either side of a swimmer, keeping the fitted lane above water.
pub(crate) fn surface_lane(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    focus: Point,
    radius: f64,
    height: f64,
    side_sign: f64,
) -> Option<Point> {
    let body = mob.body()?;
    let radial = horizontal(offset(view.position, focus), forward(view.yaw));
    [side_sign, -side_sign].into_iter().find_map(|sign| {
        let preferred = add(
            add(
                add(focus, scale(radial, radius * 0.7)),
                scale(side(radial), sign * radius * 0.7),
            ),
            [0.0, height, 0.0],
        );
        let fitted = fit(world, mob, view, preferred)?;
        (fitted[1] >= focus[1] + 0.75
            && flight_route::motion_clear(
                world,
                mob,
                body,
                view.position,
                offset(fitted, view.position),
            ))
        .then_some(fitted)
    })
}
/// DragonFlightSpace.heightAboveLocalFloor: inspect the actual collision surface,
/// including fractional block shapes. An unloaded column cannot prove clearance.
pub(crate) fn above_floor(world: World<'_>, p: Point, height: f64) -> bool {
    let top = crate::flight::cell(p);
    let bottom = crate::flight::cell(add(p, [0.0, -height, 0.0]));
    (bottom.y..=top.y).all(|y| {
        world
            .collision_shape(moddedmc_api::Pos {
                x: top.x,
                y,
                z: top.z,
            })
            .is_some_and(|shapes| {
                shapes.iter().all(|s| {
                    p[0] - f64::from(top.x) < s.min[0]
                        || p[0] - f64::from(top.x) > s.max[0]
                        || p[2] - f64::from(top.z) < s.min[2]
                        || p[2] - f64::from(top.z) > s.max[2]
                        || p[1] - (f64::from(y) + s.max[1]) > height
                })
            })
    })
}
pub(crate) fn target_airborne(world: World<'_>, id: i32, target: EntityView, height: f64) -> bool {
    let anchor = crate::combat_volitans::water::anchor(world, id);
    let v = movement_view(world, id, target);
    if v.on_ground || anchor.is_some_and(|a| a.wet) || water(world, v.position) {
        return false;
    }
    if anchor.is_some_and(|a| a.id != id) {
        return true;
    }
    let gliding = ENTITIES
        .get()
        .and_then(|e| {
            e.with_entity(world, id, |e| {
                v.kind & moddedmc_api::entities::ENTITY_PLAYER != 0
                    && e.player_fall_flying().unwrap_or(false)
            })
        })
        .unwrap_or(false);
    gliding || above_floor(world, v.position, height)
}
/// Follow the same root-vehicle identity as ground and water pursuit.
pub(crate) fn movement_view(world: World<'_>, id: i32, target: EntityView) -> EntityView {
    crate::combat_volitans::water::anchor(world, id)
        .filter(|a| a.id != id)
        .and_then(|a| {
            ENTITIES
                .get()?
                .with_entity(world, a.id, |e| e.view())
                .flatten()
        })
        .unwrap_or(target)
}
/// DragonAirCombatHelper.canTriggerAiFlightForTarget: check the launch corridor,
/// not just the box at its upper endpoint.
pub(crate) fn takeoff_clear(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 || water(world, view.position);
    !crate::eggs::is_juvenile(mob)
        && crate::taming::order_name(mob) != "stay"
        && crate::roost::sleep_clip(mob.id()).is_none()
        && mob.vehicle().is_none()
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
        && (view.on_ground || wet)
        && (wet
            || mob.body().is_some_and(|body| {
                flight_route::motion_clear(world, mob, body, view.position, [0.0, 3.0, 0.0])
            }))
}
pub(crate) fn target_high(world: World<'_>, view: EntityView, target: EntityView) -> bool {
    !target.on_ground
        && !water(world, target.position)
        && target.position[1] - view.position[1] > 5.0
        && above_floor(world, target.position, 8.0)
}

/// DragonCombatFlightState samples visible target separation every four ticks.
/// Require eight ticks airborne and thirty supported before changing medium.
#[derive(Default)]
pub(crate) struct MediumMemory {
    next: u64,
    air_since: Option<u64>,
    ground_since: Option<u64>,
    airborne: bool,
}
impl MediumMemory {
    pub(crate) fn observe(&mut self, now: u64, separated: bool, visible: bool) -> bool {
        if !visible {
            self.air_since = None;
            self.ground_since = None;
            return self.airborne;
        }
        if now < self.next {
            return self.airborne;
        }
        self.next = now + 4;
        if separated {
            self.ground_since = None;
            let since = *self.air_since.get_or_insert(now);
            self.airborne |= now - since >= 8;
        } else {
            self.air_since = None;
            let since = *self.ground_since.get_or_insert(now);
            if now - since >= 30 {
                self.airborne = false;
            }
        }
        self.airborne
    }

    fn settled(&self, now: u64) -> bool {
        self.ground_since
            .is_some_and(|since| now.saturating_sub(since) >= 30)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tactic {
    #[default]
    Ground,
    Air,
    Land,
}

#[derive(Clone, Copy)]
pub(crate) struct FlightProfile {
    pub firing_range: f64,
    pub approach_radius: f64,
    pub approach_height: f64,
    pub ground_ticks: u64,
    pub air_ticks: u64,
    pub ground_bias: i32,
}
impl FlightProfile {
    pub(crate) const RAEVYX: Self = Self {
        firing_range: 64.0 * 1.1,
        approach_radius: 22.0,
        approach_height: 8.0,
        ground_ticks: 80,
        air_ticks: 100,
        ground_bias: 0,
    };
    pub(crate) const VOLITANS: Self = Self {
        firing_range: 42.0 * 0.9,
        approach_radius: 22.0,
        approach_height: 8.0,
        ground_ticks: 120,
        air_ticks: 100,
        ground_bias: 6,
    };
    pub(crate) fn ignivorus(phase_two: bool) -> Self {
        Self {
            firing_range: 96.0 * 0.65,
            approach_radius: 32.0,
            approach_height: 10.0,
            ground_ticks: if phase_two { 240 } else { 180 },
            air_ticks: 140,
            ground_bias: if phase_two { 22 } else { 12 },
        }
    }
}

/// Movement-only projection of DragonCombatFlightState and DragonTacticalPlannerBehaviour.
/// A committed ability retains the medium; an invalid option is discarded immediately.
#[derive(Default)]
pub(crate) struct TacticalFlight {
    target: Option<i32>,
    medium: MediumMemory,
    aerial: bool,
    medium_since: u64,
    tactic: Tactic,
    tactic_since: u64,
    next_evaluation: u64,
    next_variation: u64,
    air_preference: i32,
    next_opening: u64,
    opening: bool,
    progress: Option<(u64, Point)>,
    landing_progress: Option<(u64, Point)>,
    landing_retry: u64,
    recovery_until: u64,
    maternal_anchor: Option<Point>,
    water_landing: Option<f64>,
}
// An action owns movement before the maternal request; a maternal request
// precedes ordinary combat pursuit, even when the target is not visible.
fn maternal_tactic(locked: bool, protecting: bool, aerial: bool) -> Option<Tactic> {
    if locked || !protecting {
        None
    } else if aerial {
        Some(Tactic::Land)
    } else {
        Some(Tactic::Ground)
    }
}

#[test]
fn maternal_landing_precedes_pursuit_but_not_action_lock() {
    assert_eq!(maternal_tactic(true, true, true), None);
    assert_eq!(maternal_tactic(false, false, true), None);
    assert_eq!(maternal_tactic(false, true, true), Some(Tactic::Land));
    assert_eq!(maternal_tactic(false, true, false), Some(Tactic::Ground));
}

impl TacticalFlight {
    pub(crate) fn target_air(&self) -> bool {
        self.medium.airborne
    }
    pub(crate) fn is_landing(&self) -> bool {
        self.tactic == Tactic::Land
    }

    pub(crate) fn land(
        &self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: Point,
        speed: f64,
    ) {
        if let Some(anchor) = self.maternal_anchor {
            land_at(world, mob, view, anchor, 0.0, speed);
        } else {
            let point = if let Some(separation) = self.water_landing {
                crate::landing::choose_water(world, mob, view, target, separation)
            } else {
                crate::landing::choose_tactical(world, mob, view, target)
            };
            let motion = crate::landing::motion_to(world, mob, view, point, speed);
            apply_landing_motion(mob, view, motion);
        }
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub(crate) fn plan(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        id: i32,
        target: EntityView,
        visible: bool,
        locked: bool,
        ranged: bool,
        prey: bool,
        surface: bool,
        profile: FlightProfile,
    ) -> Tactic {
        let now = moddedmc_api::tick_count();
        let aerial = !view.on_ground
            && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER == 0
            && !water(world, view.position);
        if self.target != Some(id) {
            crate::landing::forget(mob.id());
            *self = Self {
                target: Some(id),
                aerial,
                medium_since: now,
                tactic: if aerial { Tactic::Air } else { Tactic::Ground },
                tactic_since: now,
                ..Self::default()
            };
        }
        if self.aerial != aerial {
            if !aerial && self.tactic == Tactic::Land {
                self.recovery_until = now + 8;
                crate::landing::forget(mob.id());
                flight_route::forget(mob.id());
                self.tactic = Tactic::Ground;
                self.tactic_since = now;
            }
            self.aerial = aerial;
            self.medium_since = now;
        }
        let anchor = crate::combat_volitans::water::anchor(world, id);
        let target = movement_view(world, id, target);
        let target_wet = anchor.is_some_and(|a| a.wet) || water(world, target.position);
        if !target_wet && self.water_landing.take().is_some() {
            crate::landing::forget(mob.id());
        }
        let separation = offset(target.position, view.position);
        let distance = length(separation);
        let separated = visible
            && !target.on_ground
            && !anchor.is_some_and(|a| a.wet)
            && !water(world, target.position)
            && (separation[1] > 4.5 || above_floor(world, target.position, 2.5));
        let target_air = self.medium.observe(now, separated, visible);
        let protecting = crate::family::protecting(mob.id());
        if let Some(tactic) = maternal_tactic(locked, protecting, aerial) {
            if aerial {
                if self.maternal_anchor.is_none() && self.tactic != Tactic::Land {
                    crate::landing::forget(mob.id());
                    self.maternal_anchor = Some(view.position);
                }
            } else {
                self.maternal_anchor = None;
            }
            if self.tactic != tactic {
                self.tactic = tactic;
                self.tactic_since = now;
                flight_route::forget(mob.id());
            }
            return tactic;
        }
        if !protecting {
            self.maternal_anchor = None;
        }
        if !visible || locked {
            return if aerial { Tactic::Air } else { Tactic::Ground };
        }
        let failed = if !aerial && distance >= 8.0 {
            let progress = self.progress.get_or_insert((now, view.position));
            if length(offset(view.position, progress.1)) >= 0.08 {
                *progress = (now, view.position);
            }
            now.saturating_sub(progress.0) >= 60
        } else {
            self.progress = None;
            false
        };
        let needs = target_air
            || failed
            || separation[1] >= 4.5 && separation[0].hypot(separation[2]) <= 12.0;
        if now >= self.next_variation {
            self.next_variation = now + 80;
            self.air_preference = crate::ai::random(17) as i32 - 8;
        }
        let since = now.saturating_sub(self.medium_since);
        let escape = if target_air {
            separation
        } else {
            [separation[0], 0.0, separation[2]]
        };
        let escaping = length(escape) >= 18.0 && dot(target.motion, unit(escape)) > 0.10;
        let can_launch = !aerial && now >= self.recovery_until && takeoff_clear(world, mob, view);
        let mut scores = [None; 3];
        if !aerial {
            if !can_launch || !needs && !surface {
                scores[0] = Some(75 + profile.ground_bias + if distance <= 14.0 { 15 } else { 0 });
            }
            if can_launch && (needs || surface) {
                scores[1] = Some(140);
            } else if can_launch
                && since >= profile.ground_ticks
                && !prey
                && (12.0..=profile.firing_range).contains(&distance)
            {
                if now >= self.next_opening {
                    self.next_opening = now + 20;
                    let radial = horizontal(scale(separation, -1.0), [1.0, 0.0, 0.0]);
                    let lift = add(view.position, [0.0, profile.approach_height, 0.0]);
                    self.opening = mob.body().is_some_and(|body| {
                        let up = offset(lift, view.position);
                        flight_route::motion_clear(world, mob, body, view.position, up)
                            && [-1.0, 1.0].into_iter().any(|sign| {
                                let candidate = add(
                                    add(
                                        add(
                                            target.position,
                                            scale(radial, profile.approach_radius * 0.7),
                                        ),
                                        scale(side(radial), sign * profile.approach_radius * 0.7),
                                    ),
                                    [0.0, profile.approach_height, 0.0],
                                );
                                let lifted_body = moddedmc_api::entities::EntityBody {
                                    min: add(body.min, up),
                                    max: add(body.max, up),
                                    ..body
                                };
                                fit(world, mob, view, candidate).is_some_and(|fitted| {
                                    flight_route::motion_clear(
                                        world,
                                        mob,
                                        lifted_body,
                                        lift,
                                        offset(fitted, lift),
                                    )
                                })
                            })
                    });
                }
                if self.opening {
                    scores[1] = Some(
                        62 + self.air_preference
                            + if ranged { 35 } else { 0 }
                            + if distance >= 24.0 { 12 } else { 0 }
                            + if escaping { 25 } else { 0 },
                    );
                }
            }
        } else {
            scores[1] = Some(if needs {
                140
            } else {
                80 + if ranged { 25 } else { 0 } + if escaping { 25 } else { 0 }
            });
            if self.is_landing() {
                let progress = self.landing_progress.get_or_insert((now, view.position));
                if length_squared(offset(view.position, progress.1)) >= 0.25 {
                    *progress = (now, view.position);
                }
                if now.saturating_sub(progress.0) > 40 {
                    self.landing_retry = now + crate::landing::FAILURE_RETRY_TICKS;
                    self.landing_progress = None;
                    crate::landing::forget(mob.id());
                }
            }
            let water_entry = target_wet
                && crate::MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans");
            if water_entry && now >= self.landing_retry {
                let width = mob.body().map_or(0.0, |b| b.max[0] - b.min[0]);
                let target_width = anchor.map_or(0.6, |a| a.width);
                let separation = ((width + target_width) * 0.5 + 2.0).max(5.0);
                self.water_landing = Some(separation);
                if crate::landing::choose_water(world, mob, view, target.position, separation)
                    .is_some()
                {
                    scores[2] = Some(140);
                }
            } else if !needs
                && !surface
                && !target_wet
                && self.medium.settled(now)
                && since >= profile.air_ticks
                && now >= self.landing_retry
            {
                self.water_landing = None;
                if crate::landing::choose_tactical(world, mob, view, target.position).is_some() {
                    scores[2] = Some(
                        82 + profile.ground_bias - self.air_preference
                            + if ranged { 0 } else { 25 }
                            + if distance < 18.0 { 12 } else { 0 }
                            + if since > profile.air_ticks * 3 { 30 } else { 0 },
                    );
                }
            }
        }
        let current = self.tactic as usize;
        let best = (0..3)
            .filter(|&i| scores[i].is_some())
            .max_by_key(|&i| (scores[i], i))
            .unwrap_or(current);
        let age = now.saturating_sub(self.tactic_since);
        let (min, max) = if self.tactic == Tactic::Ground {
            (60, 200)
        } else {
            (80, 240)
        };
        if scores[current].is_none()
            || now >= self.next_evaluation
                && (age >= max
                    || age >= min && scores[best].unwrap_or(0) >= scores[current].unwrap_or(0) + 15)
        {
            if best != current {
                self.tactic = [Tactic::Ground, Tactic::Air, Tactic::Land][best];
                self.landing_progress = None;
                flight_route::forget(mob.id());
            }
            self.tactic_since = now;
        }
        if now >= self.next_evaluation {
            self.next_evaluation = now + 10;
        }
        self.tactic
    }
}

pub(crate) fn land(world: World<'_>, mob: Entity<'_>, view: EntityView, target: Point, speed: f64) {
    let separation = mob
        .body()
        .map_or(5.0, |b| ((b.max[0] - b.min[0]) * 0.5 + 3.0).max(5.0));
    land_at(world, mob, view, target, separation, speed);
}

pub(crate) fn land_at(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    target: Point,
    separation: f64,
    speed: f64,
) {
    let motion = crate::landing::motion(world, mob, view, target, separation, speed);
    apply_landing_motion(mob, view, motion);
}

fn apply_landing_motion(mob: Entity<'_>, view: EntityView, motion: Point) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    update_pitch(mob, view, motion, false);
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

/// FlightMotionPolicy and AsyncFlightMovementExecutor: braking, turn speed,
/// horizontal/vertical interpolation, and bounded acceleration.
#[allow(clippy::too_many_arguments)]
fn flight_velocity(
    current: Point,
    delta: Point,
    steering: Point,
    speed: f64,
    arrival: Option<(f64, f64)>,
    pass_through: bool,
    takeoff: bool,
    diving: bool,
) -> Point {
    let distance = length(delta);
    if distance < 0.1 {
        return scale(current, 0.85);
    }
    let direction = unit(delta);
    let mut speed = if takeoff { speed.min(1.0) } else { speed };
    if !pass_through && let Some((remaining, tolerance)) = arrival {
        // AsyncFlightMovementExecutor.java:63-66; FlightMotionPolicy.java:33-37.
        speed = speed.min(((speed * 0.3).powi(2) + 0.24 * (remaining - tolerance).max(0.0)).sqrt());
    }
    if diving && !takeoff {
        speed *= 1.0 + 0.8 * (-direction[1] / 55_f64.to_radians().sin()).clamp(0.0, 1.0);
    }
    let vertical_speed = speed;
    let h = current[0].hypot(current[2]);
    let dh = direction[0].hypot(direction[2]);
    if h > 0.1 && dh > 0.1 {
        let alignment = dot(
            horizontal(current, [0.0; 3]),
            horizontal(direction, [0.0; 3]),
        );
        speed *= ((alignment + 1.0) * 0.5).clamp(0.35, 1.0);
        if alignment < 0.7 {
            speed = speed.min((delta[0].hypot(delta[2]) * 0.08).max(0.12));
        }
    }
    let desired_vertical = if delta[1].abs() < 0.1 {
        0.0
    } else {
        direction[1]
    };
    let mut target = [
        steering[0] * speed,
        desired_vertical * vertical_speed,
        steering[2] * speed,
    ];
    if takeoff {
        target[1] = target[1]
            .min((0.24 * (delta[1] - 0.75).max(0.0)).sqrt())
            .clamp(0.12, 0.8);
    }
    let mut desired = std::array::from_fn(|i| {
        current[i]
            + (target[i] - current[i])
                * if i == 1 {
                    if diving { 0.35 } else { 0.10 }
                } else {
                    0.18
                }
    });
    if !takeoff {
        let horizontal_speed = h + (target[0].hypot(target[2]) - h) * 0.18;
        let heading = horizontal(steering, [0.0; 3]);
        desired[0] = heading[0] * horizontal_speed;
        desired[2] = heading[2] * horizontal_speed;
    }
    let acceleration = if !pass_through || takeoff {
        0.12
    } else {
        (speed * 0.10).clamp(0.12, 0.36)
    };
    let change = offset(desired, current);
    if diving && !takeoff {
        let horizontal_change = change[0].hypot(change[2]);
        if horizontal_change > acceleration {
            desired[0] = current[0] + change[0] * acceleration / horizontal_change;
            desired[2] = current[2] + change[2] * acceleration / horizontal_change;
        }
        desired[1] = current[1] + change[1].clamp(-0.35, 0.35);
    } else if length(change) > acceleration {
        desired = add(current, scale(unit(change), acceleration));
    }
    if takeoff && current[1] > 0.0 {
        desired[1] = desired[1].max(current[1].min(0.12));
    }
    if !takeoff && desired_vertical.abs() <= 0.1 && desired[1].abs() < 0.04 {
        desired[1] = 0.0;
    }
    desired
}

/// DragonFlightSteering.turnToward: turn the velocity heading, not just the model.
fn turn_direction(direction: Point, motion: Point, yaw: f32, width: f64) -> Point {
    let horizontal = direction[0].hypot(direction[2]);
    if horizontal < 1.0e-4 {
        return direction;
    }
    let wanted = (-direction[0]).atan2(direction[2]).to_degrees() as f32;
    let current = if motion[0].hypot(motion[2]) > 0.1 {
        (-motion[0]).atan2(motion[2]).to_degrees() as f32
    } else {
        yaw
    };
    let agility = (2.0 / width.max(1.0).sqrt()).clamp(0.6, 1.25);
    let limit = (9.0 * agility / length(motion).max(1.0)).clamp(2.0, 10.0) as f32;
    let heading = forward(current + super::wrap(wanted - current).clamp(-limit, limit));
    [
        heading[0] * horizontal,
        direction[1],
        heading[2] * horizontal,
    ]
}

// DragonFlightRequest.java:51-53; AsyncFlightController.java:362-366.
fn arrival_distance(width: f64, tolerance: f64) -> f64 {
    if tolerance > 0.0 {
        tolerance
    } else {
        1.5 * (width * 2.0).sqrt().max(1.0)
    }
}

fn reached_flight_target(at: Point, target: Point, tolerance: f64) -> bool {
    length_squared(offset(target, at)) <= tolerance * tolerance
}

/// Shared executor for idle, combat and landing approach. Only an explicit dive
/// request gets the released overdrive; an ordinary descent keeps cruise thrust.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_motion(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    dest: Point,
    speed: f64,
    brake: bool,
    diving: bool,
    arrival_tolerance: f64,
    purpose: AirPurpose,
) -> (Point, bool) {
    let Some(body) = mob.body() else {
        return ([0.0; 3], false);
    };
    let width = body.max[0] - body.min[0];
    let tolerance = arrival_distance(width, arrival_tolerance);
    let clear = |motion| flight_route::motion_clear(world, mob, body, view.position, motion);
    // AsyncFlightController.java:55-58,97-101,260-289. Arrival clears
    // pathing without changing velocity; later idle ticks apply friction.
    use flight_route::AirCommand;
    match flight_route::request_air(
        world,
        mob.id(),
        view.position,
        dest,
        purpose,
        reached_flight_target(view.position, dest, tolerance),
    ) {
        AirCommand::Failed => return ([0.0; 3], false),
        command @ (AirCommand::Arrived | AirCommand::Settling) => {
            let motion = arrival_motion(view.motion, command);
            return (if clear(motion) { motion } else { [0.0; 3] }, true);
        }
        AirCommand::Move => {}
    }
    let waypoint = flight_route::air_waypoint(world, mob, view.position, dest, tolerance);
    if flight_route::exhausted(mob.id(), dest) {
        return ([0.0; 3], false);
    }
    let taking_off = view.on_ground;
    let diving = diving && !taking_off;
    let waypoint = flight_route::guide_descent(
        world, mob, body, view, waypoint, dest, taking_off, diving, speed,
    );
    let final_leg = length(offset(waypoint, dest)) < 0.1;
    let delta = offset(waypoint, view.position);
    let direction = unit(delta);
    // Match the released controller's bounded lookahead, including while the
    // async search is pending. Do not fly blindly into an unconfirmed corridor.
    let lookahead = (6.0 + length(view.motion) * 8.0).clamp(6.0, 24.0);
    let direct = scale(
        direction,
        (length(delta) - if final_leg { tolerance } else { 0.0 })
            .max(0.0)
            .min(lookahead),
    );
    let direct_clear = length_squared(direct) < 1.0e-6 || clear(direct);
    let desired = if !direct_clear {
        scale(view.motion, 0.85)
    } else {
        let mut steering = direction;
        if !taking_off {
            let turned = turn_direction(direction, view.motion, view.yaw, width);
            if clear(scale(turned, (length(view.motion) * 4.0).max(2.0))) {
                steering = turned;
            }
        }
        flight_velocity(
            view.motion,
            delta,
            steering,
            speed,
            brake.then_some((length(offset(dest, view.position)), tolerance)),
            !brake,
            taking_off,
            diving,
        )
    };
    // DragonFlightSteering.checkedVelocity tries shorter movements before stopping.
    for factor in [1.0, 0.5, 0.25] {
        let motion = scale(desired, factor);
        if clear(motion) {
            if !direct_clear {
                flight_route::blocked(mob.id());
            }
            return (motion, direct_clear);
        }
    }
    flight_route::blocked(mob.id());
    ([0.0; 3], false)
}

fn arrival_motion(motion: Point, command: flight_route::AirCommand) -> Point {
    match command {
        flight_route::AirCommand::Arrived => motion,
        flight_route::AirCommand::Settling if length_squared(motion) > 1.0e-4 => {
            scale(motion, 0.85)
        }
        _ => [0.0; 3],
    }
}

/// Java getFlightSpeed reads the current attribute, including hunger effects.
pub(crate) fn flight_speed(mob: Entity<'_>, species: &str, fallback: f64) -> f64 {
    let base = mob
        .attribute_value("minecraft:flying_speed")
        .unwrap_or(fallback);
    if matches!(species, "raevyx" | "volitans") {
        base * crate::dragon_config::wild_flight_multiplier(species, mob)
    } else {
        base
    }
}

/// Match the executor's gradual native pitch, including the dive rate.
pub(crate) fn update_pitch(mob: Entity<'_>, view: EntityView, motion: Point, diving: bool) {
    if length_squared(motion) < 1.0e-4 {
        return;
    }
    let target = -motion[1].atan2(motion[0].hypot(motion[2])).to_degrees() as f32;
    let diff = super::wrap(target - view.pitch);
    if diff.abs() >= 3.5 {
        let step = if diving { 7.0 } else { 2.5 };
        mob.set_pitch(view.pitch + diff.clamp(-step, step));
    }
}
pub(crate) fn fit(world: World<'_>, mob: Entity<'_>, view: EntityView, p: Point) -> Option<Point> {
    let body = mob.body()?;
    [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0]
        .into_iter()
        .map(|dy| add(p, [0.0, dy, 0.0]))
        .find(|&dest| {
            flight_route::box_clear(world, mob, body, view.position, offset(dest, view.position))
        })
}
pub(crate) fn hold(mob: Entity<'_>) {
    flight_route::forget(mob.id());
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
}
pub(crate) fn stop(mob: Entity<'_>) {
    flight_route::forget(mob.id());
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, false);
    }
}
/// Execute a bounded flight request through the route search.
pub(crate) fn steer(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    dest: Point,
    aim: Point,
    speed: f64,
    turn: f32,
) -> bool {
    steer_request(world, mob, view, dest, aim, speed, turn, true)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn steer_request(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    dest: Point,
    aim: Point,
    speed: f64,
    turn: f32,
    brake: bool,
) -> bool {
    steer_flight(
        world,
        mob,
        view,
        dest,
        Some(aim),
        speed,
        turn,
        brake,
        false,
        0.0,
        AirPurpose::Track,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn steer_flight(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    dest: Point,
    aim: Option<Point>,
    speed: f64,
    turn: f32,
    brake: bool,
    diving: bool,
    arrival_tolerance: f64,
    purpose: AirPurpose,
) -> bool {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    let (motion, clear) = route_motion(
        world,
        mob,
        view,
        dest,
        speed,
        brake,
        diving,
        arrival_tolerance,
        purpose,
    );
    let heading = horizontal(
        aim.map_or(motion, |p| offset(p, view.position)),
        forward(view.body_yaw),
    );
    let yaw = (-heading[0]).atan2(heading[2]).to_degrees() as f32;
    let turn = turn.min(12.0);
    let yaw = view.body_yaw + super::wrap(yaw - view.body_yaw).clamp(-turn, turn);
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..Default::default()
    });
    // Active combat aim owns pitch; otherwise use actual velocity. Never write
    // pitch twice in a tick (the latter write previously erased combat aim).
    update_pitch(
        mob,
        view,
        aim.map_or(motion, |p| offset(p, view.position)),
        diving && !view.on_ground,
    );
    clear
}

/// Braking melee approach: keep the requested horizontal offset from the target.
pub(crate) fn melee(view: EntityView, at: Point) -> Point {
    add(
        at,
        scale(
            horizontal(offset(view.position, at), forward(view.body_yaw)),
            3.5,
        ),
    )
}
/// Java generic ground/air preference scores for a visible dry target.
/// The current route gets a 10-point bonus, and failed ground routes favor flight.
pub(crate) fn prefers_air(
    aerial: bool,
    target_air: bool,
    distance: f64,
    ground_failed: bool,
) -> bool {
    let ground = if target_air || ground_failed {
        0
    } else {
        55 + if !aerial { 15 } else { 0 } + if distance <= 16.0 { 10 } else { 0 }
    };
    let air = 50
        + if target_air { 30 } else { 0 }
        + if ground_failed { 35 } else { 0 }
        + if aerial { 10 } else { 0 }
        + if distance >= 16.0 { 10 } else { 0 };
    air > ground
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_arrival_uses_requested_endpoint_and_explicit_tolerance() {
        // DragonFlightRequest.java:51-53; AsyncFlightController.java:97-101,362-366.
        let at = [0.0; 3];
        assert_eq!(arrival_distance(0.25, 0.0), 1.5);
        assert_eq!(arrival_distance(8.0, 0.0), 6.0);
        assert_eq!(arrival_distance(8.0, 3.0), 3.0);
        assert!(reached_flight_target(at, [0.0, 3.0, 0.0], 3.0));
        assert!(!reached_flight_target(at, [0.0, 3.01, 0.0], 3.0));
        assert!(!reached_flight_target(at, [2.0, 2.0, 2.0], 3.0));
        assert!(reached_flight_target(at, [4.0, 0.0, 0.0], 6.0));
    }

    #[test]
    fn arrival_preserves_velocity_until_the_next_idle_tick() {
        // AsyncFlightController.java:55-58,260-289;
        // AsyncFlightMovementExecutor.java:188-208.
        use flight_route::AirCommand;
        assert_eq!(
            arrival_motion([1.0, 0.0, 0.0], AirCommand::Arrived),
            [1.0, 0.0, 0.0]
        );
        assert_eq!(
            arrival_motion([1.0, 0.0, 0.0], AirCommand::Settling),
            [0.85, 0.0, 0.0]
        );
        assert_eq!(
            arrival_motion([0.001, 0.0, 0.0], AirCommand::Settling),
            [0.0; 3]
        );
    }

    #[test]
    fn confirmation_requires_sustained_observation() {
        let mut m = MediumMemory::default();
        assert!(!m.observe(0, true, true));
        assert!(!m.observe(4, true, true));
        assert!(m.observe(8, true, true));
        assert!(m.observe(12, false, true));
        assert!(m.observe(40, false, true));
        assert!(!m.observe(44, false, true));
    }

    #[test]
    fn flight_velocity_limits_acceleration_and_brakes() {
        let initial = flight_velocity(
            [0.0; 3],
            [100.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            5.0,
            Some((100.0, 1.5)),
            false,
            false,
            false,
        );
        assert!((length(initial) - 0.12).abs() < 1e-9);
        let braking = flight_velocity(
            [0.5, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            5.0,
            Some((0.01, 1.5)),
            false,
            false,
            false,
        );
        assert!(length(braking) < 0.5);
        let launch = flight_velocity(
            [0.0; 3],
            [0.0, 8.0, 0.0],
            [0.0, 1.0, 0.0],
            5.0,
            Some((8.0, 1.5)),
            false,
            true,
            false,
        );
        assert!(launch[1] > 0.0 && launch[1] <= 0.12);
    }

    #[test]
    fn braking_uses_final_destination_not_lookahead() {
        // AsyncFlightMovementExecutor.java:63-66; FlightMotionPolicy.java:33-37.
        let motion = |remaining, pass_through| {
            flight_velocity(
                [1.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                2.0,
                Some((remaining, 1.5)),
                pass_through,
                false,
                false,
            )[0]
        };
        assert!(motion(2.0, false) < 1.0);
        assert!(motion(100.0, false) > 1.0);
        assert!(motion(2.0, true) > 1.0);
    }

    #[test]
    fn vertical_target_deadzone_clears_residual_climb() {
        let delta = [0.11, 0.09, 0.0];
        let motion = flight_velocity(
            [0.0, 0.03, 0.0],
            delta,
            unit(delta),
            0.2,
            None,
            false,
            false,
            false,
        );
        assert_eq!(motion[1], 0.0);
        let delta = [0.11, 0.11, 0.0];
        let motion = flight_velocity(
            [0.0, 0.03, 0.0],
            delta,
            unit(delta),
            0.2,
            None,
            false,
            false,
            false,
        );
        assert!(motion[1] > 0.0);
    }

    #[test]
    fn steering_turn_is_limited_by_speed_and_body_width() {
        let d = [1.0, 0.0, 0.0];
        let slow = turn_direction(d, [0.0, 0.0, 0.5], 0.0, 1.0);
        let fast = turn_direction(d, [0.0, 0.0, 3.0], 0.0, 9.0);
        assert!((slow[0] - 10_f64.to_radians().sin()).abs() < 1e-6);
        assert!((fast[0] - 2_f64.to_radians().sin()).abs() < 1e-6);
        assert!(fast[2] > slow[2]);
    }
}
