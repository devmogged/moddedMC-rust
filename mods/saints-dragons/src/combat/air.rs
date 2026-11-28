//! Shared flight request steering and target prediction for aerial combat.
use crate::{
    MOB_AI, MOBS,
    flight::{add, clear_body, length_squared, offset},
    flight_route,
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
};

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
pub(crate) fn dive(view: EntityView, target: Point) -> bool {
    view.position[1] - target[1] >= 7.0
        && (view.position[0] - target[0]).hypot(view.position[2] - target[2]) <= 42.0
}
pub(crate) fn water(world: World<'_>, p: Point) -> bool {
    world
        .fluid_id(crate::flight::cell(p))
        .is_some_and(|f| f.ends_with("water"))
}
pub(crate) fn fit(world: World<'_>, mob: Entity<'_>, view: EntityView, p: Point) -> Option<Point> {
    let body = mob.body()?;
    [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0]
        .into_iter()
        .map(|dy| add(p, [0.0, dy, 0.0]))
        .find(|&dest| clear_body(world, body, offset(dest, view.position)))
}
pub(crate) fn hold(mob: Entity<'_>) {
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
/// Convert a Java flight speed multiplier to the mod's direct motion controller.
/// shortcut: the native Java acceleration/arrival signals are not exposed.
pub(crate) fn steer(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    dest: Point,
    aim: Point,
    speed: f64,
    turn: f32,
) -> bool {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    let Some(body) = mob.body() else { return false };
    let waypoint = flight_route::waypoint(world, mob, view.position, dest, false);
    let d = offset(waypoint, view.position);
    let desired = scale(unit(d), length(d).min(speed));
    let clear = clear_body(world, body, desired);
    if !clear {
        flight_route::blocked(mob.id());
    }
    let heading = horizontal(offset(aim, view.position), forward(view.body_yaw));
    let yaw = (-heading[0]).atan2(heading[2]).to_degrees() as f32;
    let yaw = view.body_yaw + super::wrap(yaw - view.body_yaw).clamp(-turn, turn);
    let direction = offset(aim, view.position);
    let pitch = -direction[1].atan2(direction[0].hypot(direction[2])).to_degrees() as f32;
    let pitch_delta = super::wrap(pitch - view.pitch);
    if pitch_delta.abs() >= 3.5 {
        let step = if dive(view, dest) { 7.0 } else { 2.5 };
        mob.set_pitch(view.pitch + pitch_delta.clamp(-step, step));
    }
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion: if clear { desired } else { [0.0; 3] },
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..Default::default()
    });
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
