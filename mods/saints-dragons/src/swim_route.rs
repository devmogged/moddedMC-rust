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
    let step = if mob.can_move_by(step) && wet(world, add(v.position, step)) {
        step
    } else {
        if yaw_delta.abs() < 45.0 {
            crate::flight_route::blocked(mob.id());
        }
        [0.0; 3]
    };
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

#[test]
fn ivy_live_swimming_eases_near_the_target_and_slows_on_arrival() {
    assert_eq!(live_swim_speed(0.75, 0.22, 0.75), None);
    assert_eq!(live_swim_speed(0.8, 0.22, 0.75), Some(0.055));
    assert_eq!(live_swim_speed(2.75, 0.22, 0.75), Some(0.22));
    assert_eq!(live_swim_speed(1.75, 0.26, 1.75), None);
    assert_eq!(live_swim_speed(3.9375, 0.26, 1.75), Some(0.13));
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

#[test]
fn shore_assist_uses_collision_lift_and_retains_existing_motion() {
    let velocity = [0.0, 0.45, -0.2];
    let land = [3.0, 7.0, 0.0];
    let free = shore_assist_motion(velocity, land, false).unwrap();
    let collided = shore_assist_motion(velocity, land, true).unwrap();
    assert_eq!(&free[..2], &[0.36, 0.45]);
    assert_eq!(&collided[..2], &[0.48, 0.58]);
    assert!((collided[2] + 0.09).abs() < 1e-10);
    assert_eq!(shore_assist_motion(velocity, [0.0, 7.0, 0.0], true), None);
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

fn owner_position(world: World<'_>, mob: Entity<'_>) -> Option<(Point, bool)> {
    let uuid = crate::taming::owner(mob)?;
    let dimension = world.dimension_id()?;
    ENTITIES
        .get()?
        .with_entity_uuid(world, uuid, |level, owner| {
            (level.dimension_id() == Some(dimension)
                && owner.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0)
                .then(|| {
                    owner
                        .view()
                        .map(|v| (v.position, owner.vehicle().is_some()))
                })
                .flatten()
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
    let owner_data = owner_position(world, mob);
    let owner = owner_data.map(|(position, _)| position);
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
                let target = owner.filter(|&p| wet(world, p));
                let was_following = c.following;
                let following = c.update_follow(
                    target.map(|p| length_squared(offset(p, v.position))),
                    volitans,
                    crate::eggs::is_juvenile(mob),
                    owner_data.is_some_and(|(_, mounted)| mounted),
                );
                let follow = target.filter(|_| following);
                if was_following != c.following {
                    crate::flight_route::forget(mob.id());
                    c.roam = None;
                    c.velocity = None;
                    c.pitch = None;
                    if !c.following {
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
    use super::*;
    #[test]
    fn swim_follow_uses_released_start_and_stop_distances() {
        // VolitansBrain.java:139-145; VarasuchusBrain.java:151-152;
        // DragonSwimFollowBehaviour.java:71-92,162-185;
        // DragonBabyOwnerFollowTuning.java:4-5; DragonOwnerFollowTarget.java:17,42-45.
        for (volitans, baby, mounted, start, stop) in [
            (true, false, false, 20.0, 8.0),
            (false, false, false, 20.0, 16.0),
            (true, true, false, 10.0, 8.0),
            (false, true, true, 10.0, 8.0),
            (true, false, true, 12.0, 8.0),
            (false, false, true, 12.0, 16.0),
        ] {
            let mut course = Course::default();
            let squared = |d: f64| Some(d * d);
            assert!(!course.update_follow(squared(start), volitans, baby, mounted));
            assert!(course.update_follow(squared(start.max(stop) + 1.0), volitans, baby, mounted));
            assert!(course.update_follow(squared(stop + 0.1), volitans, baby, mounted));
            assert!(!course.update_follow(squared(stop), volitans, baby, mounted));
            assert!(!course.update_follow(squared(start), volitans, baby, mounted));
            assert!(course.update_follow(squared(start + 0.1), volitans, baby, mounted));
            assert!(!course.update_follow(None, volitans, baby, mounted));
        }
    }

    #[test]
    fn swim_follow_scales_species_speed_and_boosts_distant_targets() {
        // DragonSwimFollowBehaviour.java:106-110; VolitansStatProfile.java:97,172;
        // VarasuchusStatProfile.java:80 and Varasuchus.java:777-780.
        for (volitans, base_speed, near, far) in [
            (true, 1.42, 0.3408, 0.5112),
            (false, 1.45, 0.3625, 0.54375),
            (false, 2.0, 0.5, 0.75),
        ] {
            assert!((follow_swim_speed(volitans, base_speed, 225.0) - near).abs() < 1e-9);
            assert!((follow_swim_speed(volitans, base_speed, 225.01) - far).abs() < 1e-9);
        }
    }

    #[test]
    fn escape_roam_fallback_checks_nearby_rings_in_released_order() {
        let mut visited = Vec::new();
        let target = nearby_escape_column(|x, z| {
            visited.push((x, z));
            ((x, z) == (-4, 4) || (x, z) == (-8, -8)).then_some((x, z))
        });
        assert_eq!(target, Some((-4, 4)));
        assert_eq!(visited, vec![(-4, -4), (-4, 4)]);

        let mut visited = std::collections::HashSet::new();
        assert_eq!(
            nearby_escape_column(|x, z| {
                assert!(visited.insert((x, z)));
                None::<()>
            }),
            None
        );
        assert_eq!(visited.len(), 672);
        assert!(visited.contains(&(24, 23)));
        assert!(!visited.contains(&(0, 0)));
    }

    #[test]
    fn swim_wander_samples_only_top_three_blocks_of_first_water_column() {
        let usable = |y| (4..=9).contains(&y) || (0..=2).contains(&y);
        assert_eq!(swim_wander_column(0, 12, usable, |_| 0), Some(7));
        assert_eq!(swim_wander_column(0, 12, usable, |n| n - 1), Some(9));
        assert_eq!(swim_wander_column(0, 12, |y| y == 2, |_| 0), Some(2));
        assert_eq!(swim_wander_column(0, 12, |_| false, |_| 0), None);
    }

    #[test]
    fn swim_wander_refresh_uses_start_roll_arrival_and_101_tick_replacement() {
        let mut course = Course::default();
        let position = [0.0; 3];
        assert!(!course.refresh_wander(1, position, || false));
        assert!(course.refresh_wander(2, position, || true));
        course.roam = Some([6.0, 0.0, 0.0]);
        assert!(!course.refresh_wander(102, position, || true));
        assert!(course.refresh_wander(103, position, || false));
        assert_eq!(course.roam, Some([6.0, 0.0, 0.0]));
        assert!(!course.refresh_wander(104, [4.0, 0.0, 0.0], || false));
        assert_eq!(course.roam, None);
    }

    #[test]
    fn shore_ring_visits_each_column_once() {
        let cells: std::collections::HashSet<_> =
            (0..49 * 49).map(|i| ring_column(i).unwrap()).collect();
        assert_eq!(cells.len(), 49 * 49);
        assert!(ring_column(49 * 49).is_none());
    }
}
