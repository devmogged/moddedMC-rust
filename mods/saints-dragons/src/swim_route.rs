//! Shared water chase and emergency escape, using the bounded route planner.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::World,
    entities::{
        Entity, EntityBody, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION,
        SET_YAW,
    },
    mob_ai::goal_phase,
    tick_count,
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    flight::{add, cell, clear_body, length_squared, offset},
};

type Point = [f64; 3];
pub const ESCAPE: u64 = 640;
pub const SWIM_IDLE: u64 = 641;
pub const ENTER_WATER: u64 = 646;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SwimParent {
    id: i32,
    uuid: [u8; 16],
}

#[derive(Default)]
struct Course {
    entry: crate::combat_volitans::water::Entry,
    touched: u64,
    velocity: Option<Point>,
    pitch: Option<f64>,
    shore: Option<(Point, Point)>,
    origin: Option<Pos>,
    column: usize,
    exit: Option<(u64, u8, Point)>,
    started: u64,
    roam: Option<Point>,
    following: bool,
    parent_follow: Option<SwimParent>,
    breach: Option<(Point, u64)>,
    preference_failed: bool,
}

impl Course {
    /// DragonSwimFollowBehaviour.java:71-92,162-185: use the stop
    /// distance only while following; a stopped follow must start again.
    fn update_follow(
        &mut self,
        distance: Option<f64>,
        volitans: bool,
        baby: bool,
        mounted: bool,
    ) -> bool {
        let (start, stop): (f64, f64) = if baby {
            (10.0, 8.0)
        } else if volitans {
            (20.0, 8.0)
        } else {
            (20.0, 16.0)
        };
        let threshold = if self.following {
            stop
        } else if mounted {
            start.min(12.0)
        } else {
            start
        };
        self.following = distance.is_some_and(|d| d > threshold * threshold);
        self.following
    }

    /// DragonSwimFollowBehaviour: wild juveniles retain the selected adult
    /// only while actively following, with distinct start and stop distances.
    fn update_parent_follow(
        &mut self,
        at: Point,
        find: impl FnOnce() -> Option<SwimParent>,
        live_target: impl FnOnce(SwimParent) -> Option<Point>,
    ) -> Option<Point> {
        let previous = self.parent_follow.take();
        let parent = previous.or_else(find)?;
        let target = live_target(parent)?;
        let distance = length_squared(offset(target, at));
        let threshold = if previous.is_some() { 6.0 } else { 8.0 };
        if !distance.is_finite() || distance <= threshold * threshold {
            return None;
        }
        self.parent_follow = Some(parent);
        Some(target)
    }

    // A completed wander ends before another one can start. Failed initial
    // searches must pass the release's 1-in-30 start roll again.
    fn refresh_wander(&mut self, now: u64, position: Point, start: impl FnOnce() -> bool) -> bool {
        if self
            .roam
            .is_some_and(|p| length_squared(offset(p, position)) <= 4.0)
        {
            self.roam = None;
        }
        let refresh = if self.roam.is_none() {
            start()
        } else {
            now.saturating_sub(self.started) > 100
        };
        if refresh {
            self.started = now;
        }
        refresh
    }
}
static COURSES: LazyLock<Mutex<HashMap<i32, Course>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn take(mob: Entity<'_>) -> Course {
    let now = tick_count();
    let mut courses = COURSES.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_multiple_of(100) {
        courses.retain(|_, c| now.saturating_sub(c.touched) <= 100);
    }
    let mut course = courses.remove(&mob.id()).unwrap_or_default();
    if now.saturating_sub(course.touched) > 2 {
        course = Course::default();
    }
    course.touched = now;
    course
}
fn put(mob: Entity<'_>, course: Course) {
    COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(mob.id(), course);
}
pub fn forget(id: i32) {
    COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    crate::flight_route::forget(id);
}

pub fn wet(world: World<'_>, p: Point) -> bool {
    world
        .fluid_id(cell(p))
        .is_some_and(|f| f.ends_with("water"))
}

fn clear(world: World<'_>, p: Pos) -> bool {
    world.collision_shape(p).is_some_and(|s| s.is_empty())
}

fn standable(world: World<'_>, p: Pos) -> bool {
    let above = Pos { y: p.y + 1, ..p };
    let below = Pos { y: p.y - 1, ..p };
    !wet(world, center(p))
        && !wet(world, center(above))
        && clear(world, p)
        && clear(world, above)
        && world.collision_shape(below).is_some_and(|s| !s.is_empty())
}
fn center(p: Pos) -> Point {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

/// Java checks radius 0..24, then randomized columns. Advance a bounded number per tick.
fn ring_column(index: usize) -> Option<(i32, i32)> {
    if index == 0 {
        return Some((0, 0));
    }
    let mut i = index - 1;
    for r in 1..=24i32 {
        let n = (8 * r) as usize;
        if i >= n {
            i -= n;
            continue;
        }
        let horizontal = (2 * (2 * r + 1)) as usize;
        if i < horizontal {
            return Some((
                -r + (i / 2) as i32,
                if i.is_multiple_of(2) { -r } else { r },
            ));
        }
        i -= horizontal;
        return Some((
            if i.is_multiple_of(2) { -r } else { r },
            -r + 1 + (i / 2) as i32,
        ));
    }
    None
}

fn shore_column(
    world: World<'_>,
    mob: Entity<'_>,
    body: EntityBody,
    at: Point,
    origin: Pos,
    dx: i32,
    dz: i32,
) -> Option<(Point, Point)> {
    for y in (origin.y - 8..=origin.y + 8).rev() {
        let land = Pos {
            x: origin.x + dx,
            y,
            z: origin.z + dz,
        };
        if !standable(world, land) {
            continue;
        }
        for (x, z) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
            for dy in (-2..=1).rev() {
                let p = Pos {
                    x: land.x + x,
                    y: y + dy,
                    z: land.z + z,
                };
                if wet(world, center(p)) && clear(world, p) {
                    let extent = (body.max[0] - body.min[0]).max(body.max[2] - body.min[2]) * 0.5;
                    let inset = (extent - 0.5).max(0.0) + 0.1;
                    let water_point = add(center(p), [x as f64 * inset, 0.0, z as f64 * inset]);
                    let mut land_point =
                        add(center(land), [-x as f64 * inset, 0.0, -z as f64 * inset]);
                    land_point[1] -= 0.5;
                    let fits = |point| {
                        let shift = offset(point, at);
                        mob.collision_box_clear(point, add(body.min, shift), add(body.max, shift))
                            .unwrap_or_else(|| clear_body(world, body, shift))
                    };
                    if wet(world, water_point) && fits(water_point) && fits(land_point) {
                        return Some((water_point, land_point));
                    }
                }
            }
        }
    }
    None
}

fn find_shore(world: World<'_>, mob: Entity<'_>, v: EntityView, c: &mut Course, origin: Pos) {
    if c.shore.is_some() {
        return;
    }
    let Some(body) = mob.body() else { return };
    let base = *c.origin.get_or_insert(origin);
    for _ in 0..4 {
        let Some((dx, dz)) = ring_column(c.column) else {
            c.origin = None;
            c.column = 0;
            break;
        };
        c.column += 1;
        if let Some(shore) = shore_column(world, mob, body, v.position, base, dx, dz) {
            c.shore = Some(shore);
            break;
        }
    }
}

/// Java submits the smoothed velocity to ordinary entity collision. Our
/// whole-box preflight must not cancel the tangent when the leading edge of
/// a wide swimmer touches a wall. Keep only components that still fit in
/// water, in vanilla collision order: Y, then the larger horizontal axis.
fn swim_step(wanted: Point, mut clear: impl FnMut(Point) -> bool) -> Point {
    if clear(wanted) {
        return wanted;
    }
    let axes = if wanted[0].abs() < wanted[2].abs() {
        [1, 2, 0]
    } else {
        [1, 0, 2]
    };
    let mut result = [0.0; 3];
    for axis in axes {
        if wanted[axis] == 0.0 {
            continue;
        }
        let mut candidate = result;
        candidate[axis] = wanted[axis];
        if clear(candidate) {
            result = candidate;
        }
    }
    result
}

/// GenericSwimSteeringController: 8 degree yaw, 0.45 pitch factor, 0.28/0.22 lerps.
fn steer(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    c: &mut Course,
    target: Point,
    speed: f64,
    turn: f64,
) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    // The planner sweeps the body from its feet anchor. Steering from a
    // raised origin instead aims into the floor on low, level routes.
    let delta = offset(target, v.position);
    let horizontal = delta[0].hypot(delta[2]);
    let target_yaw = delta[2].atan2(delta[0]).to_degrees() - 90.0;
    let yaw_delta = (target_yaw - f64::from(v.yaw) + 180.0).rem_euclid(360.0) - 180.0;
    let yaw = f64::from(v.yaw) + yaw_delta.clamp(-turn, turn);
    let old_pitch = c.pitch.unwrap_or(f64::from(v.pitch));
    let target_pitch = -delta[1].atan2(horizontal).to_degrees().clamp(-85.0, 85.0);
    let pitch_step = (turn * 0.45).max(1.0);
    let pitch = old_pitch + (target_pitch - old_pitch).clamp(-pitch_step, pitch_step);
    c.pitch = Some(pitch);
    mob.set_pitch(pitch as f32);
    let aligned = speed * (0.18 + ((yaw_delta.to_radians().cos() + 1.0) * 0.5) * 0.82);
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    let desired = [
        -sin_yaw * cos_pitch * aligned,
        -sin_pitch * aligned,
        cos_yaw * cos_pitch * aligned,
    ];
    let old = c.velocity.unwrap_or(v.motion);
    let step =
        std::array::from_fn(|i| old[i] + (desired[i] - old[i]) * if i == 1 { 0.22 } else { 0.28 });
    let step = swim_step(step, |delta| {
        mob.can_move_by(delta) && wet(world, add(v.position, delta))
    });
    c.velocity = Some(step);
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion: step,
        yaw: yaw as f32,
        body_yaw: yaw as f32,
        head_yaw: yaw as f32,
        ..Default::default()
    });
}

fn swim(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    c: &mut Course,
    target: Point,
    speed: f64,
    turn: f64,
) {
    let next = crate::flight_route::swim_waypoint(world, mob, v.position, target);
    if length_squared(offset(next, v.position)) < 0.04 {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        let motion = v.motion.map(|x| x * 0.5);
        c.velocity = Some(motion);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
    } else {
        steer(world, mob, v, c, next, speed, turn);
    }
}

/// DragonSwimFollowBehaviour.java:106-113: species swim speed times the
/// follow modifier, with a catch-up boost beyond fifteen blocks.
fn follow_swim_speed(volitans: bool, base_speed: f64, distance_squared: f64) -> f64 {
    let modifier = if volitans { 0.24 } else { 0.25 };
    base_speed * modifier * if distance_squared > 225.0 { 1.5 } else { 1.0 }
}

/// VolitansUnderwaterBreedBehaviour uses an ordinary water waypoint, not
/// the combat chase's distance boost or its handoff to shore.
pub(crate) fn volitans_courtship(world: World<'_>, mob: Entity<'_>, target: Point) {
    let Some(view) = mob.view() else { return };
    let mut course = take(mob);
    swim(world, mob, view, &mut course, target, 1.42 * 0.20, 8.0);
    put(mob, course);
}

/// Follow a submerged sleep-depth target with the same routed steering as swimming AI.
pub(crate) fn sleep_depth(world: World<'_>, mob: Entity<'_>, v: EntityView, target: Point) -> bool {
    let next = crate::flight_route::swim_waypoint(world, mob, v.position, target);
    if length_squared(offset(next, v.position)) < 0.04 {
        return false;
    }
    let mut course = take(mob);
    steer(world, mob, v, &mut course, next, 1.42 * 0.16, 6.0);
    put(mob, course);
    true
}

fn live_swim_speed(distance: f64, speed: f64, arrival: f64) -> Option<f64> {
    (distance > arrival)
        .then(|| speed * ((distance - arrival) / (arrival * 2.5).max(2.0)).clamp(0.25, 1.0))
}

/// Ivy's owner and air goals steer at the current target without waiting for a route.
pub(crate) fn ivy_swim_live(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    target: Point,
    speed: f64,
    turn: f64,
    arrival: f64,
) {
    let mut course = take(mob);
    let distance = length_squared(offset(target, v.position)).sqrt();
    if let Some(speed) = live_swim_speed(distance, speed, arrival) {
        steer(world, mob, v, &mut course, target, speed, turn);
    } else {
        let motion = v.motion.map(|component| component * 0.82);
        course.velocity = Some(motion);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    put(mob, course);
}

/// Ivy's combat pursuit and boarding use checked swim routes.
pub(crate) fn ivy_swim(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    target: Point,
    speed: f64,
    turn: f64,
    arrival: f64,
) {
    let mut course = take(mob);
    if length_squared(offset(target, v.position)) <= arrival * arrival {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        let motion = v.motion.map(|component| component * 0.5);
        course.velocity = Some(motion);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
    } else {
        swim(world, mob, v, &mut course, target, speed, turn);
    }
    put(mob, course);
}

fn shore_exit(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    c: &mut Course,
    land: Point,
) -> bool {
    let now = tick_count();
    let (start, mut stable, land) = c.exit.unwrap_or((now, 0, land));
    let dry = !mob
        .water_contact()
        .map_or_else(|| wet(world, v.position), |(water, _, _)| water);
    stable = if dry && v.on_ground {
        stable.saturating_add(1)
    } else {
        0
    };
    if now.saturating_sub(start) >= 80 || stable >= 8 {
        c.exit = None;
        c.shore = None;
        c.origin = None;
        c.column = 0;
        return false;
    }
    c.exit = Some((start, stable, land));
    if let Some(ai) = MOB_AI.get() {
        if dry && v.on_ground {
            ai.walk_to(mob, land, 1.0);
        } else {
            let collision = mob.horizontal_collision().unwrap_or(false);
            if let Some(motion) = shore_assist_motion(v.motion, offset(land, v.position), collision)
            {
                ai.stop(mob);
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        }
    }
    true
}

// DragonAIMovementController.moveAcrossShore: keep horizontal momentum
// and use the stronger lift only after native horizontal collision.
fn shore_assist_motion(velocity: Point, toward: Point, collided: bool) -> Option<Point> {
    let distance = toward[0].hypot(toward[2]);
    if distance < 0.01 {
        return None;
    }
    let (boost, lift) = if collided { (0.48, 0.58) } else { (0.36, 0.34) };
    Some([
        velocity[0] * 0.45 + toward[0] / distance * boost,
        velocity[1].max(lift),
        velocity[2] * 0.45 + toward[2] / distance * boost,
    ])
}

/// Called by the species' combat movement, so attacks retain their own movement locks.
/// Returns true while swimming or completing the dry-ground handoff.
pub fn chase(world: World<'_>, mob: Entity<'_>, v: EntityView, target: Point, speed: f64) -> bool {
    chase_inner(world, mob, v, target, speed, None)
}

/// MoveToGroundWalkTargetBehaviour: Varasuchus and Volitans are the released
/// SemiAquaticDragon implementations; other ground species cannot seek a water entry.
pub fn chase_varasuchus(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    target: Point,
    id: i32,
    visible: bool,
    speed: f64,
) -> bool {
    chase_inner(world, mob, v, target, speed, Some((id, visible)))
}

/// DragonTargetingHelper.movementStopDistance: a player's outermost mount
/// determines the walking destination and adds any increase in collision radius.
pub fn ground_anchor(world: World<'_>, id: i32, target: Point, target_width: f64) -> (Point, f64) {
    crate::combat_volitans::water::anchor(world, id).map_or((target, target_width), |a| {
        (a.position, target_width.max(a.width))
    })
}

fn chase_inner(
    world: World<'_>,
    mob: Entity<'_>,
    v: EntityView,
    target: Point,
    speed: f64,
    entry: Option<(i32, bool)>,
) -> bool {
    let mut c = take(mob);
    let handled = if let Some((_, _, land)) = c.exit {
        shore_exit(world, mob, v, &mut c, land)
    } else if !mob
        .water_contact()
        .map_or_else(|| wet(world, v.position), |(water, _, _)| water)
    {
        entry.is_some_and(|(id, visible)| c.entry.tick(world, mob, v, id, visible, tick_count()))
    } else {
        c.entry = Default::default();
        let speed = speed
            * if length_squared(offset(target, v.position)) > 225.0 {
                1.5
            } else {
                1.0
            };
        if wet(world, target) {
            c.shore = None;
            c.origin = None;
            c.column = 0;
            swim(world, mob, v, &mut c, target, speed, 8.0);
        } else {
            find_shore(world, mob, v, &mut c, cell(target));
            if let Some((water, land)) = c.shore {
                let reach = mob
                    .body()
                    .map_or(2.5, |b| ((b.max[0] - b.min[0]) * 0.75 + 1.0).max(2.5));
                if length_squared(offset(water, v.position)) <= reach * reach {
                    crate::flight_route::forget(mob.id());
                    shore_exit(world, mob, v, &mut c, land);
                } else {
                    swim(world, mob, v, &mut c, water, speed, 8.0);
                }
            } else {
                swim(world, mob, v, &mut c, v.position, speed, 8.0);
            }
        }
        true
    };
    put(mob, c);
    handled
}

#[derive(Clone, Copy)]
struct OwnerPosition {
    position: Point,
    mounted: bool,
    follow_target: Point,
}

/// DragonOwnerFollowTarget.swimTarget: a submerged unmounted owner is
/// followed at the lower part of its actual body rather than its feet.
/// Keep the existing target when the required observation is unavailable.
fn submerged_owner_target(
    mut position: Point,
    mounted: bool,
    submerged: bool,
    height: Option<f64>,
) -> Point {
    if !mounted
        && submerged
        && let Some(height) = height
        && height.is_finite()
        && height > 0.0
    {
        let y = position[1] + height * 0.35;
        if y.is_finite() {
            position[1] = y;
        }
    }
    position
}

fn owner_position(
    world: World<'_>,
    mob: Entity<'_>,
    sample_swim_target: bool,
) -> Option<OwnerPosition> {
    let uuid = crate::taming::owner(mob)?;
    let dimension = world.dimension_id()?;
    ENTITIES
        .get()?
        .with_entity_uuid(world, uuid, |level, owner| {
            if level.dimension_id() != Some(dimension)
                || owner.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
            {
                return None;
            }
            let position = owner.view()?.position;
            let mounted = owner.vehicle().is_some();
            // Preserve dry/shore and mounted follow paths. Only the active
            // submerged, unmounted swim owner needs a body-height observation.
            let submerged = sample_swim_target
                && !mounted
                && owner
                    .water_contact()
                    .is_some_and(|(water, under, _)| water && under);
            let height = if submerged {
                owner.body().map(|body| body.max[1] - body.min[1])
            } else {
                None
            };
            Some(OwnerPosition {
                position,
                mounted,
                follow_target: submerged_owner_target(position, mounted, submerged, height),
            })
        })
        .flatten()
}

/// DragonSwimFollowBehaviour.followPosition for a same-species adult.
fn wild_parent_destination(mut position: Point, eye_height: f64) -> Option<Point> {
    if !position.iter().all(|p| p.is_finite()) || !eye_height.is_finite() || eye_height < 0.0 {
        return None;
    }
    position[1] += eye_height * 0.5;
    position[1].is_finite().then_some(position)
}

/// Match the original nearest adult search within the juvenile body's
/// 12×6×12 inflation, without creating or modifying a saved family link.
fn find_swim_parent(world: World<'_>, baby: Entity<'_>) -> Option<SwimParent> {
    let (entities, mobs, body, view) = (ENTITIES.get()?, MOBS.get()?, baby.body()?, baby.view()?);
    let kind = mobs.kind(baby)?;
    select_swim_parent(
        (body.min, body.max),
        baby.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
        |id| {
            entities
                .with_entity(world, id, |adult| {
                    if adult.id() == baby.id()
                        || mobs.kind(adult) != Some(kind)
                        || crate::eggs::is_juvenile(adult)
                        || adult.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
                    {
                        return None;
                    }
                    Some((
                        length_squared(offset(adult.view()?.position, view.position)),
                        SwimParent {
                            id: adult.id(),
                            uuid: mobs.uuid(adult)?,
                        },
                    ))
                })
                .flatten()
        },
    )
}

/// The old fixed-size entity query could hide all eligible adults behind its
/// first 256 raw matches. Use the complete living nonplayer query and retain
/// the same finite distance ranking (first encountered on an exact tie).
fn select_swim_parent(
    (min, max): (Point, Point),
    child: i32,
    query: impl FnOnce(Point, Point, i32, u32) -> Vec<i32>,
    sample: impl FnMut(i32) -> Option<(f64, SwimParent)>,
) -> Option<SwimParent> {
    let extent = [12.0, 6.0, 12.0];
    query(
        std::array::from_fn(|i| min[i] - extent[i]),
        std::array::from_fn(|i| max[i] + extent[i]),
        child,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .filter_map(sample)
    .filter(|(distance, _)| distance.is_finite())
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, parent)| parent)
}

/// Re-resolve the selected actual adult each tick, never reuse a stale ID
/// or credit an unavailable/changed actor.
fn swim_parent_target(world: World<'_>, baby: Entity<'_>, parent: SwimParent) -> Option<Point> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    let kind = mobs.kind(baby)?;
    entities
        .with_entity(world, parent.id, |adult| {
            if adult.id() == baby.id()
                || mobs.uuid(adult) != Some(parent.uuid)
                || mobs.kind(adult) != Some(kind)
                || crate::eggs::is_juvenile(adult)
                || adult.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
            {
                return None;
            }
            wild_parent_destination(adult.view()?.position, adult.eye_height()?)
        })
        .flatten()
}

fn volitans_owner_ashore(
    world: World<'_>,
    mob: Entity<'_>,
    position: Point,
    distance: f64,
) -> Option<bool> {
    if crate::taming::order_name(mob) != "follow" {
        return None;
    }
    let uuid = crate::taming::owner(mob)?;
    let dimension = world.dimension_id()?;
    ENTITIES
        .get()?
        .with_entity_uuid(world, uuid, |level, owner| {
            if level.dimension_id() != Some(dimension)
                || owner.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
            {
                return None;
            }
            let anchor = crate::combat_volitans::water::anchor(world, owner.id())?;
            let grounded = ENTITIES
                .get()?
                .with_entity(world, anchor.id, |e| e.view().is_some_and(|v| v.on_ground))?;
            Some(
                grounded
                    && !anchor.wet
                    && !owner.water_contact().is_some_and(|(wet, _, _)| wet)
                    && length_squared(offset(anchor.position, position)) > distance * distance,
            )
        })
        .flatten()
}

/// Non-aquatic adult flyers prioritize a fitted vertical escape from water.
fn breach_target(world: World<'_>, mob: Entity<'_>, v: EntityView) -> Option<Point> {
    let surface = crate::combat::air::surface_height(world, v.position)?;
    let dry = [v.position[0], surface + 0.75, v.position[2]];
    let body = mob.body()?;
    let lift = (dry[1] - v.position[1] + 3.0).max(3.0);
    (crate::flight_route::box_clear(world, mob, body, v.position, offset(dry, v.position))
        && crate::flight_route::motion_clear(world, mob, body, v.position, [0.0, lift, 0.0]))
    .then_some(dry)
}

pub fn escape_supported(name: &str) -> bool {
    matches!(
        name,
        "cindervane" | "raevyx" | "ignivorus" | "atroxiia" | "stegonaut" | "varasuchus"
    )
}

/// Java's escape fallback searches for a surface-biased point in a distant
/// water column, rather than remaining indefinitely at the local surface.
fn escape_roam_target(world: World<'_>, mob: Entity<'_>, position: Point) -> Option<Point> {
    let body = mob.body()?;
    let origin = cell(position);
    let (bottom, top) = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?;
    let min_y = (bottom + 1).max(origin.y - 8);
    let max_y = (top - 2).min(origin.y + 32);
    let column = |x, z| {
        (min_y..=max_y).rev().find_map(|y| {
            let pos = Pos { x, y, z };
            let target = center(pos);
            (wet(world, target)
                && clear(world, pos)
                && crate::flight_route::box_clear(
                    world,
                    mob,
                    body,
                    position,
                    offset(target, position),
                ))
            .then_some(target)
        })
    };
    let unit = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
    for _ in 0..28 {
        let angle = unit() * std::f64::consts::TAU;
        let distance = 12.0 + unit() * 24.0;
        let x = origin.x + (angle.cos() * distance).floor() as i32;
        let z = origin.z + (angle.sin() * distance).floor() as i32;
        if let Some(target) = column(x, z) {
            return Some(target);
        }
    }
    nearby_escape_column(|dx, dz| column(origin.x + dx, origin.z + dz))
}

// DragonWaterEscapeBehaviour.java:356-389: after random attempts,
// try the perimeter of each four-block ring, nearest first.
fn nearby_escape_column<T>(mut column: impl FnMut(i32, i32) -> Option<T>) -> Option<T> {
    for radius in (4..=24).step_by(4) {
        for offset in -radius..=radius {
            if let Some(target) = column(offset, -radius).or_else(|| column(offset, radius)) {
                return Some(target);
            }
        }
        for offset in (-radius + 1)..radius {
            if let Some(target) = column(-radius, offset).or_else(|| column(radius, offset)) {
                return Some(target);
            }
        }
    }
    None
}

// DragonSwimWanderBehaviour chooses the uppermost uninterrupted water
// column and samples one of its top three blocks.
fn swim_wander_column(
    min_y: i32,
    max_y: i32,
    mut usable: impl FnMut(i32) -> bool,
    mut random: impl FnMut(u64) -> u64,
) -> Option<i32> {
    let mut water = None;
    for y in (min_y..=max_y).rev() {
        if usable(y) {
            let (top, _) = water.unwrap_or((y, y));
            water = Some((top, y));
        } else if water.is_some() {
            break;
        }
    }
    let (top, bottom) = water?;
    let lower = bottom.max(top - 2);
    Some(lower + random((top - lower + 1) as u64) as i32)
}

fn swim_wander_target(
    world: World<'_>,
    mob: Entity<'_>,
    position: Point,
    volitans: bool,
) -> Option<Point> {
    let (bottom, top) = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?;
    let start_y = cell(position).y;
    let min_y = (bottom + 1).max(start_y - 12);
    let max_y = (top - 2).min(start_y + 12);
    let unit = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
    for range in [96.0_f64, 64.0, 40.0, 24.0, 12.0] {
        for _ in 0..6 {
            let angle = unit() * std::f64::consts::TAU;
            let distance = range * (0.5 + 0.5 * unit());
            let x = (position[0] + angle.cos() * distance).floor() as i32;
            let z = (position[2] + angle.sin() * distance).floor() as i32;
            if let Some(y) = swim_wander_column(
                min_y,
                max_y,
                |y| {
                    let pos = Pos { x, y, z };
                    wet(world, center(pos)) && clear(world, pos)
                },
                crate::ai::random,
            ) {
                let target = center(Pos { x, y, z });
                if volitans || crate::roost::allows_wander_target(world, mob, target) {
                    return Some(target);
                }
            }
        }
    }
    None
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(ai), Some(v)) = (MOBS.get(), MOB_AI.get(), mob.view()) else {
        return false;
    };
    let Some(name) = mobs
        .kind(mob)
        .and_then(|k| k.strip_prefix("saintsdragons:"))
    else {
        return false;
    };
    let water = mob
        .water_contact()
        .map_or_else(|| wet(world, v.position), |(water, _, _)| water);
    let eligible = mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && crate::taming::order_name(mob) != "stay"
        && !crate::flight::active(mob.id());
    let fighting = ai.target(mob).is_some();
    let owner_data = owner_position(
        world,
        mob,
        key == SWIM_IDLE
            && phase == goal_phase::TICK
            && water
            && crate::taming::order_name(mob) == "follow",
    );
    let owner = owner_data.map(|owner| owner.position);
    let volitans = name == "volitans";
    if key == ENTER_WATER {
        let dry_owner =
            crate::taming::order_name(mob) == "follow" && owner.is_some_and(|p| !wet(world, p));
        let allowed = eligible
            && !water
            && !dry_owner
            && !crate::breed::in_love(mob)
            && !crate::combat_volitans::sleep_blocked(mob);
        return match phase {
            goal_phase::CAN_START => {
                if !allowed || !v.on_ground {
                    return false;
                }
                let burning = crate::moop::burning(mob);
                let wounded = fighting && mobs.health(mob).is_some_and(|(hp, max)| hp < max * 0.5);
                if name == "varasuchus" {
                    crate::combat_varasuchus::prefers_water(mob, burning, wounded)
                        && (fighting || crate::ai::random(30) == 0)
                } else {
                    crate::combat_volitans::prefers_water(mob, burning, wounded)
                        && (burning || fighting || crate::ai::random(30) == 0)
                }
            }
            goal_phase::CONTINUE => {
                allowed
                    && COURSES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&mob.id())
                        .is_none_or(|c| !c.preference_failed)
            }
            goal_phase::START => {
                forget(mob.id());
                false
            }
            goal_phase::STOP => {
                forget(mob.id());
                ai.stop(mob);
                false
            }
            goal_phase::TICK => {
                let mut c = take(mob);
                c.preference_failed = !c.entry.tick_preference(world, mob, v, tick_count());
                put(mob, c);
                false
            }
            _ => false,
        };
    }
    let leave = if name == "varasuchus" {
        crate::combat_varasuchus::prefers_land(
            mob,
            owner.is_some_and(|p| !wet(world, p) && length_squared(offset(p, v.position)) > 100.0),
        )
    } else if volitans {
        if let Some(target) = ai
            .target(mob)
            .and_then(|id| crate::combat_volitans::water::anchor(world, id))
        {
            !target.wet
        } else if let Some(ashore) = volitans_owner_ashore(
            world,
            mob,
            v.position,
            if phase == goal_phase::CONTINUE {
                12.0
            } else {
                20.0
            },
        ) {
            ashore
        } else {
            phase == goal_phase::CONTINUE
                || (phase == goal_phase::CAN_START
                    && key == ESCAPE
                    && water
                    && crate::combat_volitans::prefers_land(mob))
        }
    } else {
        escape_supported(name)
            && (!fighting || matches!(name, "cindervane" | "raevyx" | "ignivorus"))
    };
    if key == ESCAPE
        && name == "cindervane"
        && water
        && eligible
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && crate::combat::water_bite_claims_movement(world, mob, v.position)
    {
        return false;
    }
    // DragonSwimWanderBehaviour.canYieldIdle: investigation takes precedence
    // over Varasuchus wander even before the attacker comes into view.
    if name == "varasuchus"
        && key == SWIM_IDLE
        && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && water
        && !fighting
        && crate::senses::varasuchus_investigating_hit(mob.id())
    {
        return false;
    }
    let wanted = eligible
        && water
        && if key == ESCAPE {
            leave
        } else {
            (name == "varasuchus" || volitans) && !fighting && (!leave || volitans)
        };
    match phase {
        goal_phase::CAN_START => wanted,
        goal_phase::CONTINUE => {
            wanted
                || (eligible
                    && COURSES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&mob.id())
                        .is_some_and(|c| c.exit.is_some() || c.breach.is_some()))
        }
        goal_phase::START => {
            forget(mob.id());
            false
        }
        goal_phase::STOP => {
            forget(mob.id());
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut c = take(mob);
            let can_breach = key == ESCAPE
                && matches!(name, "cindervane" | "raevyx" | "ignivorus")
                && !crate::eggs::is_juvenile(mob);
            if can_breach && c.exit.is_none() {
                if let Some((dry, until)) = c.breach {
                    let lift = dry[1] + 3.0 - v.position[1];
                    if lift <= 0.0 || tick_count() >= until {
                        c.breach = None;
                        if !water && !fighting {
                            crate::flight::released(mob);
                        }
                        put(mob, c);
                        return false;
                    }
                    let motion = [0.0, 0.28_f64.min(lift), 0.0];
                    if mob.body().is_some_and(|body| {
                        crate::flight_route::motion_clear(world, mob, body, v.position, motion)
                    }) {
                        ai.stop(mob);
                        mob.reset_fall_distance();
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion,
                            ..Default::default()
                        });
                        put(mob, c);
                        return false;
                    }
                    c.breach = None;
                } else if water && let Some(dry) = breach_target(world, mob, v) {
                    if mob.body().is_some_and(|b| b.max[1] >= dry[1] - 1.25) {
                        let lift = (dry[1] - v.position[1] + 3.0).max(3.0);
                        c.breach = Some((dry, tick_count() + (lift / 0.28).ceil() as u64 + 10));
                        crate::flight_route::forget(mob.id());
                        ai.stop(mob);
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion: [0.0, 0.28, 0.0],
                            ..Default::default()
                        });
                    } else {
                        let target = add(dry, [0.0, -1.5, 0.0]);
                        swim(world, mob, v, &mut c, target, 0.12, 8.0);
                        let max_air = if name == "raevyx" { 3600 } else { 300 };
                        if let Some(air) = mob.air_supply().filter(|&air| air < max_air) {
                            mob.set_air_supply(air.saturating_add(20).min(max_air));
                        }
                    }
                    put(mob, c);
                    return false;
                }
            }
            if key == ESCAPE && water && c.exit.is_none() {
                let max_air = if name == "raevyx" { 3600 } else { 300 };
                if let Some(air) = mob.air_supply().filter(|&air| air < max_air) {
                    mob.set_air_supply(air.saturating_add(20).min(max_air));
                }
            }
            if let Some((_, _, land)) = c.exit {
                shore_exit(world, mob, v, &mut c, land);
            } else if key == ESCAPE {
                let origin = owner
                    .filter(|&p| crate::taming::order_name(mob) == "follow" && !wet(world, p))
                    .unwrap_or(v.position);
                find_shore(world, mob, v, &mut c, cell(origin));
                let speed = match name {
                    "varasuchus" => 0.30,
                    "volitans" => 0.28,
                    _ => 0.12,
                };
                if let Some((water, land)) = c.shore {
                    let reach = mob
                        .body()
                        .map_or(2.5, |b| ((b.max[0] - b.min[0]) * 0.75 + 1.0).max(2.5));
                    if length_squared(offset(water, v.position)) <= reach * reach {
                        crate::flight_route::forget(mob.id());
                        shore_exit(world, mob, v, &mut c, land);
                    } else {
                        swim(world, mob, v, &mut c, water, speed, 8.0);
                    }
                } else {
                    let now = tick_count();
                    if c.started == 0
                        || now.saturating_sub(c.started) > 60
                        || c.roam
                            .is_some_and(|p| length_squared(offset(p, v.position)) < 16.0)
                    {
                        c.started = now;
                        c.roam = escape_roam_target(world, mob, v.position);
                    }
                    if let Some(target) = c.roam {
                        swim(world, mob, v, &mut c, target, speed, 8.0);
                    } else {
                        let mut surface = v.position;
                        for _ in 0..32 {
                            let next = add(surface, [0.0, 1.0, 0.0]);
                            if !wet(world, next) {
                                break;
                            }
                            surface = next;
                        }
                        swim(world, mob, v, &mut c, surface, speed, 8.0);
                    }
                }
            } else {
                let baby = crate::eggs::is_juvenile(mob);
                let wild_parent = key == SWIM_IDLE
                    && (volitans || name == "varasuchus")
                    && eligible
                    && water
                    && !fighting
                    && baby
                    && !crate::breed::in_love(mob)
                    && !crate::taming::is_tamed(mob)
                    && crate::taming::owner(mob).is_none();
                let was_parent = c.parent_follow.is_some();
                let was_following = c.following || was_parent;
                let follow = if wild_parent {
                    c.following = false;
                    c.update_parent_follow(
                        v.position,
                        || find_swim_parent(world, mob),
                        |parent| swim_parent_target(world, mob, parent),
                    )
                } else {
                    if c.parent_follow.take().is_some() {
                        c.following = false;
                    }
                    let target = owner_data
                        .filter(|owner| wet(world, owner.position))
                        .map(|owner| owner.follow_target);
                    let following = c.update_follow(
                        target.map(|p| length_squared(offset(p, v.position))),
                        volitans,
                        baby,
                        owner_data.is_some_and(|owner| owner.mounted),
                    );
                    target.filter(|_| following)
                };
                let has_parent = c.parent_follow.is_some();
                let following = c.following || has_parent;
                if was_following != following || was_parent != has_parent {
                    crate::flight_route::forget(mob.id());
                    c.roam = None;
                    c.velocity = None;
                    c.pitch = None;
                    if !following {
                        ai.stop(mob);
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion: v.motion.map(|x| x * 0.8),
                            ..Default::default()
                        });
                        put(mob, c);
                        return false;
                    }
                }
                if let Some(target) = follow {
                    let base_speed = if volitans {
                        1.42
                    } else {
                        crate::dragon_config::extra("varasuchus", "swim_speed", 1.45)
                    };
                    swim(
                        world,
                        mob,
                        v,
                        &mut c,
                        target,
                        follow_swim_speed(
                            volitans,
                            base_speed,
                            length_squared(offset(target, v.position)),
                        ),
                        8.0,
                    );
                } else {
                    let now = tick_count();
                    if c.refresh_wander(now, v.position, || crate::ai::random(30) == 0)
                        && let Some(target) = swim_wander_target(world, mob, v.position, volitans)
                    {
                        c.roam = Some(target);
                    }
                    if let Some(target) = c.roam {
                        let speed = if volitans {
                            1.42
                        } else {
                            crate::dragon_config::extra("varasuchus", "swim_speed", 1.45)
                        };
                        swim(world, mob, v, &mut c, target, speed * 0.20, 6.0);
                    }
                }
            }
            put(mob, c);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Course, SwimParent, select_swim_parent, submerged_owner_target, swim_step,
        wild_parent_destination,
    };

    #[test]
    fn wild_swim_parent_search_keeps_complete_candidates_and_existing_ties() {
        let parent = |id: i32| {
            let mut uuid = [0; 16];
            uuid[..4].copy_from_slice(&id.to_le_bytes());
            SwimParent { id, uuid }
        };
        let sample = |id| {
            let distance = match id {
                700 | 701 => 1.0,
                697 => f64::INFINITY,
                698 => f64::NAN,
                699 => return None, // wrong kind, juvenile, dead or missing actor
                _ => 100.0 + f64::from(id),
            };
            Some((distance, parent(id)))
        };
        let choose = |ids| {
            select_swim_parent(
                ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]),
                42,
                |min, max, child, exclude| {
                    assert_eq!(min, [-11.0, -4.0, -9.0]);
                    assert_eq!(max, [16.0, 11.0, 18.0]);
                    assert_eq!(child, 42);
                    assert_eq!(
                        exclude,
                        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                    );
                    ids
                },
                sample,
            )
        };
        // Candidate 700 is the 601st supplied ID, beyond the old raw-match
        // cutoff. Strict nearest selection is independent of listing order.
        assert_eq!(choose((100..=700).collect()), Some(parent(700)));
        assert_eq!(choose((100..=700).rev().collect()), Some(parent(700)));
        assert_eq!(choose(vec![697, 698, 699]), None);
        // Do not invent a new family priority for equal distances.
        assert_eq!(choose(vec![700, 701]), Some(parent(700)));
        assert_eq!(choose(vec![701, 700]), Some(parent(701)));
    }

    #[test]
    fn wild_swim_parent_uses_half_eye_height_and_distinct_active_thresholds() {
        let feet = [10.0, 3.0, 5.0];
        assert_eq!(wild_parent_destination(feet, 2.5), Some([10.0, 4.25, 5.0]));
        assert_eq!(wild_parent_destination(feet, f64::NAN), None);

        let adult = SwimParent {
            id: 8,
            uuid: [8; 16],
        };
        let other = SwimParent {
            id: 9,
            uuid: [9; 16],
        };
        let mut course = Course::default();
        let at = [0.0; 3];
        assert_eq!(
            course.update_parent_follow(at, || Some(adult), |_| Some([8.0, 0.0, 0.0])),
            None
        );
        assert_eq!(
            course.update_parent_follow(at, || Some(adult), |_| Some([8.1, 0.0, 0.0])),
            Some([8.1, 0.0, 0.0])
        );
        assert_eq!(course.parent_follow, Some(adult));
        // An active parent is retained; a different candidate cannot replace it.
        assert_eq!(
            course.update_parent_follow(
                at,
                || Some(other),
                |p| { (p == adult).then_some([6.1, 0.0, 0.0]) }
            ),
            Some([6.1, 0.0, 0.0])
        );
        assert_eq!(course.parent_follow, Some(adult));
        assert_eq!(
            course.update_parent_follow(at, || Some(other), |_| Some([6.0, 0.0, 0.0])),
            None
        );
        assert_eq!(course.parent_follow, None);
        // Stop is not a new start. The start threshold applies again.
        assert_eq!(
            course.update_parent_follow(at, || Some(adult), |_| Some([7.0, 0.0, 0.0])),
            None
        );
        assert!(
            course
                .update_parent_follow(at, || Some(adult), |_| Some([9.0, 0.0, 0.0]))
                .is_some()
        );
        // Identity loss retires old follow before considering another adult.
        assert_eq!(
            course.update_parent_follow(
                at,
                || Some(other),
                |p| { (p == other).then_some([10.0, 0.0, 0.0]) }
            ),
            None
        );
        assert_eq!(course.parent_follow, None);
        assert!(
            course
                .update_parent_follow(at, || Some(other), |_| Some([10.0, 0.0, 0.0]))
                .is_some()
        );
        assert_eq!(course.parent_follow, Some(other));
    }

    #[test]
    fn owner_swim_destination_uses_actual_submerged_body_height_only() {
        let feet = [1033.5, 202.0, 1024.5];
        for (height, offset) in [(1.8, 0.63), (0.6, 0.21), (1.5, 0.525)] {
            let target = submerged_owner_target(feet, false, true, Some(height));
            assert_eq!([target[0], target[2]], [feet[0], feet[2]]);
            assert!((target[1] - feet[1] - offset).abs() < 1e-9);
        }
        assert_eq!(submerged_owner_target(feet, true, true, Some(1.8)), feet);
        assert_eq!(submerged_owner_target(feet, false, false, Some(1.8)), feet);
        for height in [
            None,
            Some(0.0),
            Some(-0.1),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert_eq!(submerged_owner_target(feet, false, true, height), feet);
        }
    }

    #[test]
    fn swim_step_slides_along_walls_but_never_leaves_a_checked_cell() {
        let wanted = [0.18, -0.05, 0.11];
        assert_eq!(swim_step(wanted, |_| true), wanted);
        assert_eq!(swim_step(wanted, |d| d[0] <= 0.0), [0.0, -0.05, 0.11]);
        assert_eq!(swim_step(wanted, |d| d[2] <= 0.0), [0.18, -0.05, 0.0]);
        assert_eq!(swim_step(wanted, |d| d[1] >= 0.0), [0.18, 0.0, 0.11]);
        assert_eq!(swim_step(wanted, |_| false), [0.0; 3]);
        // Either horizontal direction fits by itself, but the diagonal
        // cuts a corner. The larger component wins, with no speed boost.
        let corner = |d: [f64; 3]| d[0] == 0.0 || d[2] == 0.0;
        assert_eq!(swim_step(wanted, corner), [0.18, -0.05, 0.0]);
        assert_eq!(swim_step([0.10, 0.0, -0.18], corner), [0.0, 0.0, -0.18]);
    }
}
