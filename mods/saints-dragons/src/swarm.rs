//! Suspended wandering and combat for released Draconian Swarm members.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityBody, EntityChange, EntityView,
        SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::{goal_phase, native_goal_kind, native_target_predicate as target_flag},
    tick_count,
};

use crate::{
    CONTENT, ENTITIES, EQUIPMENT, MOB_AI, MOBS,
    ai::random,
    flight::{add, cell, length_squared, offset},
};

pub const WANDER: u64 = 10;
pub const TARGETING: u64 = 15;
pub const COMBAT: u64 = 16;
pub const MELEE: u64 = 17;
pub const SWOOP: u64 = 18;
pub const MEMBERS: [(&str, f64); 3] = [("latcher", 4.0), ("winged", 1.5), ("whettled", 4.0)];
const WANDER_INTERVAL: u64 = 32;

/// AsyncDragonPathfinder.calculateSwarmFlyingPathAsync ignores Pellucida.
/// Native movement also ignores Pellucida via the registered swarm geometry.
fn clear_body(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    body: EntityBody,
    offset: [f64; 3],
) -> bool {
    if let Some(clear) = mob.collision_box_clear(
        add(at, offset),
        add(body.min, offset),
        add(body.max, offset),
    ) {
        return clear;
    }
    let pellucida = CONTENT
        .get()
        .and_then(|content| content.state("saintsdragons:draconian_pellucida"));
    clear_body_with(
        body,
        offset,
        pellucida,
        |pos| world.collision_shape(pos).map(|shape| shape.is_empty()),
        |pos| {
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            world.read(&[pos], &mut state).then_some(state[0])
        },
    )
}

fn clear_body_with(
    body: EntityBody,
    offset: [f64; 3],
    pellucida: Option<u32>,
    mut empty_shape: impl FnMut(Pos) -> Option<bool>,
    mut state: impl FnMut(Pos) -> Option<u32>,
) -> bool {
    let min = cell(add(body.min, offset));
    let max = cell(add(body.max.map(|v| v - 1.0e-5), offset));
    (min.x..=max.x).all(|x| {
        (min.y..=max.y).all(|y| {
            (min.z..=max.z).all(|z| {
                let pos = Pos { x, y, z };
                empty_shape(pos).is_some_and(|empty| {
                    empty || pellucida.is_some_and(|id| state(pos) == Some(id))
                })
            })
        })
    })
}

#[derive(Clone, Copy)]
struct Course {
    at: [f64; 3],
}

static COURSES: Mutex<Option<HashMap<i32, Course>>> = Mutex::new(None);
static EXECUTORS: Mutex<Option<HashMap<i32, FlightExecutor>>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Waypoint {
    at: [f64; 3],
    speed: f64,
    routed: bool,
}

#[derive(Clone, Copy, Default)]
struct FlightExecutor {
    velocity: [f64; 3],
    direction: [f64; 3],
    waypoint: Option<Waypoint>,
}

impl FlightExecutor {
    fn steer(
        &mut self,
        actual_motion: [f64; 3],
        delta: [f64; 3],
        speed: f64,
        final_distance: Option<f64>,
        arrival: f64,
    ) -> bool {
        if length_squared(delta) < 0.01 {
            return false;
        }
        let baseline = if length_squared(self.velocity) > 1.0e-4 {
            self.velocity
        } else {
            actual_motion
        };
        self.velocity = waypoint_motion(baseline, delta, speed, final_distance, arrival);
        true
    }

    fn idle(&mut self) {
        self.velocity = idle_motion(self.velocity);
    }

    fn rotation(&mut self, yaw: f32, pitch: f32) -> (f32, f32) {
        if length_squared(self.velocity) < 1.0e-4 {
            return (yaw, pitch);
        }
        let [x, y, z] = self.velocity;
        let horizontal = [x, 0.0, z];
        let yaw = if length_squared(horizontal) > 1.0e-4 {
            let horizontal = unit(horizontal);
            self.direction = if length_squared(self.direction) < 1.0e-4 {
                horizontal
            } else {
                dive_unit(add(
                    self.direction.map(|value| value * 0.84),
                    horizontal.map(|value| value * 0.16),
                ))
            };
            let target = -self.direction[0].atan2(self.direction[2]).to_degrees() as f32;
            turn_toward(yaw, target, 7.0)
        } else {
            yaw
        };
        let target_pitch = -y.atan2(x.hypot(z)).to_degrees() as f32;
        (yaw, turn_toward(pitch, target_pitch, 4.0))
    }
}

fn turn_toward(current: f32, target: f32, limit: f32) -> f32 {
    let delta = (target - current + 180.0).rem_euclid(360.0) - 180.0;
    current + delta.clamp(-limit, limit)
}

fn with_executor<T>(id: i32, f: impl FnOnce(&mut FlightExecutor) -> T) -> T {
    f(EXECUTORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(id)
        .or_default())
}

fn forget_executor(id: i32) {
    if let Some(executors) = EXECUTORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        executors.remove(&id);
    }
}

fn idle_executor(mob: Entity<'_>) {
    let motion = with_executor(mob.id(), |executor| {
        executor.idle();
        executor.velocity
    });
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..EntityChange::default()
    });
}

pub fn damage(name: &str) -> Option<f64> {
    MEMBERS
        .iter()
        .find_map(|(member, damage)| (*member == name).then_some(*damage))
}

pub fn forget(id: i32) {
    forget_course(id);
    forget_executor(id);
    let mut all = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fights) = all.as_mut() {
        fights.remove(&id);
    }
    drop(all);
    release(id);
}

/// The death callback clears the controller and freezes the dying swarm member.
pub fn death(mob: Entity<'_>) {
    if Member::of(mob).is_some() {
        mob.change(&death_motion(mob.id()));
    } else {
        forget(mob.id());
    }
}

fn death_motion(id: i32) -> EntityChange {
    forget(id);
    EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..EntityChange::default()
    }
}

fn forget_course(id: i32) {
    crate::flight_route::forget(id);
    if let Some(courses) = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        courses.remove(&id);
    }
}

/// The ambient callback is registered after the combat and wander goals.
/// Advance the controller once, using the final waypoint they selected.
pub fn hover(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    hover_movement(world, mob, view);
    if Member::of(mob) == Some(Member::Whettled) {
        whettled_combat_facing(world, mob, view);
    }
}

fn hover_movement(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    // The encounter leash runs after the ordinary goal selector, even when
    // no wander goal is running and on the selector's off ticks.
    if let (Some(ai), Some(member)) = (MOB_AI.get(), Member::of(mob)) {
        let nucleus = crate::nucleus::combat_center(mob);
        if let Some(id) = ai.target(mob) {
            let allowed = victim(world, mob, id).is_some_and(|v| {
                nucleus.is_none_or(|center| {
                    length_squared(offset(view.position, center)) <= FOLLOW_RANGE.powi(2)
                        && length_squared(offset(v.view.position, center)) <= FOLLOW_RANGE.powi(2)
                })
            });
            if !allowed {
                clear_target(world, mob, view.position);
            }
        }
        if ai.target(mob).is_none()
            && let Some(center) = nucleus.filter(|&center| needs_return(view.position, center))
            && let Some(at) = return_destination(world, mob, view.position, center)
        {
            set_waypoint(mob, at, member.speed() * 1.1, true);
        }
    }
    let Some(waypoint) = with_executor(mob.id(), |executor| executor.waypoint) else {
        idle_executor(mob);
        return;
    };
    let Some(body) = mob.body() else {
        return;
    };
    if waypoint_idle(view.position, Some(waypoint.at), body.max[0] - body.min[0]) {
        with_executor(mob.id(), |executor| executor.waypoint = None);
        crate::flight_route::forget(mob.id());
        // Java clearWaypoint(false) retains motion on the arrival tick.
        return;
    }
    let (lookahead, final_target) = if waypoint.routed {
        crate::flight_route::swarm_waypoint(world, mob, view.position, waypoint.at)
    } else {
        (Some(waypoint.at), true)
    };
    if let Some(lookahead) = lookahead {
        move_waypoint(
            world,
            mob,
            view,
            lookahead,
            waypoint.at,
            waypoint.speed,
            final_target,
        );
    } else {
        idle_executor(mob);
    }
}

fn whettled_combat_facing(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    if let Some(Action::Charge(_, Some(charge))) = with_fight(mob.id(), |f| f.action) {
        mob.change(&charge.facing());
        return;
    }
    let Some(ai) = MOB_AI.get() else {
        return;
    };
    let Some(target) = ai.target(mob).and_then(|id| victim(world, mob, id)) else {
        return;
    };
    ai.look_at(mob, target.center);
    mob.change(&whettled_target_facing(view, target.view.position));
}

/// Whettled.lockCombatFacing and its CombatBodyFacingLock turn speed.
fn whettled_target_facing(view: EntityView, target: [f64; 3]) -> EntityChange {
    let [dx, _, dz] = offset(target, view.position);
    let (yaw, head_yaw) = if dx * dx + dz * dz > 1.0e-4 {
        let target_yaw = dz.atan2(dx).to_degrees() as f32 - 90.0;
        (
            turn_toward(view.yaw, target_yaw, 14.0),
            turn_toward(view.head_yaw, target_yaw, 24.0),
        )
    } else {
        (view.yaw, view.head_yaw)
    };
    EntityChange {
        mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        yaw,
        head_yaw,
        body_yaw: turn_toward(view.body_yaw, yaw, 18.0),
        ..EntityChange::default()
    }
}

const FOLLOW_RANGE: f64 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Member {
    Latcher,
    Winged,
    Whettled,
}

impl Member {
    fn of(mob: Entity<'_>) -> Option<Self> {
        match MOBS.get()?.kind(mob)? {
            "saintsdragons:latcher" => Some(Self::Latcher),
            "saintsdragons:winged" => Some(Self::Winged),
            "saintsdragons:whettled" => Some(Self::Whettled),
            _ => None,
        }
    }

    fn width(self) -> f64 {
        if self == Self::Latcher { 1.75 } else { 1.5 }
    }

    fn spawn_ticks(self) -> u64 {
        match self {
            Self::Latcher | Self::Winged => 20,
            Self::Whettled => 15,
        }
    }

    fn speed(self) -> f64 {
        let (key, fallback) = match self {
            Self::Latcher => ("latcher_chase_speed", 0.8),
            Self::Winged => ("winged_chase_speed", 1.0),
            Self::Whettled => ("whettled_chase_speed", 0.9),
        };
        crate::dragon_config::extra("draconian_swarm", key, fallback).max(0.0)
    }

    /// LatcherBiteGoal, WingedPullAttackGoal and WhettledClawAttackGoal.
    fn melee(self) -> (f64, u64, u64, f32) {
        match self {
            Self::Latcher => (
                1.25,
                2,
                12,
                crate::dragon_config::damage("draconian_swarm", "latcher_bite", 4.0),
            ),
            Self::Winged => (
                1.75,
                5,
                16,
                crate::dragon_config::damage("draconian_swarm", "winged_attack", 1.5),
            ),
            Self::Whettled => (
                2.5,
                5,
                18,
                crate::dragon_config::damage("draconian_swarm", "whettled_clawattack", 4.0),
            ),
        }
    }

    fn in_reach(self, distance_sq: f64, width: f64, target_width: f64) -> bool {
        distance_sq <= (width * 0.5 + target_width * 0.5 + self.melee().0).powi(2)
    }

    fn melee_clip_ticks(self, interval: u64) -> u64 {
        match self {
            // Both Latcher bite clips last 0.375 seconds (7.5 world ticks).
            Self::Latcher => 8,
            // The released claw clip lasts 0.75 seconds.
            Self::Whettled => 15,
            Self::Winged => interval,
        }
    }
}

/// DraconianArmorSet.pacifiesSwarm and AbstractDraconianSwarmEntity.isNeutralToward.
fn neutral_to_armor(armor: Option<[String; 4]>, last_attacker: bool) -> bool {
    !last_attacker
        && armor.is_some_and(|ids| {
            ids == [
                "saintsdragons:draconian_helmet",
                "saintsdragons:draconian_chestplate",
                "saintsdragons:draconian_leggings",
                "saintsdragons:draconian_boots",
            ]
        })
}

/// AbstractDraconianSwarmEntity.canHitWithSwarmAttack.
fn can_hit(mob: Entity<'_>, target: Entity<'_>) -> bool {
    let flags = target.flags();
    let Some(view) = target.view() else {
        return false;
    };
    target.id() != mob.id()
        && flags & ENTITY_ALIVE != 0
        && view.kind & ENTITY_LIVING != 0
        && target.type_id() != "enderman"
        && Member::of(target).is_none()
        && !matches!(
            MOBS.get().and_then(|mobs| mobs.game_mode(target)),
            Some(1 | 3)
        )
        && !(view.kind & ENTITY_PLAYER != 0
            && neutral_to_armor(
                EQUIPMENT
                    .get()
                    .and_then(|equipment| equipment.worn_armor(target)),
                MOB_AI
                    .get()
                    .and_then(|ai| ai.last_hurt_by(mob))
                    .is_some_and(|(id, _)| id == target.id()),
            ))
}

#[derive(Clone, Copy)]
struct Victim {
    view: EntityView,
    body: EntityBody,
    width: f64,
    center: [f64; 3],
    age: u64,
}

/// LatcherPursuitGoal uses half the target height; the other combat movement
/// goals aim slightly higher and use a longer prediction for Winged.
fn pursuit_point(member: Member, view: EntityView, height: f64) -> [f64; 3] {
    let prediction = if member == Member::Winged { 3.0 } else { 2.0 };
    let height_fraction = if member == Member::Latcher { 0.5 } else { 0.55 };
    add(
        view.position,
        [
            view.motion[0] * prediction,
            height * height_fraction + view.motion[1],
            view.motion[2] * prediction,
        ],
    )
}

fn victim(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<Victim> {
    ENTITIES.get()?.with_entity(world, id, |target| {
        if !can_hit(mob, target) {
            return None;
        }
        let body = target.body()?;
        Some(Victim {
            view: target.view()?,
            body,
            width: body.max[0] - body.min[0],
            center: std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5),
            age: target.age().map_or_else(tick_count, |age| age as u64),
        })
    })?
}

// The SDK has no vanilla sensing/LOS query. Sample the straight sight line
// against block collision shapes; navigation around obstacles remains separate.
fn visible(world: World<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let delta = offset(to, from);
    let steps = (length_squared(delta).sqrt() * 4.0).ceil() as u32;
    (1..steps).all(|step| {
        let point = add(from, delta.map(|v| v * f64::from(step) / f64::from(steps)));
        let local = point.map(|v| v - v.floor());
        world.collision_shape(cell(point)).is_some_and(|shape| {
            !shape
                .iter()
                .any(|b| (0..3).all(|i| local[i] >= b.min[i] && local[i] < b.max[i]))
        })
    })
}

fn native_target(mob: Entity<'_>, id: i32) -> Option<u32> {
    moddedmc_api::mob_ai::require_goal_control()
        .ok()
        .map(|control| control.target_predicates(mob, id))
}

fn target_permitted(flags: Option<u32>) -> bool {
    flags.is_none_or(|flags| {
        flags & (target_flag::VALID | target_flag::CAN_ATTACK)
            == (target_flag::VALID | target_flag::CAN_ATTACK)
    })
}

fn target_seen(flags: Option<u32>, fallback: impl FnOnce() -> bool) -> bool {
    flags.map_or_else(fallback, |flags| flags & target_flag::LINE_OF_SIGHT != 0)
}

fn clear_target(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) {
    if let Some(ai) = MOB_AI.get() {
        ai.set_target(world, mob, None);
    }
    clear_attack_window(mob.id());
    set_waypoint(mob, position, 0.0, true);
}

fn clear_attack_window(id: i32) {
    with_fight(id, |f| {
        f.attack_window = false;
        f.unseen_since = None;
    });
    release(id);
}

// Vanilla Mob.serverAiStep evaluates ordinary goals every other entity tick.
// The host invokes mod goals every tick, so retain the Java goal clock here
// while keeping reservation leases and animation timestamps on world time.
fn goal_clock(age: u64, id: i32) -> Option<u64> {
    let parity = (id & 1) as u64;
    (age <= 1 || (age + parity).is_multiple_of(2)).then_some((age + parity) / 2)
}

fn goal_time(mob: Entity<'_>) -> Option<u64> {
    goal_clock(
        mob.age().map_or_else(tick_count, |age| age.max(0) as u64),
        mob.id(),
    )
}

fn unseen_expired(since: &mut Option<u64>, now: u64, seen: bool, retaliation: bool) -> bool {
    if seen {
        *since = None;
        false
    } else {
        now.saturating_sub(*since.get_or_insert(now)) > if retaliation { 300 } else { 60 }
    }
}

/// HurtByTargetGoal, followed by players, then other living entities.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if goal_time(mob).is_none() {
        return false;
    }
    let (Some(ai), Some(entities), Some(view), Some(member)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), Member::of(mob))
    else {
        return false;
    };
    let origin = view.position;
    let center = add(origin, [0.0, member.width() * 0.5, 0.0]);
    let nucleus = crate::nucleus::combat_center(mob);
    let eligible = |v: Victim| {
        length_squared(offset(v.view.position, origin)) <= FOLLOW_RANGE * FOLLOW_RANGE
            && nucleus.is_none_or(|at| {
                length_squared(offset(at, origin)) <= FOLLOW_RANGE * FOLLOW_RANGE
                    && length_squared(offset(at, v.view.position)) <= FOLLOW_RANGE * FOLLOW_RANGE
            })
    };
    let mut current = ai.target(mob).and_then(|id| {
        victim(world, mob, id)
            .filter(|v| eligible(*v) && target_permitted(native_target(mob, id)))
            .map(|v| (id, v))
    });
    let last = ai.last_hurt_by(mob);
    let new_hurt = last.is_some_and(|(_, stamp)| {
        with_fight(mob.id(), |f| f.last_hurt.replace(stamp) != Some(stamp))
    });
    if new_hurt
        && let Some((id, _)) = last
        && victim(world, mob, id).is_some_and(eligible)
        && target_permitted(native_target(mob, id))
    {
        ai.set_target(world, mob, Some(id));
        with_fight(mob.id(), |f| f.unseen_since = None);
        return false;
    }
    let now = tick_count();
    let scan = random(5) == 0;
    if let Some((id, v)) = current {
        let retaliation = last.is_some_and(|(attacker, _)| attacker == id);
        let seen = target_seen(native_target(mob, id), || visible(world, center, v.center));
        if with_fight(mob.id(), |f| {
            unseen_expired(&mut f.unseen_since, now, seen, retaliation)
        }) {
            current = None;
        } else if retaliation {
            return false;
        }
    }
    if current.is_none() && ai.target(mob).is_some() {
        clear_target(world, mob, origin);
    }
    if !scan || current.is_some_and(|(_, v)| v.view.kind & ENTITY_PLAYER != 0) {
        return false;
    }
    let nearest = |ids: Vec<i32>| {
        let mut candidates: Vec<_> = ids
            .into_iter()
            .filter_map(|id| {
                let v = victim(world, mob, id)?;
                (eligible(v) && target_permitted(native_target(mob, id))).then_some((
                    id,
                    v.center,
                    length_squared(offset(v.view.position, origin)),
                ))
            })
            .collect();
        candidates.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        candidates
            .into_iter()
            .find(|(id, at, _)| {
                target_seen(native_target(mob, *id), || visible(world, center, *at))
            })
            .map(|(id, _, _)| id)
    };
    let selected = nearest(entities.players(world)).or_else(|| {
        if current.is_some() {
            return None;
        }
        nearest(entities.entities_matching(
            world,
            origin.map(|v| v - FOLLOW_RANGE),
            origin.map(|v| v + FOLLOW_RANGE),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ))
    });
    if let Some(id) = selected {
        ai.set_target(world, mob, Some(id));
        with_fight(mob.id(), |f| f.unseen_since = None);
    }
    false
}

#[derive(Clone, Copy)]
enum Action {
    Charge(u64, Option<Charge>),
    Dive(u64, Option<[f64; 3]>, f64, f64),
}

const CHARGE_WARNING_TICKS: u64 = 12;
const CHARGE_TRAVEL_TICKS: u64 = 24;
const DIVE_TRACK_TICKS: u64 = 8;
const DIVE_CURVE_TICKS: u64 = 21;

// Winged's one-shot movement clips have their own world-tick lengths
// (0.5 and 1 second), independent of the goal's attack sequence.
fn winged_attack_clip_ticks(swoop: bool) -> u64 {
    if swoop { 20 } else { 10 }
}

fn dive_curve_frame(elapsed: u64) -> Option<f64> {
    (DIVE_TRACK_TICKS..DIVE_TRACK_TICKS + DIVE_CURVE_TICKS)
        .contains(&elapsed)
        .then(|| (elapsed - DIVE_TRACK_TICKS) as f64 / DIVE_CURVE_TICKS as f64)
}

fn committed_swoop(action: Option<Action>) -> bool {
    matches!(action, Some(Action::Charge(..) | Action::Dive(..)))
}

#[derive(Clone, Copy)]
struct Charge {
    direction: [f64; 3],
    destination: [f64; 3],
    animated: bool,
}

impl Charge {
    fn commit(center: [f64; 3], target: [f64; 3], view: EntityView) -> Self {
        let mut approach = offset(target, center);
        if length_squared(approach) < 1.0e-4 {
            let yaw = f64::from(view.yaw).to_radians();
            let pitch = f64::from(view.pitch).to_radians();
            approach = [
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            ];
        }
        let direction = unit(approach);
        Self {
            direction,
            destination: add(target, direction.map(|v| v * 7.0)),
            animated: false,
        }
    }

    fn should_animate(&mut self, motion: [f64; 3], hit: bool) -> bool {
        let aligned_speed = (0..3).map(|i| motion[i] * self.direction[i]).sum::<f64>();
        if !self.animated && (hit || aligned_speed >= 0.22) {
            self.animated = true;
            true
        } else {
            false
        }
    }

    fn facing(self) -> EntityChange {
        let yaw = self.direction[2].atan2(self.direction[0]).to_degrees() as f32 - 90.0;
        EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..EntityChange::default()
        }
    }
}

#[derive(Default)]
struct Fight {
    native_player_look: bool,
    last_hurt: Option<i32>,
    unseen_since: Option<u64>,
    retreat_requested: bool,
    action: Option<Action>,
    swoop_hit: bool,
    winged_attack_direction: [f64; 3],
    melee_started: Option<u64>,
    attack_window: bool,
    charge_cooldown: u64,
    orbit_until: u64,
    orbit_point: Option<[f64; 3]>,
    orbit_refresh: u64,
    pursuit_refresh: u64,
    retreat: Option<([f64; 3], u64)>,
    clip: Option<(&'static str, u64)>,
}

// These are Java's transient goal fields, not saved mob attributes.
static FIGHTS: Mutex<Option<HashMap<i32, Fight>>> = Mutex::new(None);
static RESERVATIONS: Mutex<Option<HashMap<i32, (i32, u64)>>> = Mutex::new(None);

const PULL_HITS: &str = "saintsdragons:winged_pull_hits";

// Winged saves PullAttackHits independently of its transient attack goals.
#[derive(Default, serde::Deserialize, serde::Serialize)]
struct PullHits {
    count: i32,
}

impl PullHits {
    fn decode(bytes: &[u8]) -> Self {
        let mut hits: Self = fastnbt::from_bytes(bytes).unwrap_or_default();
        hits.count = hits.count.clamp(0, 2);
        hits
    }

    fn load(mob: Entity<'_>) -> Self {
        mob.data(PULL_HITS)
            .map_or_else(Self::default, |bytes| Self::decode(&bytes))
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| mob.set_data(PULL_HITS, &bytes))
    }

    fn ready(&self) -> bool {
        self.count >= 2
    }

    fn record(&mut self) {
        self.count = (self.count + 1).min(2);
    }
}

fn with_fight<T>(id: i32, f: impl FnOnce(&mut Fight) -> T) -> T {
    f(FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(id)
        .or_default())
}

const NATIVE_IDLE_GOALS: [(u32, u8, f64, &str); 3] = [
    (native_goal_kind::SWIM, 0, 1.0, ""),
    (native_goal_kind::LOOK_AT_ENTITY, 8, 8.0, "minecraft:player"),
    (native_goal_kind::LOOK_AROUND, 9, 1.0, ""),
];

/// Restore the released native idle goals on each newly attached carrier.
pub fn attach_idle_goals(mob: Entity<'_>) {
    let Ok(goals) = moddedmc_api::mob_ai::require_goal_control() else {
        return;
    };
    for (kind, priority, speed, target) in NATIVE_IDLE_GOALS {
        goals.remove(mob, kind, Some(priority));
        let added = goals.add(mob, kind, priority, speed, target);
        if kind == native_goal_kind::LOOK_AT_ENTITY {
            with_fight(mob.id(), |f| f.native_player_look = added);
        }
    }
}

pub fn uses_native_player_look(id: i32) -> bool {
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|fights| fights.get(&id))
        .is_some_and(|fight| fight.native_player_look)
}

/// Winged and Whettled retreat after any accepted hit they survive, including
/// environmental damage that does not set the native last-attacker memory.
pub fn damage_accepted(mob: Entity<'_>) {
    if matches!(Member::of(mob), Some(Member::Winged | Member::Whettled))
        && mob.flags() & ENTITY_ALIVE != 0
    {
        request_retreat(mob.id());
    }
}

fn request_retreat(id: i32) {
    release(id);
    with_fight(id, |f| f.retreat_requested = true);
}

fn restore_fight(id: i32, mut fight: Fight) {
    with_fight(id, |state| {
        // Native damage callbacks can arrive while a fight tick has its state
        // checked out. Do not overwrite a newly queued retreat.
        fight.retreat_requested |= state.retreat_requested;
        *state = fight;
    });
}

/// DraconianSwarmCoordinator: one attacker per target, reservation expires after 80 ticks.
fn claim(id: i32, target: i32, now: u64) -> bool {
    let mut all = RESERVATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.get_or_insert_default();
    all.retain(|_, (_, until)| *until > now);
    if all.get(&target).is_some_and(|(owner, _)| *owner != id) {
        return false;
    }
    all.insert(target, (id, now + 80));
    true
}

fn release(id: i32) {
    if let Some(all) = RESERVATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.retain(|_, (owner, _)| *owner != id);
    }
}

fn reserved_by_other(id: i32, target: i32, now: u64) -> bool {
    RESERVATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&target))
        .is_some_and(|(owner, until)| *owner != id && *until > now)
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let distance = length_squared(v).sqrt();
    if distance < 0.0001 {
        [0.0, 0.0, 1.0]
    } else {
        v.map(|x| x / distance)
    }
}

fn pull_direction(center: [f64; 3], target: [f64; 3]) -> Option<[f64; 3]> {
    let delta = offset(center, target);
    (length_squared(delta) >= 1.0e-4).then(|| unit(delta))
}

fn dive_horizontal(v: [f64; 3], view: EntityView, reverse: bool) -> [f64; 3] {
    if length_squared(v) >= 1.0e-4 {
        return v;
    }
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let sign = if reverse { -1.0 } else { 1.0 };
    [
        -yaw.sin() * pitch.cos() * sign,
        0.0,
        yaw.cos() * pitch.cos() * sign,
    ]
}

fn dive_unit(v: [f64; 3]) -> [f64; 3] {
    if length_squared(v) < 1.0e-8 {
        [0.0; 3]
    } else {
        unit(v)
    }
}

// WingedDiveBombGoal keeps its previous attackDirection when the desired
// velocity is too small to issue a new waypoint.
fn dive_attack_direction(previous: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
    if length_squared(velocity) < 1.0e-4 {
        previous
    } else {
        unit(velocity)
    }
}

fn set_waypoint(mob: Entity<'_>, at: [f64; 3], speed: f64, routed: bool) {
    if speed <= 0.0 {
        crate::flight_route::forget(mob.id());
        forget_executor(mob.id());
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
        return;
    }
    if !routed {
        crate::flight_route::forget(mob.id());
    }
    with_executor(mob.id(), |executor| {
        executor.waypoint = Some(Waypoint { at, speed, routed })
    });
}

fn move_toward(_world: World<'_>, mob: Entity<'_>, _view: EntityView, at: [f64; 3], speed: f64) {
    set_waypoint(mob, at, speed, true);
}

fn arrival_distance(width: f64) -> f64 {
    (width * 0.8).max(1.0)
}

fn waypoint_idle(at: [f64; 3], waypoint: Option<[f64; 3]>, width: f64) -> bool {
    waypoint
        .is_none_or(|point| length_squared(offset(point, at)) <= arrival_distance(width).powi(2))
}

fn latcher_waypoint(
    fight: &mut Fight,
    idle: bool,
    in_reach: bool,
    now: u64,
    predicted: [f64; 3],
) -> Option<[f64; 3]> {
    if in_reach && idle {
        fight.pursuit_refresh = 0;
    } else if idle || now >= fight.pursuit_refresh {
        fight.pursuit_refresh = now + 8;
        return Some(predicted);
    }
    None
}

fn waypoint_motion(
    previous: [f64; 3],
    delta: [f64; 3],
    speed: f64,
    final_distance: Option<f64>,
    arrival: f64,
) -> [f64; 3] {
    let mut speed = speed.max(0.0);
    if let Some(distance) = final_distance {
        speed *= (distance / (arrival * 2.5)).clamp(0.25, 1.0);
    }
    let direction = unit(delta);
    std::array::from_fn(|axis| {
        let weight = if axis == 1 { 0.12 } else { 0.16 };
        previous[axis] + weight * (direction[axis] * speed - previous[axis])
    })
}

fn move_direct(_world: World<'_>, mob: Entity<'_>, _view: EntityView, at: [f64; 3], speed: f64) {
    set_waypoint(mob, at, speed, false);
}

fn local_lookahead(delta: [f64; 3]) -> [f64; 3] {
    let distance = length_squared(delta).sqrt();
    if distance > 4.0 {
        delta.map(|value| value * 4.0 / distance)
    } else {
        delta
    }
}

fn idle_motion(previous: [f64; 3]) -> [f64; 3] {
    if length_squared(previous) <= 1.0e-4 {
        [0.0; 3]
    } else {
        previous.map(|value| value * 0.86)
    }
}

/// AsyncSwarmFlightMovementExecutor: use a safe local segment and interpolate
/// velocity instead of immediately applying the requested chase speed.
fn move_waypoint(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    waypoint: [f64; 3],
    final_at: [f64; 3],
    speed: f64,
    final_target: bool,
) {
    let mut executor = with_executor(mob.id(), |state| *state);
    let mut moving = false;
    let mut motion = [0.0; 3];
    if speed > 0.0
        && let Some(body) = mob.body()
    {
        let arrival = arrival_distance(body.max[0] - body.min[0]);
        let final_distance = length_squared(offset(final_at, view.position)).sqrt();
        let delta = offset(waypoint, view.position);
        let delta = if final_target {
            local_lookahead(delta)
        } else {
            delta
        };
        let clear =
            |step| crate::flight_route::swarm_motion_clear(world, mob, body, view.position, step);
        if final_distance <= arrival {
            return;
        }
        if clear(delta) {
            // Java leaves velocity untouched for a nearby visible look-ahead.
            if !executor.steer(
                view.motion,
                delta,
                speed,
                final_target.then_some(final_distance),
                arrival,
            ) {
                return;
            }
            moving = true;
        } else {
            crate::flight_route::blocked(mob.id());
            executor.idle();
        }
        // Native collision clips the interpolated velocity against solid blocks,
        // excluding Pellucida through the swarm's registered geometry.
        motion = executor.velocity;
    } else {
        executor = FlightExecutor::default();
    }
    let (yaw, pitch) = if moving {
        executor.rotation(view.yaw, view.pitch)
    } else {
        (view.yaw, view.pitch)
    };
    with_executor(mob.id(), |state| *state = executor);
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW,
        motion,
        yaw,
        ..EntityChange::default()
    });
    if moving {
        mob.set_pitch(pitch);
    }
}

fn attack_bounds(body: EntityBody, radius: f64) -> ([f64; 3], [f64; 3]) {
    (body.min.map(|v| v - radius), body.max.map(|v| v + radius))
}

fn nearby(world: World<'_>, mob: Entity<'_>, body: EntityBody, radius: f64) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return vec![];
    };
    let (min, max) = attack_bounds(body, radius);
    entities
        .entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter(|&id| victim(world, mob, id).is_some())
        .collect()
}

fn impulse(world: World<'_>, id: i32, direction: [f64; 3], retain: f64, strength: f64, up: f64) {
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, id, |target| {
            if let Some(view) = target.view() {
                let motion = add(
                    add(
                        view.motion.map(|v| v * retain),
                        direction.map(|v| v * strength),
                    ),
                    [0.0, up, 0.0],
                );
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..EntityChange::default()
                });
            }
        });
    }
}

fn retreat_point(view: EntityView, center: [f64; 3], target: [f64; 3], distance: f64) -> [f64; 3] {
    let mut away = offset(center, target);
    if length_squared(away) < 1.0e-4 {
        let yaw = f64::from(view.yaw).to_radians();
        let pitch = f64::from(view.pitch).to_radians();
        away = [
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            -yaw.cos() * pitch.cos(),
        ];
    }
    add(
        add(view.position, unit(away).map(|v| v * distance)),
        [0.0, 1.5, 0.0],
    )
}

fn retreat(
    f: &mut Fight,
    member: Member,
    mob: Entity<'_>,
    view: EntityView,
    target: Victim,
    now: u64,
) {
    let distance = if member == Member::Winged { 9.0 } else { 7.0 };
    let center = mob.body().map_or(view.position, |body| {
        std::array::from_fn(|axis| (body.min[axis] + body.max[axis]) * 0.5)
    });
    f.retreat = Some((
        retreat_point(view, center, target.center, distance),
        now + 30,
    ));
    f.attack_window = false;
}

fn stop_action(f: &mut Fight, _now: u64) {
    if matches!(f.action, Some(Action::Charge(..))) {
        f.charge_cooldown = 55;
    }
    f.action = None;
    f.retreat_requested |= std::mem::take(&mut f.swoop_hit);
}

fn continue_melee(
    member: Member,
    active: bool,
    eligible: bool,
    id: i32,
    target: i32,
    now: u64,
) -> bool {
    // Bite and claw call canUse again, renewing their reservation while
    // in reach. An already-running pull only checks that its target lives.
    (member == Member::Winged && active) || (eligible && claim(id, target, now))
}

// All three melee goals call doHurtTarget, which uses the live attack attribute.
fn melee_damage(configured: f32, live: Option<f64>) -> f32 {
    live.map_or(configured, |value| value as f32)
}

// WhettledHornChargeGoal only counts down while the attack window is open.
fn charge_ready(f: &mut Fight, member: Member, attack_window: bool) -> bool {
    if member != Member::Whettled || !attack_window {
        return false;
    }
    if f.charge_cooldown > 0 {
        f.charge_cooldown -= 1;
        return false;
    }
    true
}

fn orbit(f: &mut Fight, member: Member, now: u64) {
    f.orbit_until = now
        + match member {
            Member::Latcher => 30 + random(30),
            Member::Winged => 25 + random(25),
            Member::Whettled => 35 + random(25),
        };
    f.orbit_point = None;
    f.orbit_refresh = now;
    f.attack_window = false;
}

fn approach(f: &mut Fight, now: u64) {
    f.orbit_until = now;
    f.retreat = None;
    f.attack_window = true;
}

fn orbit_slot(world: World<'_>, mob: Entity<'_>, target: i32, body: EntityBody) -> f64 {
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return 0.0;
    };
    let (min, max) = attack_bounds(body, 40.0);
    let members: Vec<_> = entities
        .entities_matching(
            world,
            min,
            max,
            -1,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter(|&id| {
            entities
                .with_entity(world, id, |e| {
                    Member::of(e).is_some()
                        && e.flags() & ENTITY_ALIVE != 0
                        && ai.target(e) == Some(target)
                })
                .unwrap_or(false)
        })
        .collect();
    orbit_angle(members, mob.id())
}

fn orbit_angle(mut members: Vec<i32>, id: i32) -> f64 {
    members.sort_unstable();
    let index = members.iter().position(|&member| member == id).unwrap_or(0);
    index as f64 * std::f64::consts::TAU / members.len().max(1) as f64
}

pub fn clip(id: i32, now: u64) -> Option<&'static str> {
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&id)?
        .clip
        .and_then(|(clip, until)| (now < until).then_some(clip))
}

/// The Nucleus triggers the released spawn action on each successfully summoned member.
pub fn play_spawn_animation(mob: Entity<'_>) {
    if let Some(member) = Member::of(mob) {
        with_fight(mob.id(), |fight| {
            fight.clip = Some(("spawn", tick_count() + member.spawn_ticks()));
        });
    }
}

fn start_clip(
    world: World<'_>,
    mob: Entity<'_>,
    f: &mut Fight,
    clip: &'static str,
    until: u64,
    sound: Option<&str>,
) {
    f.clip = Some((clip, until));
    if cfg!(feature = "original-assets")
        && let (Some(sound), Some(effects), Some(view)) = (sound, crate::EFFECTS.get(), mob.view())
    {
        effects.play_sound(
            world,
            view.position,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.0,
            0.95 + random(101) as f32 / 1000.0,
        );
    }
}

/// The Java bite, pull and claw goals have no movement or look controls.
/// They can run concurrently with pursuit and finish their own attack sequence.
pub fn melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase == goal_phase::STOP {
        with_fight(mob.id(), |f| f.melee_started = None);
        release(mob.id());
        return false;
    }
    let Some(now) = goal_time(mob) else {
        return false;
    };
    let real_now = tick_count();
    let (Some(ai), Some(member), Some(view), Some(body)) =
        (MOB_AI.get(), Member::of(mob), mob.view(), mob.body())
    else {
        return false;
    };
    let Some((id, target)) = ai
        .target(mob)
        .and_then(|id| victim(world, mob, id).map(|v| (id, v)))
    else {
        return false;
    };
    let distance_sq = length_squared(offset(target.view.position, view.position));
    let in_reach = member.in_reach(distance_sq, body.max[0] - body.min[0], target.width);
    let (active, window, swooping) = with_fight(mob.id(), |f| {
        (
            f.melee_started.is_some(),
            f.attack_window,
            committed_swoop(f.action),
        )
    });
    let eligible = window && in_reach && !(member == Member::Winged && PullHits::load(mob).ready());
    if swooping {
        return false;
    }
    match phase {
        goal_phase::CAN_START => return eligible && claim(mob.id(), id, real_now),
        goal_phase::CONTINUE => {
            return continue_melee(member, active, eligible, mob.id(), id, real_now);
        }
        goal_phase::TICK => {}
        _ => return false,
    }
    let mut f = with_fight(mob.id(), std::mem::take);
    let (_, impact, interval, damage) = member.melee();
    let damage = melee_damage(damage, mob.attribute_value("minecraft:attack_damage"));
    if let Some(start) = f.melee_started {
        if now == start + impact {
            let victims = if member == Member::Whettled {
                nearby(world, mob, body, 1.25)
            } else if in_reach {
                vec![id]
            } else {
                vec![]
            };
            let mut hit = false;
            for victim in victims {
                if ai.attack(world, mob, victim, damage) {
                    hit = true;
                }
            }
            if hit && member == Member::Winged {
                let mut pulls = PullHits::load(mob);
                pulls.record();
                pulls.save(mob);
                let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
                if let Some(direction) = pull_direction(center, target.center) {
                    impulse(world, id, direction, 0.25, 0.85, 0.0);
                }
            }
            if hit && member != Member::Latcher {
                release(mob.id());
                f.retreat_requested = true;
            }
        }
        if now >= start + interval {
            f.melee_started = None;
        }
    } else if in_reach {
        f.melee_started = Some(now);
        let (clip, sound) = match member {
            Member::Latcher => (
                if length_squared(view.motion) > 0.003 {
                    "bite_move"
                } else {
                    "bite"
                },
                Some("saintsdragons:latcher_bite"),
            ),
            Member::Winged => ("attack", None),
            Member::Whettled => ("clawattack", Some("saintsdragons:whettled_strike")),
        };
        let clip_ticks = if member == Member::Winged {
            winged_attack_clip_ticks(false)
        } else {
            member.melee_clip_ticks(interval)
        };
        start_clip(world, mob, &mut f, clip, real_now + clip_ticks, sound);
    }
    restore_fight(mob.id(), f);
    false
}

// The released horn clip is 0.7292 seconds (rounded up to a whole server tick).
const WHETTLED_HORN_CLIP_TICKS: u64 = 15;

/// LatcherPursuitGoal and DraconianSwarmCombatMovementGoal.
pub fn combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(member), Some(view)) = (MOB_AI.get(), Member::of(mob), mob.view()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| victim(world, mob, id).map(|v| (id, v)));
    if phase == goal_phase::STOP {
        crate::flight_route::forget(mob.id());
        forget_executor(mob.id());
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
        with_fight(mob.id(), |f| {
            f.attack_window = false;
            f.retreat = None;
            f.pursuit_refresh = 0;
        });
        release(mob.id());
        return false;
    }
    if phase == goal_phase::CAN_START || phase == goal_phase::CONTINUE {
        return target.is_some() && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let Some((id, target)) = target else {
        return false;
    };
    let Some(now) = goal_time(mob) else {
        return false;
    };
    let mut f = with_fight(mob.id(), std::mem::take);
    if phase == goal_phase::START {
        f.retreat = None;
        f.pursuit_refresh = 0;
        if std::mem::take(&mut f.retreat_requested) && member != Member::Latcher {
            retreat(&mut f, member, mob, view, target, now);
            if let Some((at, _)) = f.retreat {
                move_direct(world, mob, view, at, member.speed() * 1.1);
            }
        } else if member == Member::Winged {
            orbit(&mut f, member, now);
            f.orbit_until -= 1;
        } else {
            approach(&mut f, now);
        }
        restore_fight(mob.id(), f);
        return false;
    }
    if phase != goal_phase::TICK {
        restore_fight(mob.id(), f);
        return false;
    }
    ai.look_at(mob, target.center);
    if std::mem::take(&mut f.retreat_requested) && member != Member::Latcher {
        release(mob.id());
        retreat(&mut f, member, mob, view, target, now);
    }
    tick_movement(world, mob, member, view, id, target, now, &mut f);
    restore_fight(mob.id(), f);
    false
}

#[allow(clippy::too_many_arguments)]
fn tick_movement(
    world: World<'_>,
    mob: Entity<'_>,
    member: Member,
    view: EntityView,
    id: i32,
    target: Victim,
    now: u64,
    f: &mut Fight,
) {
    let Some(body) = mob.body() else {
        return;
    };
    let distance_sq = length_squared(offset(target.view.position, view.position));
    let in_reach = member.in_reach(distance_sq, body.max[0] - body.min[0], target.width);
    if let Some((at, until)) = f.retreat {
        if now < until && length_squared(offset(at, view.position)) >= 2.25 {
            f.attack_window = false;
            move_direct(world, mob, view, at, member.speed() * 1.1);
            return;
        }
        if member == Member::Winged {
            f.retreat = None;
            orbit(f, member, now);
        } else {
            approach(f, now);
        }
        return;
    }
    if !f.attack_window && now >= f.orbit_until {
        approach(f, now);
        return;
    }
    if now >= f.orbit_until
        && member != Member::Latcher
        && reserved_by_other(mob.id(), id, tick_count())
    {
        orbit(f, member, now);
        return;
    }
    f.attack_window = now >= f.orbit_until;
    if now < f.orbit_until {
        if now >= f.orbit_refresh
            || waypoint_idle(view.position, f.orbit_point, body.max[0] - body.min[0])
        {
            let angle = target.age as f64 * 0.07 * if id & 1 == 0 { 1.0 } else { -1.0 }
                + orbit_slot(world, mob, id, target.body);
            let (radius, height) = if member == Member::Winged {
                (8.0, 3.0)
            } else {
                (6.0, 1.5)
            };
            f.orbit_point = Some(add(
                target.center,
                [angle.cos() * radius, height, angle.sin() * radius],
            ));
            f.orbit_refresh = now + 10;
        }
        if let Some(at) = f.orbit_point {
            move_toward(world, mob, view, at, member.speed() * 0.85);
        }
    } else {
        let at = pursuit_point(member, target.view, target.body.max[1] - target.body.min[1]);
        if member == Member::Latcher {
            let idle = with_executor(mob.id(), |executor| executor.waypoint.is_none());
            if let Some(at) = latcher_waypoint(f, idle, in_reach, now, at) {
                move_toward(world, mob, view, at, member.speed());
            }
        } else {
            move_direct(world, mob, view, at, member.speed());
        }
    }
}

/// WingedDiveBombGoal and WhettledHornChargeGoal preempt the movement goal.
pub fn swoop(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(member) = Member::of(mob) else {
        return false;
    };
    if phase == goal_phase::STOP {
        with_fight(mob.id(), |f| {
            stop_action(f, tick_count());
            if member == Member::Whettled {
                f.charge_cooldown = 55;
            }
        });
        release(mob.id());
        return false;
    }
    let Some(now) = goal_time(mob) else {
        return false;
    };
    let (Some(ai), Some(view), Some(body)) = (MOB_AI.get(), mob.view(), mob.body()) else {
        return false;
    };
    let Some((id, target)) = ai
        .target(mob)
        .and_then(|id| victim(world, mob, id).map(|v| (id, v)))
    else {
        return false;
    };
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    match phase {
        goal_phase::CAN_START => {
            let (window, ready) = with_fight(mob.id(), |f| {
                let window = f.attack_window;
                (window, charge_ready(f, member, window))
            });
            let distance_sq = length_squared(offset(target.view.position, view.position));
            let eligible = window
                && match member {
                    Member::Whettled => ready && (12.25..=225.0).contains(&distance_sq),
                    Member::Winged => distance_sq <= 256.0 && PullHits::load(mob).ready(),
                    Member::Latcher => false,
                };
            return eligible && claim(mob.id(), id, tick_count());
        }
        goal_phase::START => {
            let action = match member {
                Member::Whettled => Some(Action::Charge(now, None)),
                Member::Winged if PullHits::default().save(mob) => {
                    Some(Action::Dive(now, None, 1.0, 1.0))
                }
                _ => None,
            };
            with_fight(mob.id(), |f| {
                f.attack_window = false;
                f.action = action;
                f.swoop_hit = false;
                if member == Member::Winged {
                    f.winged_attack_direction = [0.0; 3];
                }
            });
            if member == Member::Whettled {
                move_direct(world, mob, view, view.position, 0.0);
            }
            return false;
        }
        goal_phase::CONTINUE => {
            return with_fight(mob.id(), |f| {
                !f.swoop_hit && swoop_continues(f.action, now, center)
            });
        }
        goal_phase::TICK => {}
        _ => return false,
    }
    let mut f = with_fight(mob.id(), std::mem::take);
    if !matches!(f.action, Some(Action::Charge(_, Some(_)))) {
        ai.look_at(mob, target.center);
    }
    tick_swoop(world, mob, view, id, target, now, &mut f);
    restore_fight(mob.id(), f);
    false
}

fn swoop_continues(action: Option<Action>, now: u64, center: [f64; 3]) -> bool {
    match action {
        Some(Action::Charge(start, charge)) => {
            let elapsed = now.saturating_sub(start);
            elapsed < CHARGE_WARNING_TICKS
                || (elapsed < CHARGE_WARNING_TICKS + CHARGE_TRAVEL_TICKS
                    && charge.is_some_and(|charge| {
                        let remaining = offset(charge.destination, center);
                        (0..3)
                            .map(|i| remaining[i] * charge.direction[i])
                            .sum::<f64>()
                            > 0.0
                    }))
        }
        Some(Action::Dive(start, ..)) => {
            now.saturating_sub(start) < DIVE_TRACK_TICKS + DIVE_CURVE_TICKS
        }
        None => false,
    }
}

fn tick_swoop(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    id: i32,
    target: Victim,
    now: u64,
    f: &mut Fight,
) {
    let (Some(ai), Some(body)) = (MOB_AI.get(), mob.body()) else {
        return;
    };
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    match f.action {
        Some(Action::Charge(start, committed)) => {
            let elapsed = now - start;
            if elapsed < CHARGE_WARNING_TICKS {
                move_toward(world, mob, view, view.position, 0.0);
                if elapsed + 1 == CHARGE_WARNING_TICKS {
                    // Commit on the last warning tick; hit detection begins
                    // on the following tick.
                    let charge = Charge::commit(center, target.center, view);
                    move_direct(world, mob, view, charge.destination, 1.5);
                    mob.change(&charge.facing());
                    f.action = Some(Action::Charge(start, Some(charge)));
                }
                return;
            }
            let mut charge =
                committed.unwrap_or_else(|| Charge::commit(center, target.center, view));
            mob.change(&charge.facing());
            let remaining = offset(charge.destination, center);
            if elapsed >= CHARGE_WARNING_TICKS + CHARGE_TRAVEL_TICKS
                || (0..3)
                    .map(|i| remaining[i] * charge.direction[i])
                    .sum::<f64>()
                    <= 0.0
            {
                stop_action(f, now);
                release(mob.id());
                return;
            }
            move_direct(world, mob, view, charge.destination, 1.5);
            mob.change(&charge.facing());
            let hits = nearby(world, mob, body, 0.85);
            let hit = hits
                .iter()
                .find(|&&v| v == id)
                .or(hits.first())
                .copied()
                .filter(|&v| {
                    ai.attack(
                        world,
                        mob,
                        v,
                        crate::dragon_config::damage(
                            "draconian_swarm",
                            "whettled_movehornattack",
                            9.0,
                        ),
                    )
                });
            if charge.should_animate(view.motion, hit.is_some()) {
                start_clip(
                    world,
                    mob,
                    f,
                    "movehornattack",
                    tick_count() + WHETTLED_HORN_CLIP_TICKS,
                    Some("saintsdragons:whettled_strike2"),
                );
            }
            f.action = Some(Action::Charge(start, Some(charge)));
            if let Some(v) = hit {
                impulse(world, v, charge.direction, 0.2, 1.25, 0.16);
                f.swoop_hit = true;
            }
        }
        Some(Action::Dive(
            start,
            committed,
            mut horizontal_correction,
            mut vertical_correction,
        )) => {
            let mut view = view;
            let elapsed = now - start;
            if elapsed < DIVE_TRACK_TICKS {
                let away = dive_unit(dive_horizontal(
                    [
                        center[0] - target.center[0],
                        0.0,
                        center[2] - target.center[2],
                    ],
                    view,
                    true,
                ));
                move_direct(
                    world,
                    mob,
                    view,
                    add(add(target.center, away.map(|v| v * 3.0)), [0.0, 6.0, 0.0]),
                    0.85,
                );
                return;
            }
            // WingedDiveBombGoal: eight setup ticks and 21 curve ticks.
            let Some(frame) = dive_curve_frame(elapsed) else {
                f.action = None;
                release(mob.id());
                return;
            };
            let difference = offset(target.center, center);
            let horizontal = [difference[0], 0.0, difference[2]];
            let mut direction = if let Some(direction) = committed {
                direction
            } else {
                let approach = dive_horizontal(horizontal, view, false);
                horizontal_correction = (0.1 * length_squared(approach).sqrt()).min(1.8);
                vertical_correction = (0.09 * difference[1].abs()).min(2.0);
                // Java commits the dive with clearWaypoint(), resetting the
                // executor and the entity's velocity before steering the arc.
                move_direct(world, mob, view, view.position, 0.0);
                view.motion = [0.0; 3];
                start_clip(
                    world,
                    mob,
                    f,
                    "attack2",
                    tick_count() + winged_attack_clip_ticks(true),
                    None,
                );
                dive_unit(approach)
            };
            if frame < 0.55 && length_squared(horizontal) > 0.0001 {
                direction = dive_unit(add(
                    direction.map(|v| v * 0.82),
                    unit(horizontal).map(|v| v * 0.18),
                ));
                horizontal_correction += 0.18
                    * ((0.1 * length_squared(horizontal).sqrt()).min(1.8) - horizontal_correction);
            }
            f.action = Some(Action::Dive(
                start,
                Some(direction),
                horizontal_correction,
                vertical_correction,
            ));
            let forward = (horizontal_correction * 1.4 * (1.0 - (2.0 * (frame - 1.0)).exp()))
                .clamp(0.08, 1.85);
            let mut vertical = (vertical_correction
                * -1.35
                * ((frame / 0.8).min(1.0) * std::f64::consts::PI).cos())
            .clamp(-1.45, 0.95);
            if view.position[1] <= target.view.position[1] + 0.45 {
                vertical = vertical.max(0.35);
            } else if vertical < 0.0
                && !mob.body().is_some_and(|body| {
                    clear_body(world, mob, view.position, body, [0.0, vertical * 1.5, 0.0])
                })
            {
                vertical = 0.45;
            }
            let velocity = add(direction.map(|v| v * forward), [0.0, vertical, 0.0]);
            let speed = length_squared(velocity).sqrt();
            f.winged_attack_direction = dive_attack_direction(f.winged_attack_direction, velocity);
            if speed >= 0.01 {
                move_direct(
                    world,
                    mob,
                    view,
                    add(view.position, f.winged_attack_direction.map(|v| v * 8.0)),
                    speed,
                );
            }
            let hits = nearby(world, mob, body, 0.85);
            let hit = hits
                .iter()
                .find(|&&v| v == id)
                .or(hits.first())
                .copied()
                .filter(|&v| {
                    ai.attack(
                        world,
                        mob,
                        v,
                        crate::dragon_config::damage("draconian_swarm", "winged_attack2", 2.025),
                    )
                });
            if let Some(v) = hit {
                impulse(world, v, f.winged_attack_direction, 0.25, 0.9, 0.12);
                f.swoop_hit = true;
            }
        }
        None => {}
    }
}

pub fn wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase == goal_phase::STOP {
        let unfinished = with_executor(mob.id(), |executor| executor.waypoint.is_some());
        forget_course(mob.id());
        if unfinished {
            forget_executor(mob.id());
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
        }
        return false;
    }
    let (Some(view), Some(ai), Some(member)) = (mob.view(), MOB_AI.get(), Member::of(mob)) else {
        return false;
    };
    if ai.target(mob).is_some() {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if with_executor(mob.id(), |executor| executor.waypoint.is_some())
            || random(WANDER_INTERVAL) != 0
        {
            return false;
        }
        let Some(at) = destination(world, mob, view.position, view.yaw) else {
            return false;
        };
        let mut locked = COURSES.lock().unwrap_or_else(PoisonError::into_inner);
        let courses = locked.get_or_insert_default();
        courses.insert(mob.id(), Course { at });
        return true;
    }
    let course = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|courses| courses.get(&mob.id()))
        .copied();
    let Some(course) = course else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return with_executor(mob.id(), |executor| executor.waypoint.is_some());
    }
    if phase != goal_phase::START {
        return false;
    }
    let speed = match member {
        Member::Latcher => 0.34,
        Member::Winged => 0.43,
        Member::Whettled => 0.38,
    };
    move_toward(world, mob, view, course.at, speed);
    true
}

fn needs_return(position: [f64; 3], center: [f64; 3]) -> bool {
    length_squared(offset(position, center)) > 20.0_f64.powi(2)
}

fn return_point(center: [f64; 3], angle: f64, radius: f64, height: f64) -> [f64; 3] {
    add(center, [angle.cos() * radius, height, angle.sin() * radius])
}

fn return_destination(
    world: World<'_>,
    mob: Entity<'_>,
    from: [f64; 3],
    center: [f64; 3],
) -> Option<[f64; 3]> {
    let body = mob.body()?;
    let roll = || random(1 << 24) as f64 / (1 << 24) as f64;
    let at = return_point(
        center,
        roll() * std::f64::consts::TAU,
        10.0 + roll() * 6.0,
        3.0 + roll() * 4.0,
    );
    clear_body(world, mob, from, body, offset(at, from)).then_some(at)
}

fn destination(world: World<'_>, mob: Entity<'_>, from: [f64; 3], yaw: f32) -> Option<[f64; 3]> {
    let body = mob.body()?;
    for _ in 0..4 {
        let heading = f64::from(yaw).to_radians() + (random(181) as f64 - 90.0).to_radians();
        let distance = (4 + random(13)) as f64;
        let delta = [
            -heading.sin() * distance,
            random(17) as f64 - 8.0,
            heading.cos() * distance,
        ];
        let at = add(from, delta);
        if world.fluid_id(cell(at)).as_deref() != Some("minecraft:empty") {
            continue;
        }
        if clear_body(world, mob, from, body, delta) {
            return Some(at);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dying_swarm_stops_motion_and_releases_attack() {
        let id = -305;
        let target = -306;
        assert!(claim(id, target, 0));
        with_executor(id, |executor| executor.velocity = [1.0, 0.5, 0.0]);
        let change = death_motion(id);
        assert_eq!(change.mask, SET_MOTION);
        assert!(length_squared(change.motion) < 1e-9);
        assert!(claim(-307, target, 1));
        assert!(length_squared(with_executor(id, |executor| executor.velocity)) < 1e-9);
        forget(id);
        release(-307);
    }

    #[test]
    fn clearing_invalid_target_closes_attack_window_and_frees_reservation() {
        let id = -308;
        let target = -309;
        assert!(claim(id, target, 0));
        with_fight(id, |f| {
            f.attack_window = true;
            f.unseen_since = Some(1);
        });
        clear_attack_window(id);
        assert!(with_fight(id, |f| !f.attack_window && f.unseen_since.is_none()));
        assert!(claim(-310, target, 2));
        forget(id);
        release(-310);
    }

    #[test]
    fn released_idle_goal_priorities_and_range() {
        assert_eq!(
            NATIVE_IDLE_GOALS,
            [
                (native_goal_kind::SWIM, 0, 1.0, ""),
                (native_goal_kind::LOOK_AT_ENTITY, 8, 8.0, "minecraft:player"),
                (native_goal_kind::LOOK_AROUND, 9, 1.0, ""),
            ]
        );
    }

    #[test]
    fn ordinary_swarm_goals_use_entity_age_and_selector_parity() {
        assert_eq!(goal_clock(1, 2), Some(0));
        assert_eq!(goal_clock(2, 2), Some(1));
        assert_eq!(goal_clock(3, 2), None);
        assert_eq!(goal_clock(4, 2), Some(2));
        assert_eq!(goal_clock(1, 3), Some(1));
        assert_eq!(goal_clock(2, 3), None);
        assert_eq!(goal_clock(3, 3), Some(2));
        assert_eq!(goal_clock(5, 3), Some(3));
    }

    #[test]
    fn native_sensing_and_retaliation_use_distinct_visibility_memory() {
        let valid = target_flag::VALID | target_flag::CAN_ATTACK;
        assert!(target_permitted(Some(valid)));
        assert!(!target_permitted(Some(target_flag::VALID)));
        assert!(target_seen(
            Some(valid | target_flag::LINE_OF_SIGHT),
            || false
        ));
        assert!(!target_seen(Some(valid), || true));
        assert!(target_seen(None, || true));
        let mut since = None;
        assert!(!unseen_expired(&mut since, 10, false, false));
        assert!(!unseen_expired(&mut since, 70, false, false));
        assert!(unseen_expired(&mut since, 71, false, false));
        assert!(!unseen_expired(&mut since, 310, false, true));
        assert!(unseen_expired(&mut since, 311, false, true));
        assert!(!unseen_expired(&mut since, 312, true, true));
        assert_eq!(since, None);
    }

    #[test]
    fn direct_swarm_lookahead_and_idle_drag_match_release() {
        assert_eq!(local_lookahead([0.0, 0.0, 3.0]), [0.0, 0.0, 3.0]);
        assert_eq!(local_lookahead([0.0, 0.0, 8.0]), [0.0, 0.0, 4.0]);
        assert_eq!(idle_motion([0.005, 0.0, 0.0]), [0.0; 3]);
        assert_eq!(idle_motion([1.0, 0.0, -1.0]), [0.86, 0.0, -0.86]);
    }

    #[test]
    fn flight_executor_retains_its_smoothed_velocity_and_limits_rotation() {
        let mut executor = FlightExecutor::default();
        executor.steer([0.0; 3], [1.0, 1.0, 0.0], 1.0, None, 1.0);
        let first = executor.velocity;
        executor.steer([0.0; 3], [1.0, 1.0, 0.0], 1.0, None, 1.0);
        assert!(executor.velocity[0] > first[0]);
        assert!(executor.velocity[1] > first[1]);
        assert_eq!(executor.rotation(0.0, 0.0), (-7.0, -4.0));
        let last = executor.velocity;
        executor.idle();
        assert_eq!(executor.velocity, last.map(|value| value * 0.86));
        assert_eq!(turn_toward(179.0, -179.0, 7.0), 181.0);
    }

    #[test]
    fn flight_executor_keeps_momentum_for_close_nodes_and_clips_only_in_physics() {
        let mut executor = FlightExecutor::default();
        assert!(executor.steer([0.5, -0.25, 0.0], [0.0, 0.0, 2.0], 0.4, None, 1.0));
        for (actual, expected) in executor.velocity.into_iter().zip([0.42, -0.22, 0.064]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let previous = executor.velocity;
        assert!(!executor.steer([0.0; 3], [0.05, 0.0, 0.0], 0.4, None, 1.0));
        assert_eq!(executor.velocity, previous);
        executor.idle();
        for (actual, expected) in executor
            .velocity
            .into_iter()
            .zip(previous.map(|v| v * 0.86))
        {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn pursuit_uses_species_height_and_velocity_prediction() {
        let target = EntityView {
            position: [10.0, 20.0, 30.0],
            motion: [0.5, -0.25, -1.0],
            ..EntityView::default()
        };
        assert_eq!(
            pursuit_point(Member::Latcher, target, 4.0),
            [11.0, 21.75, 28.0]
        );
        assert_eq!(
            pursuit_point(Member::Winged, target, 4.0),
            [11.5, 21.95, 27.0]
        );
        assert_eq!(
            pursuit_point(Member::Whettled, target, 4.0),
            [11.0, 21.95, 28.0]
        );
    }

    #[test]
    fn latcher_keeps_its_active_waypoint_until_refresh_or_arrival() {
        let mut fight = Fight::default();
        let first = [5.0, 0.0, 0.0];
        let next = [6.0, 0.0, 0.0];
        assert_eq!(
            latcher_waypoint(&mut fight, true, false, 10, first),
            Some(first)
        );
        assert_eq!(latcher_waypoint(&mut fight, false, true, 17, next), None);
        assert_eq!(
            latcher_waypoint(&mut fight, false, true, 18, next),
            Some(next)
        );
        assert_eq!(latcher_waypoint(&mut fight, true, true, 19, next), None);
        assert_eq!(
            latcher_waypoint(&mut fight, true, false, 20, first),
            Some(first)
        );
        // The controller may have cleared its waypoint while the goal was off tick.
        assert_eq!(
            latcher_waypoint(&mut fight, true, false, 21, next),
            Some(next)
        );
    }

    #[test]
    fn swarm_melee_uses_live_attack_damage_with_configured_fallback() {
        for member in [Member::Latcher, Member::Winged, Member::Whettled] {
            let (_, _, _, configured) = member.melee();
            assert!((melee_damage(configured, Some(6.5)) - 6.5).abs() < 1e-6);
            assert!((melee_damage(configured, None) - configured).abs() < 1e-6);
        }
    }

    #[test]
    fn latcher_bite_clip_ends_before_the_next_attack() {
        let id = i32::MIN + 17;
        let (_, _, interval, _) = Member::Latcher.melee();
        for name in ["bite", "bite_move"] {
            with_fight(id, |f| {
                f.clip = Some((name, 100 + Member::Latcher.melee_clip_ticks(interval)));
            });
            assert_eq!(clip(id, 107), Some(name));
            assert_eq!(clip(id, 108), None);
        }
        assert_eq!(interval, 12);
        forget(id);
    }

    #[test]
    fn swarm_waypoint_arrival_and_final_only_slowdown_match_java() {
        assert!((arrival_distance(1.75) - 1.4).abs() < 1e-9);
        assert!((arrival_distance(1.5) - 1.2).abs() < 1e-9);
        assert_eq!(arrival_distance(0.5), 1.0);
        let motion = waypoint_motion([0.0; 3], [1.0, 0.0, 0.0], 1.0, None, 1.2);
        assert_eq!(motion, [0.16, 0.0, 0.0]);
        let slowed = waypoint_motion([0.0; 3], [1.0, 0.0, 0.0], 1.0, Some(1.5), 1.2);
        assert_eq!(slowed, [0.08, 0.0, 0.0]);
        assert_eq!(
            waypoint_motion([0.0; 3], [0.0, 1.0, 0.0], 1.0, None, 1.2),
            [0.0, 0.12, 0.0]
        );
    }

    #[test]
    fn summoned_swarm_spawn_clips_use_release_durations() {
        for (id, member, expected) in [
            (i32::MIN + 1, Member::Latcher, 20),
            (i32::MIN + 2, Member::Winged, 20),
            (i32::MIN + 3, Member::Whettled, 15),
        ] {
            assert_eq!(member.spawn_ticks(), expected);
            with_fight(id, |fight| {
                fight.clip = Some(("spawn", 100 + member.spawn_ticks()));
            });
            assert_eq!(clip(id, 100 + expected - 1), Some("spawn"));
            assert_eq!(clip(id, 100 + expected), None);
            forget(id);
        }
    }

    #[test]
    fn winged_one_shot_clips_expire_at_the_asset_lengths() {
        let id = i32::MIN + 20;
        for (name, swoop, expected_ticks) in [("attack", false, 10), ("attack2", true, 20)] {
            with_fight(id, |fight| {
                fight.clip = Some((name, 100 + winged_attack_clip_ticks(swoop)));
            });
            assert_eq!(clip(id, 100 + expected_ticks - 1), Some(name));
            assert_eq!(clip(id, 100 + expected_ticks), None);
        }
        forget(id);
    }

    #[test]
    fn winged_pull_hits_survive_reload_and_clamp_like_java() {
        let mut hits = PullHits::default();
        hits.record();
        let bytes = fastnbt::to_bytes(&hits).unwrap();
        let mut reloaded = PullHits::decode(&bytes);
        assert!(!reloaded.ready());
        reloaded.record();
        reloaded.record();
        assert_eq!(reloaded.count, 2);
        assert!(PullHits::decode(&fastnbt::to_bytes(&reloaded).unwrap()).ready());
        assert!(!PullHits::decode(&fastnbt::to_bytes(&PullHits { count: -1 }).unwrap()).ready());
        assert_eq!(
            PullHits::decode(&fastnbt::to_bytes(&PullHits { count: 99 }).unwrap()).count,
            2
        );
        assert!(!PullHits::decode(&fastnbt::to_bytes(&PullHits::default()).unwrap()).ready());
    }

    #[test]
    fn stopping_movement_does_not_cancel_independent_melee_animation() {
        let mut fight = Fight {
            melee_started: Some(10),
            action: Some(Action::Charge(12, None)),
            ..Fight::default()
        };
        stop_action(&mut fight, 15);
        assert!(fight.action.is_none());
        assert_eq!(fight.melee_started, Some(10));
    }

    #[test]
    fn successful_swoop_requests_retreat_only_when_goal_stops() {
        let mut fight = Fight {
            action: Some(Action::Dive(10, None, 1.0, 1.0)),
            swoop_hit: true,
            ..Fight::default()
        };
        assert!(!fight.retreat_requested);
        assert!(committed_swoop(fight.action));
        stop_action(&mut fight, 15);
        assert!(fight.retreat_requested);
        assert!(!fight.swoop_hit);
        assert!(fight.action.is_none());
        fight.retreat_requested = false;
        stop_action(&mut fight, 16);
        assert!(!fight.retreat_requested);
    }

    #[test]
    fn precise_whettled_resumes_approach_after_retreat() {
        let mut fight = Fight::default();
        orbit(&mut fight, Member::Whettled, 100);
        assert!((135..160).contains(&fight.orbit_until));
        assert!(!fight.attack_window);
        fight.retreat = Some(([1.0; 3], 180));
        approach(&mut fight, 170);
        assert!(fight.attack_window);
        assert_eq!(fight.orbit_until, 170);
        assert!(fight.retreat.is_none());
    }

    #[test]
    fn dive_sequence_has_eight_setup_and_twenty_one_curve_ticks() {
        assert_eq!(dive_curve_frame(0), None);
        assert_eq!(dive_curve_frame(7), None);
        assert_eq!(dive_curve_frame(8), Some(0.0));
        assert_eq!(dive_curve_frame(28), Some(20.0 / 21.0));
        assert_eq!(dive_curve_frame(29), None);
        assert!(committed_swoop(Some(Action::Dive(0, None, 1.0, 1.0))));
        assert!(committed_swoop(Some(Action::Charge(0, None))));
        assert!(!committed_swoop(None));
        assert!(swoop_continues(
            Some(Action::Dive(10, None, 1.0, 1.0)),
            38,
            [0.0; 3]
        ));
        assert!(!swoop_continues(
            Some(Action::Dive(10, None, 1.0, 1.0)),
            39,
            [0.0; 3]
        ));
        let charge = Charge::commit([0.0; 3], [0.0, 0.0, 3.0], EntityView::default());
        assert!(swoop_continues(
            Some(Action::Charge(10, Some(charge))),
            22,
            [0.0; 3]
        ));
        assert!(!swoop_continues(
            Some(Action::Charge(10, Some(charge))),
            22,
            charge.destination
        ));
        assert!(!swoop_continues(
            Some(Action::Charge(10, Some(charge))),
            46,
            [0.0; 3]
        ));
    }

    #[test]
    fn winged_pull_preserves_motion_when_centers_nearly_overlap() {
        assert_eq!(pull_direction([0.0; 3], [0.0; 3]), None);
        assert_eq!(pull_direction([0.005, 0.0, 0.0], [0.0; 3]), None);
        assert_eq!(
            pull_direction([0.0, 3.0, 4.0], [0.0; 3]),
            Some([0.0, 0.6, 0.8])
        );
    }

    #[test]
    fn winged_dive_hit_retains_last_direction_without_a_new_waypoint() {
        let initial = [0.0; 3];
        let stationary = [0.0; 3];
        assert_eq!(dive_attack_direction(initial, stationary), initial);
        let direction = dive_attack_direction(initial, [3.0, 4.0, 0.0]);
        for (actual, expected) in direction.into_iter().zip([0.6, 0.8, 0.0]) {
            assert!((actual - expected).abs() < 1.0e-9);
        }
        let retained = dive_attack_direction(direction, [0.001, 0.0, 0.0]);
        for (actual, expected) in retained.into_iter().zip(direction) {
            assert!((actual - expected).abs() < 1.0e-9);
        }
    }

    #[test]
    fn dive_alignment_falls_back_to_look_in_each_phase() {
        let view = EntityView {
            yaw: 90.0,
            pitch: 60.0,
            ..EntityView::default()
        };
        let approach = dive_horizontal([0.0; 3], view, false);
        let away = dive_horizontal([0.0; 3], view, true);
        assert!((approach[0] + 0.5).abs() < 1.0e-10);
        assert!((away[0] - 0.5).abs() < 1.0e-10);
        assert!((dive_unit(approach)[0] + 1.0).abs() < 1.0e-10);
        assert_eq!(
            dive_horizontal([2.0, 0.0, 3.0], view, false),
            [2.0, 0.0, 3.0]
        );
        assert_eq!(dive_unit([0.0; 3]), [0.0; 3]);
    }

    #[test]
    fn retreat_uses_body_centers_and_reverses_look_if_overlapping() {
        let view = EntityView {
            position: [0.0, 10.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
            ..EntityView::default()
        };
        assert_eq!(
            retreat_point(view, [0.0, 11.0, 0.0], [0.0, 12.0, 0.0], 7.0),
            [0.0, 4.5, 0.0]
        );
        assert_eq!(
            retreat_point(view, [0.0, 11.0, 0.0], [0.0, 11.0, 0.0], 9.0),
            [0.0, 11.5, -9.0]
        );
    }

    #[test]
    fn swarm_clearance_ignores_only_pellucida_in_shifted_body() {
        let body = EntityBody {
            min: [0.25, 0.0, 0.25],
            max: [1.75, 1.5, 1.75],
            ..EntityBody::default()
        };
        let delta = [1.0, 0.0, 0.0];
        let pellucida = Pos { x: 1, y: 0, z: 0 };
        let stone = Pos { x: 2, y: 1, z: 1 };
        let state = |pos| Some(if pos == pellucida { 42 } else { 43 });
        let shapes = |pos| Some(pos != pellucida);
        assert!(clear_body_with(body, delta, Some(42), shapes, state));
        assert!(!clear_body_with(body, delta, None, shapes, state));
        assert!(!clear_body_with(
            body,
            delta,
            Some(42),
            |pos| Some(pos != pellucida && pos != stone),
            state,
        ));
        assert!(!clear_body_with(
            body,
            delta,
            Some(42),
            |pos| (pos != stone).then_some(pos != pellucida),
            state,
        ));
    }

    #[test]
    fn full_draconian_set_pacifies_unless_last_attacker() {
        let full = [
            "saintsdragons:draconian_helmet",
            "saintsdragons:draconian_chestplate",
            "saintsdragons:draconian_leggings",
            "saintsdragons:draconian_boots",
        ]
        .map(str::to_owned);
        assert!(neutral_to_armor(Some(full.clone()), false));
        assert!(!neutral_to_armor(Some(full.clone()), true));
        for slot in 0..4 {
            let mut partial = full.clone();
            partial[slot] = "minecraft:air".to_owned();
            assert!(!neutral_to_armor(Some(partial), false));
        }
        assert!(!neutral_to_armor(None, false));
    }

    #[test]
    fn released_melee_reach_and_timing() {
        assert!(Member::Latcher.in_reach(2.425_f64.powi(2), 1.75, 0.6));
        assert!(!Member::Latcher.in_reach(2.426_f64.powi(2), 1.75, 0.6));
        assert!(!Member::Latcher.in_reach(2.425_f64.powi(2), 1.0, 0.6));
        assert_eq!(Member::Winged.melee(), (1.75, 5, 16, 1.5));
        assert_eq!(Member::Whettled.melee(), (2.5, 5, 18, 4.0));
    }

    #[test]
    fn whettled_attack_clips_end_before_attack_intervals() {
        let (_, _, interval, _) = Member::Whettled.melee();
        assert_eq!(interval, 18);
        assert_eq!(Member::Whettled.melee_clip_ticks(interval), 15);
        assert_eq!(WHETTLED_HORN_CLIP_TICKS, 15);
        assert_eq!(Member::Winged.melee_clip_ticks(16), 16);
    }

    #[test]
    fn whettled_faces_target_during_retreat_and_wraps_turns() {
        let view = EntityView {
            yaw: 170.0,
            head_yaw: 160.0,
            body_yaw: 140.0,
            motion: [0.0, 0.0, 1.0],
            ..EntityView::default()
        };
        let facing = whettled_target_facing(view, [0.0, 0.0, -5.0]);
        assert!((facing.yaw - 180.0).abs() < 1e-5);
        assert!((facing.head_yaw - 180.0).abs() < 1e-5);
        assert!((facing.body_yaw - 158.0).abs() < 1e-5);
        let facing = whettled_target_facing(view, [5.0, 0.0, 0.0]);
        assert!((facing.yaw - 184.0).abs() < 1e-5);
        assert!((facing.head_yaw - 184.0).abs() < 1e-5);
        let facing = whettled_target_facing(view, [0.0, 5.0, 0.0]);
        assert!((facing.yaw - view.yaw).abs() < 1e-5);
        assert!((facing.head_yaw - view.head_yaw).abs() < 1e-5);
    }

    #[test]
    fn horn_charge_locks_look_and_waits_for_forward_motion_or_hit() {
        let view = EntityView {
            yaw: 90.0,
            pitch: 0.0,
            ..EntityView::default()
        };
        let mut charge = Charge::commit([0.0; 3], [0.0; 3], view);
        assert!((charge.direction[0] + 1.0).abs() < 1e-9);
        assert!((charge.destination[0] + 7.0).abs() < 1e-9);
        assert!((charge.facing().yaw - 90.0).abs() < 1e-5);
        assert!(!charge.should_animate([0.0; 3], false));
        assert!(!charge.should_animate([1.0, 0.0, 0.0], false));
        assert!(!charge.should_animate([-0.21, 0.0, 0.0], false));
        assert!(charge.should_animate([-0.22, 0.0, 0.0], false));
        assert!(!charge.should_animate([-1.5, 0.0, 0.0], true));
        let mut charge = Charge::commit([0.0; 3], [0.0, 0.0, 4.0], view);
        assert!(charge.should_animate([0.0; 3], true));
        let mut fight = Fight {
            action: Some(Action::Charge(10, Some(charge))),
            ..Fight::default()
        };
        stop_action(&mut fight, 15);
        assert!(fight.action.is_none());
        assert_eq!(fight.charge_cooldown, 55);
    }

    #[test]
    fn horn_charge_cooldown_counts_only_open_attack_windows() {
        let mut fight = Fight {
            charge_cooldown: 55,
            ..Fight::default()
        };
        for _ in 0..100 {
            assert!(!charge_ready(&mut fight, Member::Whettled, false));
        }
        assert_eq!(fight.charge_cooldown, 55);
        for _ in 0..55 {
            assert!(!charge_ready(&mut fight, Member::Whettled, true));
        }
        assert!(charge_ready(&mut fight, Member::Whettled, true));
        assert!(!charge_ready(&mut fight, Member::Winged, true));
    }

    #[test]
    fn swarm_area_attacks_inflate_actual_non_cubic_body() {
        let body = EntityBody {
            min: [1.0, 5.0, 2.0],
            max: [2.5, 7.5, 3.5],
            ..EntityBody::default()
        };
        assert_eq!(
            attack_bounds(body, 1.25),
            ([-0.25, 3.75, 0.75], [3.75, 8.75, 4.75])
        );
        let (min, max) = attack_bounds(body, 0.85);
        assert!((min[1] - 4.15).abs() < 1e-9);
        assert!((max[1] - 8.35).abs() < 1e-9);
    }

    #[test]
    fn orbit_slots_sort_members_and_do_not_count_absent_members() {
        assert_eq!(
            orbit_angle(vec![30, 10, 20], 20),
            std::f64::consts::TAU / 3.0
        );
        assert_eq!(orbit_angle(vec![30, 10], 20), 0.0);
        assert_eq!(orbit_angle(vec![], 20), 0.0);
    }

    #[test]
    fn reservations_expire_and_release() {
        assert!(claim(-101, -102, 0));
        assert!(!claim(-103, -102, 79));
        assert!(claim(-103, -102, 80));
        release(-103);
        assert!(claim(-101, -102, 81));
        release(-101);
    }

    #[test]
    fn only_bite_and_claw_renew_the_active_attack_reservation() {
        let attacker = -401;
        let target = -402;
        let other = -403;
        assert!(claim(attacker, target, 0));
        assert!(continue_melee(
            Member::Latcher,
            true,
            true,
            attacker,
            target,
            12
        ));
        assert!(!claim(other, target, 80));
        assert!(!continue_melee(
            Member::Latcher,
            true,
            false,
            attacker,
            target,
            81
        ));
        assert!(continue_melee(
            Member::Winged,
            true,
            false,
            attacker,
            target,
            90
        ));
        assert!(claim(other, target, 92));
        assert!(!continue_melee(
            Member::Whettled,
            true,
            true,
            attacker,
            target,
            93
        ));
        release(other);
        release(attacker);
    }

    #[test]
    fn encounter_return_uses_three_dimensional_leash_and_inner_orbit() {
        let center = [100.5, 60.5, -10.5];
        assert!(!needs_return(add(center, [20.0, 0.0, 0.0]), center));
        assert!(needs_return(add(center, [20.0, 1.0, 0.0]), center));
        assert!(needs_return(add(center, [0.0, 21.0, 0.0]), center));
        for angle in [0.0, 1.0, std::f64::consts::PI] {
            let at = return_point(center, angle, 16.0, 7.0);
            assert!(!needs_return(at, center));
            assert!((offset(at, center)[0].hypot(offset(at, center)[2]) - 16.0).abs() < 1e-9);
            assert_eq!(at[1] - center[1], 7.0);
        }
    }

    #[test]
    fn accepted_hit_releases_reservation_and_survives_fight_writeback() {
        let attacker = -201;
        let target = -202;
        let other = -203;
        assert!(claim(attacker, target, 0));
        let fight = with_fight(attacker, std::mem::take);
        request_retreat(attacker);
        assert!(claim(other, target, 1));
        restore_fight(attacker, fight);
        assert!(with_fight(attacker, |f| std::mem::take(
            &mut f.retreat_requested
        )));
        assert!(!with_fight(attacker, |f| f.retreat_requested));
        release(other);
        forget(attacker);
    }
}
