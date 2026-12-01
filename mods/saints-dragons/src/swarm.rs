//! Suspended wandering and combat for released Draconian Swarm members.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::CollisionBox,
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityBody, EntityChange, EntityView,
        SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::goal_phase,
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
pub const MEMBERS: [(&str, f64); 3] = [("latcher", 4.0), ("winged", 1.5), ("whettled", 4.0)];
const WANDER_INTERVAL: u64 = 32;
const LOOK_AHEAD: f64 = 4.0;

/// AsyncDragonPathfinder.calculateSwarmFlyingPathAsync ignores Pellucida.
/// Native geometry already exempts Pellucida from swarm collision; empty-context
/// block shapes need the same exemption in our route probes.
fn clear_body(world: World<'_>, body: EntityBody, offset: [f64; 3]) -> bool {
    let pellucida = CONTENT
        .get()
        .and_then(|content| content.state("saintsdragons:draconian_pellucida"));
    clear_body_with(
        body,
        offset,
        pellucida,
        |pos| world.collision_shape(pos),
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
    mut shapes: impl FnMut(Pos) -> Option<Vec<CollisionBox>>,
    mut state: impl FnMut(Pos) -> Option<u32>,
) -> bool {
    let lower = add(body.min, offset);
    let upper = add(body.max, offset);
    let min = cell(lower);
    let max = cell(upper.map(|v| v - 1.0e-5));
    (min.x..=max.x).all(|x| {
        (min.y..=max.y).all(|y| {
            (min.z..=max.z).all(|z| {
                let pos = Pos { x, y, z };
                shapes(pos).is_some_and(|boxes| {
                    let at = [f64::from(x), f64::from(y), f64::from(z)];
                    !boxes.iter().any(|shape| {
                        (0..3).all(|i| {
                            at[i] + shape.min[i] < upper[i] && at[i] + shape.max[i] > lower[i]
                        })
                    }) || pellucida.is_some_and(|id| state(pos) == Some(id))
                })
            })
        })
    })
}

#[derive(Clone, Copy)]
struct Course {
    at: [f64; 3],
    until: u64,
    returning: bool,
}

impl Course {
    fn arrived(self, position: [f64; 3], arrival: f64) -> bool {
        length_squared(offset(self.at, position)) <= arrival * arrival
    }
}

static COURSES: Mutex<Option<HashMap<i32, Course>>> = Mutex::new(None);

#[derive(Clone, Copy, Default)]
struct FlightMotion {
    velocity: [f64; 3],
    direction: [f64; 3],
}

static MOTIONS: Mutex<Option<HashMap<i32, FlightMotion>>> = Mutex::new(None);

fn with_motion<T>(id: i32, f: impl FnOnce(&mut FlightMotion) -> T) -> T {
    f(MOTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(id)
        .or_default())
}

fn forget_motion(id: i32) {
    if let Some(motions) = MOTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        motions.remove(&id);
    }
}

pub fn damage(name: &str) -> Option<f64> {
    MEMBERS
        .iter()
        .find_map(|(member, damage)| (*member == name).then_some(*damage))
}

pub fn forget(id: i32) {
    let _ = forget_course(id);
    forget_motion(id);
    let mut all = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fights) = all.as_mut() {
        fights.remove(&id);
    }
    drop(all);
    release(id);
}

fn forget_course(id: i32) -> Option<Course> {
    crate::flight_route::forget(id);
    COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|courses| courses.remove(&id))
}

pub fn hover(mob: Entity<'_>, motion: [f64; 3]) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    let active = COURSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|courses| courses.contains_key(&mob.id()));
    if !active && MOB_AI.get().and_then(|ai| ai.target(mob)).is_none() {
        let desired = with_motion(mob.id(), FlightMotion::idle);
        if desired != motion {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: desired,
                ..EntityChange::default()
            });
        }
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

    fn in_reach(self, distance_sq: f64, width: f64) -> bool {
        distance_sq <= (self.width() * 0.5 + width * 0.5 + self.melee().0).powi(2)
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
    age: Option<i32>,
    width: f64,
    height: f64,
    center: [f64; 3],
    eye: [f64; 3],
}

fn victim(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<Victim> {
    ENTITIES.get()?.with_entity(world, id, |target| {
        if !can_hit(mob, target) {
            return None;
        }
        let body = target.body()?;
        let view = target.view()?;
        let eye = add(view.position, [0.0, target.eye_height()?, 0.0]);
        Some(Victim {
            view,
            age: target.age(),
            width: body.max[0] - body.min[0],
            height: body.max[1] - body.min[1],
            center: std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5),
            eye,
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

/// HurtByTargetGoal, followed by players, then other living entities.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(entities), Some(view), Some(eye_height)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), mob.eye_height())
    else {
        return false;
    };
    let origin = view.position;
    let eye = add(origin, [0.0, eye_height, 0.0]);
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
            .filter(|v| eligible(*v))
            .map(|v| (id, v))
    });
    let last = ai.last_hurt_by(mob);
    let new_hurt = last.is_some_and(|(_, stamp)| {
        with_fight(mob.id(), |f| f.last_hurt.replace(stamp) != Some(stamp))
    });
    if new_hurt
        && let Some((id, _)) = last
        && victim(world, mob, id).is_some_and(eligible)
    {
        ai.set_target(world, mob, Some(id));
        with_fight(mob.id(), |f| f.unseen_since = None);
        return false;
    }
    let now = tick_count();
    let scan = (now + mob.id() as u64).is_multiple_of(10);
    if let Some((id, v)) = current {
        if last.is_some_and(|(attacker, _)| attacker == id) {
            return false;
        }
        if scan {
            let seen = visible(world, eye, v.eye);
            if with_fight(mob.id(), |f| {
                if seen {
                    f.unseen_since = None;
                    false
                } else {
                    now - *f.unseen_since.get_or_insert(now) >= 60
                }
            }) {
                current = None;
            }
        }
    }
    if current.is_none() && ai.target(mob).is_some() {
        ai.set_target(world, mob, None);
        with_fight(mob.id(), |f| f.unseen_since = None);
        clear_combat(mob.id(), now);
        stop_motion(mob);
    }
    if !scan || current.is_some_and(|(_, v)| v.view.kind & ENTITY_PLAYER != 0) {
        return false;
    }
    let nearest = |ids: Vec<i32>| {
        let mut candidates: Vec<_> = ids
            .into_iter()
            .filter_map(|id| {
                let v = victim(world, mob, id)?;
                eligible(v).then_some((id, v.eye, length_squared(offset(v.view.position, origin))))
            })
            .collect();
        candidates.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        candidates
            .into_iter()
            .find(|(_, at, _)| visible(world, eye, *at))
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
            0,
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
    Melee(u64),
    Charge(u8, Option<ChargePath>),
    Dive(u8, Option<DiveCurve>),
}

impl Action {
    fn is_special(self) -> bool {
        matches!(self, Self::Charge(..) | Self::Dive(..))
    }

    fn finished(self, center: [f64; 3]) -> bool {
        match self {
            Self::Charge(sequence, path) => {
                sequence >= HORN_WARNING_TICKS + HORN_ACTIVE_TICKS
                    || (sequence >= HORN_WARNING_TICKS
                        && path.is_some_and(|path| path.passed(center)))
            }
            Self::Dive(sequence, _) => sequence >= DIVE_TRACK_TICKS + DIVE_CURVE_TICKS,
            Self::Melee(_) => false,
        }
    }
}

const HORN_WARNING_TICKS: u8 = 12;
const HORN_ACTIVE_TICKS: u8 = 24;
const DIVE_TRACK_TICKS: u8 = 8;
const DIVE_CURVE_TICKS: u8 = 21;
// Released animation assets: 0.7292 s and 1 s respectively, rounded up to ticks.
const HORN_CLIP_TICKS: u64 = 15;
const DIVE_CLIP_TICKS: u64 = 20;

#[derive(Clone, Copy)]
struct ChargePath {
    direction: [f64; 3],
    destination: [f64; 3],
    animated: bool,
}

#[derive(Clone, Copy)]
struct DiveCurve {
    direction: [f64; 3],
    horizontal: f64,
    vertical: f64,
    attack_direction: [f64; 3],
}

#[derive(Default)]
struct Pursuit {
    waypoint: Option<[f64; 3]>,
    refresh_ticks: u8,
}

impl Pursuit {
    fn arrived(&self, position: [f64; 3], arrival: f64) -> bool {
        self.waypoint
            .is_some_and(|at| length_squared(offset(at, position)) <= arrival * arrival)
    }

    // LatcherPursuitGoal: an active waypoint survives entering bite range.
    // Refresh on the eighth goal invocation, or immediately when idle.
    fn update(
        &mut self,
        position: [f64; 3],
        arrival: f64,
        in_reach: bool,
        predicted: [f64; 3],
    ) -> Option<[f64; 3]> {
        if self.arrived(position, arrival) {
            self.waypoint = None;
        }
        if self.waypoint.is_none() && in_reach {
            self.refresh_ticks = 0;
            return None;
        }
        self.refresh_ticks = self.refresh_ticks.saturating_sub(1);
        if self.refresh_ticks == 0 || self.waypoint.is_none() {
            self.waypoint = Some(predicted);
            self.refresh_ticks = 8;
        }
        self.waypoint
    }
}

#[derive(Default)]
struct Fight {
    target: Option<i32>,
    last_hurt: Option<i32>,
    unseen_since: Option<u64>,
    retreat_requested: bool,
    action: Option<Action>,
    next_melee: u64,
    charge_cooldown: u32,
    pulls: u8,
    orbit_active: bool,
    orbit_until: u64,
    orbit_point: Option<[f64; 3]>,
    orbit_refresh: u64,
    pursuit: Pursuit,
    retreat: Option<([f64; 3], u64)>,
    steering: Option<Steering>,
    clip: Option<(&'static str, u64)>,
}

// The movement goal supplies a waypoint; the controller can continue steering
// toward it even on a goal invocation that only changes movement phase.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Steering {
    at: [f64; 3],
    speed: f64,
    routed: bool,
}

impl Steering {
    fn arrived(self, position: [f64; 3], arrival: f64) -> bool {
        length_squared(offset(self.at, position)) <= arrival * arrival
    }
}

// Winged.java saves PullAttackHits independently of the transient goals.
const PULL_HITS_KEY: &str = "saintsdragons:winged_pull_hits";

#[derive(serde::Deserialize, serde::Serialize)]
struct PullHits {
    #[serde(rename = "PullAttackHits")]
    hits: i32,
}

fn decode_pull_hits(data: &[u8]) -> u8 {
    fastnbt::from_bytes::<PullHits>(data).map_or(0, |state| state.hits.clamp(0, 2) as u8)
}

fn save_pull_hits(mob: Entity<'_>, hits: u8) {
    if let Ok(data) = fastnbt::to_bytes(&PullHits {
        hits: i32::from(hits.min(2)),
    }) {
        mob.set_data(PULL_HITS_KEY, &data);
    }
}

// The remaining Java goal fields are transient.
static FIGHTS: Mutex<Option<HashMap<i32, Fight>>> = Mutex::new(None);
static RESERVATIONS: Mutex<Option<HashMap<i32, (i32, u64)>>> = Mutex::new(None);

fn with_fight<T>(id: i32, f: impl FnOnce(&mut Fight) -> T) -> T {
    f(FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(id)
        .or_default())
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

// WhettledHornChargeGoal.stop always sets its cooldown, even if the target
// disappeared during the warning or committed charge.
fn cancel_action(f: &mut Fight, now: u64) {
    if matches!(f.action.take(), Some(Action::Charge(..))) {
        f.charge_cooldown = 55;
    }
    f.next_melee = now;
}

// The special goals replace the MOVE/LOOK combat movement goal. Its stop
// releases the reservation and the interrupted melee goal resets on swooping.
fn start_special(f: &mut Fight, id: i32, action: Action, now: u64) {
    debug_assert!(action.is_special());
    cancel_action(f, now);
    f.action = Some(action);
    f.orbit_point = None;
    f.steering = None;
    release(id);
}

fn finish_special(f: &mut Fight, id: i32, member: Member, now: u64) {
    cancel_action(f, now);
    release(id);
    // Restarting movement selects the initial phase, or consumes a pending
    // retreat in the next movement update.
    if !f.retreat_requested {
        orbit(f, member, now);
    }
}

fn take_retreat_request(f: &mut Fight) -> bool {
    !f.action.is_some_and(Action::is_special) && std::mem::take(&mut f.retreat_requested)
}

// WingedPullAttackGoal continues an active sequence even with the attack
// window closed. Claw and bite instead require an open window to continue.
fn close_attack_window(f: &mut Fight, member: Member, now: u64) {
    if !(member == Member::Winged && matches!(f.action, Some(Action::Melee(_)))) {
        cancel_action(f, now);
    }
}

// HornChargeGoal.canUse only spends cooldown on an open attack window.
fn charge_ready(cooldown: &mut u32, attack_window: bool) -> bool {
    if !attack_window {
        return false;
    }
    if *cooldown == 0 {
        return true;
    }
    *cooldown -= 1;
    false
}

fn stop_motion(mob: Entity<'_>) {
    forget_motion(mob.id());
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..EntityChange::default()
    });
}

/// Clear the attack window, reservation and waypoint as soon as the target is lost.
fn clear_combat(id: i32, now: u64) {
    crate::flight_route::forget(id);
    forget_motion(id);
    if let Some(f) = FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|fights| fights.get_mut(&id))
    {
        f.target = None;
        cancel_action(f, now);
        f.retreat = None;
        f.orbit_active = false;
        f.orbit_point = None;
        f.pursuit = Pursuit::default();
        f.steering = None;
    }
    release(id);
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

// LatcherBiteGoal and WhettledClawAttackGoal delegate continuation to
// canUse, including reach and a refreshed reservation. WingedPullAttackGoal
// instead finishes its active animation even if its target moves out of reach.
fn continue_melee(member: Member, in_reach: bool, refresh: impl FnOnce() -> bool) -> bool {
    member == Member::Winged || (in_reach && refresh())
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let distance = length_squared(v).sqrt();
    if distance < 0.0001 {
        [0.0, 0.0, 1.0]
    } else {
        v.map(|x| x / distance)
    }
}

// Vec3.normalize returns zero for a near-zero vector in the Java release.
fn normalized(v: [f64; 3]) -> [f64; 3] {
    let distance = length_squared(v).sqrt();
    if distance < 1.0e-4 {
        [0.0; 3]
    } else {
        v.map(|x| x / distance)
    }
}

fn look_direction(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [-sy * cp, -sp, cy * cp]
}

fn horizontal(v: [f64; 3]) -> [f64; 3] {
    [v[0], 0.0, v[2]]
}

fn direction_or_look(delta: [f64; 3], look: [f64; 3]) -> [f64; 3] {
    if length_squared(delta) < 1.0e-4 {
        look
    } else {
        delta
    }
}

impl ChargePath {
    fn new(center: [f64; 3], target: [f64; 3], look: [f64; 3]) -> Self {
        let direction = normalized(direction_or_look(offset(target, center), look));
        Self {
            direction,
            destination: add(target, direction.map(|v| v * 7.0)),
            animated: false,
        }
    }

    fn passed(self, center: [f64; 3]) -> bool {
        let remaining = offset(self.destination, center);
        (0..3)
            .map(|i| remaining[i] * self.direction[i])
            .sum::<f64>()
            <= 0.0
    }

    fn trigger_animation(&mut self, motion: [f64; 3], hit: bool) -> bool {
        if self.animated
            || (!hit && (0..3).map(|i| motion[i] * self.direction[i]).sum::<f64>() < 0.22)
        {
            return false;
        }
        self.animated = true;
        true
    }
}

fn dive_setup(feet: [f64; 3], target: [f64; 3], look: [f64; 3]) -> [f64; 3] {
    let away = direction_or_look(
        horizontal(offset(feet, target)),
        horizontal(look.map(|v| -v)),
    );
    add(
        add(target, normalized(away).map(|v| v * 3.0)),
        [0.0, 6.0, 0.0],
    )
}

impl DiveCurve {
    fn new(difference: [f64; 3], look: [f64; 3]) -> Self {
        let horizontal = direction_or_look(horizontal(difference), horizontal(look));
        Self {
            direction: normalized(horizontal),
            horizontal: (0.1 * length_squared(horizontal).sqrt()).min(1.8),
            vertical: (0.09 * difference[1].abs()).min(2.0),
            attack_direction: [0.0; 3],
        }
    }

    fn velocity(&mut self, frame: f64, difference: [f64; 3]) -> [f64; 3] {
        let horizontal = horizontal(difference);
        if frame < 0.55 && length_squared(horizontal) > 1.0e-4 {
            self.direction = normalized(add(
                self.direction.map(|v| v * 0.82),
                normalized(horizontal).map(|v| v * 0.18),
            ));
            self.horizontal +=
                0.18 * ((0.1 * length_squared(horizontal).sqrt()).min(1.8) - self.horizontal);
        }
        let forward =
            (self.horizontal * 1.4 * (1.0 - (2.0 * (frame - 1.0)).exp())).clamp(0.08, 1.85);
        let vertical =
            (self.vertical * -1.35 * ((frame / 0.8).min(1.0) * std::f64::consts::PI).cos())
                .clamp(-1.45, 0.95);
        add(self.direction.map(|v| v * forward), [0.0, vertical, 0.0])
    }
}

fn dive_frame(sequence: u8) -> Option<f64> {
    (sequence > DIVE_TRACK_TICKS && sequence <= DIVE_TRACK_TICKS + DIVE_CURVE_TICKS)
        .then(|| f64::from(sequence - DIVE_TRACK_TICKS - 1) / f64::from(DIVE_CURVE_TICKS))
}

fn predicted_approach(member: Member, feet: [f64; 3], height: f64, velocity: [f64; 3]) -> [f64; 3] {
    let prediction = if member == Member::Winged { 3.0 } else { 2.0 };
    let fraction = if member == Member::Latcher { 0.5 } else { 0.55 };
    add(
        feet,
        [
            velocity[0] * prediction,
            height * fraction + velocity[1],
            velocity[2] * prediction,
        ],
    )
}

fn arrival_distance(body: EntityBody) -> f64 {
    (0.8 * (body.max[0] - body.min[0])).max(1.0)
}

fn look_ahead(delta: [f64; 3]) -> [f64; 3] {
    let distance = length_squared(delta).sqrt();
    if distance > LOOK_AHEAD {
        delta.map(|v| v * LOOK_AHEAD / distance)
    } else {
        delta
    }
}

fn angle_step(current: f32, target: f32, step: f32) -> f32 {
    current + ((target - current + 180.0).rem_euclid(360.0) - 180.0).clamp(-step, step)
}

impl FlightMotion {
    fn idle(&mut self) -> [f64; 3] {
        self.velocity = if length_squared(self.velocity) <= 1.0e-4 {
            [0.0; 3]
        } else {
            self.velocity.map(|v| v * 0.86)
        };
        self.velocity
    }

    fn steer(
        &mut self,
        native: [f64; 3],
        delta: [f64; 3],
        speed: f64,
        final_distance: f64,
        arrival: f64,
        final_target: bool,
    ) -> [f64; 3] {
        let speed = speed.max(0.0)
            * if final_target {
                (final_distance / (arrival * 2.5)).clamp(0.25, 1.0)
            } else {
                1.0
            };
        let target = normalized(delta).map(|v| v * speed);
        let baseline = if length_squared(self.velocity) > 1.0e-4 {
            self.velocity
        } else {
            native
        };
        self.velocity = std::array::from_fn(|axis| {
            let weight = if axis == 1 { 0.12 } else { 0.16 };
            baseline[axis] + weight * (target[axis] - baseline[axis])
        });
        self.velocity
    }

    fn rotation(&mut self, yaw: f32, pitch: f32) -> (f32, f32) {
        if length_squared(self.velocity) < 1.0e-4 {
            return (yaw, pitch);
        }
        let horizontal = horizontal(self.velocity);
        let yaw = if length_squared(horizontal) > 1.0e-4 {
            let heading = normalized(horizontal);
            self.direction = if length_squared(self.direction) < 1.0e-4 {
                heading
            } else {
                normalized(add(
                    self.direction.map(|v| v * 0.84),
                    heading.map(|v| v * 0.16),
                ))
            };
            angle_step(
                yaw,
                -self.direction[0].atan2(self.direction[2]).to_degrees() as f32,
                7.0,
            )
        } else {
            yaw
        };
        let desired_pitch = -self.velocity[1]
            .atan2(self.velocity[0].hypot(self.velocity[2]))
            .to_degrees() as f32;
        (yaw, angle_step(pitch, desired_pitch, 4.0))
    }
}

fn move_toward(world: World<'_>, mob: Entity<'_>, view: EntityView, at: [f64; 3], speed: f64) {
    let (waypoint, direct_fallback) =
        crate::flight_route::swarm_waypoint(world, mob, view.position, at);
    execute_movement(world, mob, view, waypoint, at, speed, true, direct_fallback);
}

fn move_direct(world: World<'_>, mob: Entity<'_>, view: EntityView, at: [f64; 3], speed: f64) {
    crate::flight_route::forget(mob.id());
    execute_movement(world, mob, view, at, at, speed, false, true);
}

fn idle_movement(world: World<'_>, mob: Entity<'_>, body: EntityBody) {
    let motion = with_motion(mob.id(), FlightMotion::idle);
    if !crate::flight_route::swarm_segment_clear(world, body, motion) {
        stop_motion(mob);
        return;
    }
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..EntityChange::default()
    });
}

#[allow(clippy::too_many_arguments)]
fn execute_movement(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    waypoint: [f64; 3],
    target: [f64; 3],
    speed: f64,
    routed: bool,
    direct_fallback: bool,
) {
    let Some(body) = mob.body() else {
        stop_motion(mob);
        return;
    };
    let arrival = arrival_distance(body);
    let distance = length_squared(offset(target, view.position)).sqrt();
    if distance <= arrival {
        crate::flight_route::forget(mob.id());
        idle_movement(world, mob, body);
        return;
    }
    let delta = look_ahead(offset(waypoint, view.position));
    if length_squared(delta) < 0.01 || !crate::flight_route::swarm_segment_clear(world, body, delta)
    {
        if routed && length_squared(delta) >= 0.01 {
            crate::flight_route::blocked(mob.id());
        }
        idle_movement(world, mob, body);
        return;
    }
    let motion = with_motion(mob.id(), |state| {
        state.steer(
            view.motion,
            delta,
            speed,
            distance,
            arrival,
            direct_fallback,
        )
    });
    // The native carrier can drift sideways while steering; check the actual
    // smoothed velocity too, rather than crossing a corner on the clear ray.
    if !crate::flight_route::swarm_segment_clear(world, body, motion) {
        if routed {
            crate::flight_route::blocked(mob.id());
        }
        stop_motion(mob);
        return;
    }
    let (yaw, pitch) = with_motion(mob.id(), |state| state.rotation(view.yaw, view.pitch));
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..EntityChange::default()
    });
    mob.set_pitch(pitch);
}

fn inflated_body(body: EntityBody, radius: f64) -> ([f64; 3], [f64; 3]) {
    (body.min.map(|v| v - radius), body.max.map(|v| v + radius))
}

fn nearby(world: World<'_>, mob: Entity<'_>, radius: f64) -> Vec<i32> {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return vec![];
    };
    let (min, max) = inflated_body(body, radius);
    entities
        .entities_matching(world, min, max, mob.id(), 0)
        .into_iter()
        .filter(|&id| {
            entities
                .with_entity(world, id, |target| can_hit(mob, target))
                .unwrap_or(false)
        })
        .collect()
}

fn pull_direction(center: [f64; 3], target: [f64; 3]) -> Option<[f64; 3]> {
    let delta = offset(center, target);
    (length_squared(delta) >= 1.0e-4).then(|| unit(delta))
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

fn retreat(
    f: &mut Fight,
    member: Member,
    mob: Entity<'_>,
    view: EntityView,
    target: Victim,
    now: u64,
) {
    crate::flight_route::forget(mob.id());
    let distance = if member == Member::Winged { 9.0 } else { 7.0 };
    let center = mob.body().map_or(view.position, |body| {
        std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5)
    });
    f.retreat = Some((
        retreat_point(
            view.position,
            center,
            target.center,
            view.yaw,
            view.pitch,
            distance,
        ),
        now + 30,
    ));
    close_attack_window(f, member, now);
}

fn retreat_point(
    feet: [f64; 3],
    center: [f64; 3],
    target: [f64; 3],
    yaw: f32,
    pitch: f32,
    distance: f64,
) -> [f64; 3] {
    let mut away = offset(center, target);
    if length_squared(away) < 1.0e-4 {
        let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
        let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
        away = [sy * cp, sp, -cy * cp];
    }
    add(add(feet, unit(away).map(|v| v * distance)), [0.0, 1.5, 0.0])
}

fn orbit(f: &mut Fight, member: Member, now: u64) {
    f.orbit_active = member == Member::Winged;
    f.orbit_until = now
        + if member == Member::Winged {
            25 + random(25)
        } else {
            0
        };
    f.orbit_point = None;
    f.orbit_refresh = now;
}

// Each released movement-phase transition returns before issuing the next
// phase's waypoint. In particular, do not cancel a routed orbit on its expiry.
fn transition_movement(
    f: &mut Fight,
    member: Member,
    now: u64,
    position: [f64; 3],
    reserved: impl FnOnce() -> bool,
) -> bool {
    if let Some((at, until)) = f.retreat {
        if now < until && length_squared(offset(at, position)) >= 2.25 {
            return false;
        }
        f.retreat = None;
        orbit(f, member, now);
        return true;
    }
    if f.orbit_active {
        if now >= f.orbit_until {
            f.orbit_active = false;
            f.orbit_point = None;
            return true;
        }
    } else if member != Member::Latcher && reserved() {
        f.orbit_active = true;
        f.orbit_until = now
            + if member == Member::Winged {
                25 + random(25)
            } else {
                35 + random(25)
            };
        f.orbit_point = None;
        f.orbit_refresh = now;
        return true;
    }
    false
}

fn orbit_angle(target: i32, age: Option<i32>, now: u64, slot: f64) -> f64 {
    age.map_or(now as f64, f64::from) * 0.07 * if target & 1 == 0 { 1.0 } else { -1.0 } + slot
}

fn orbit_refresh_due(f: &Fight, now: u64, position: [f64; 3], arrival: f64) -> bool {
    now >= f.orbit_refresh
        || f.orbit_point
            .is_none_or(|at| length_squared(offset(at, position)) <= arrival * arrival)
}

fn orbit_slot(world: World<'_>, mob: Entity<'_>, target: i32, center: [f64; 3]) -> f64 {
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return 0.0;
    };
    let mut members: Vec<_> = entities
        .entities_matching(
            world,
            center.map(|v| v - 40.0),
            center.map(|v| v + 40.0),
            mob.id(),
            0,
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
    members.push(mob.id());
    members.sort_unstable();
    let index = members.iter().position(|&id| id == mob.id()).unwrap_or(0);
    index as f64 * std::f64::consts::TAU / members.len() as f64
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

/// LatcherPursuitGoal and DraconianSwarmCombatMovementGoal, plus their attack goals.
pub fn combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(member), Some(view)) = (MOB_AI.get(), Member::of(mob), mob.view()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| victim(world, mob, id).map(|v| (id, v)));
    if phase == goal_phase::STOP {
        clear_combat(mob.id(), tick_count());
        stop_motion(mob);
        return false;
    }
    if phase != goal_phase::TICK {
        return target.is_some() && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let Some((id, target)) = target else {
        clear_combat(mob.id(), tick_count());
        stop_motion(mob);
        return false;
    };
    let now = tick_count();
    let mut f = with_fight(mob.id(), std::mem::take);
    if f.target != Some(id) {
        crate::flight_route::forget(mob.id());
        release(mob.id());
        f.target = Some(id);
        cancel_action(&mut f, now);
        f.retreat = None;
        f.steering = None;
        f.pursuit = Pursuit::default();
        if member == Member::Winged {
            f.pulls = mob
                .data(PULL_HITS_KEY)
                .as_deref()
                .map_or(0, decode_pull_hits);
        }
        orbit(&mut f, member, now);
    }
    ai.look_at(mob, target.center);
    tick_fight(world, mob, member, view, id, target, now, &mut f);
    if mob.flags() & ENTITY_ALIVE != 0 {
        restore_fight(mob.id(), f);
    } else {
        forget(mob.id());
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn tick_fight(
    world: World<'_>,
    mob: Entity<'_>,
    member: Member,
    mut view: EntityView,
    id: i32,
    target: Victim,
    now: u64,
    f: &mut Fight,
) {
    let Some(ai) = MOB_AI.get() else { return };
    let distance_sq = length_squared(offset(target.view.position, view.position));
    let in_reach = member.in_reach(distance_sq, target.width);
    let Some(body) = mob.body() else { return };
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let special_ended = f.action.is_some_and(|action| action.finished(center));
    if special_ended {
        finish_special(f, mob.id(), member, now);
        // The replacement movement goal can supply a waypoint on this
        // update, preserving the released executor's current momentum.
        crate::flight_route::forget(mob.id());
    }
    let special_running = f.action.is_some_and(Action::is_special);
    // A surviving hit requests retreat; only the movement goal consumes
    // that request. A running special retains control until it stops.
    if take_retreat_request(f) {
        release(mob.id());
        retreat(f, member, mob, view, target, now);
    }
    if matches!(f.action, Some(Action::Melee(_)))
        && !continue_melee(member, in_reach, || claim(mob.id(), id, now))
    {
        cancel_action(f, now);
        release(mob.id());
    }
    let transitioned = !special_running
        && transition_movement(f, member, now, view.position, || {
            reserved_by_other(mob.id(), id, now)
        });
    let attack_window = f.retreat.is_none() && !special_running && !f.orbit_active;
    let can_charge = member == Member::Whettled
        && charge_ready(&mut f.charge_cooldown, attack_window && !special_ended);
    let special = if attack_window && !special_ended {
        if can_charge && (12.25..=225.0).contains(&distance_sq) {
            Some(Action::Charge(0, None))
        } else if member == Member::Winged && f.pulls >= 2 && distance_sq <= 256.0 {
            Some(Action::Dive(0, None))
        } else {
            None
        }
    } else {
        None
    };
    if let Some(action) = special.filter(|_| claim(mob.id(), id, now)) {
        crate::flight_route::forget(mob.id());
        stop_motion(mob);
        view.motion = [0.0; 3];
        start_special(f, mob.id(), action, now);
        if matches!(action, Action::Dive(..)) {
            f.pulls = 0;
            save_pull_hits(mob, f.pulls);
        }
    } else if f.action.is_none() && attack_window {
        if in_reach && !(member == Member::Winged && f.pulls >= 2) && claim(mob.id(), id, now) {
            if now >= f.next_melee {
                f.action = Some(Action::Melee(now));
                f.next_melee = now + member.melee().2 + 1;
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
                start_clip(world, mob, f, clip, now + member.melee().2, sound);
            }
        } else {
            f.next_melee = now;
            release(mob.id());
        }
    }
    match f.action {
        Some(Action::Melee(start)) => {
            let (_, impact, interval, damage) = member.melee();
            if now == start + impact {
                let victims = if member == Member::Whettled {
                    nearby(world, mob, 1.25)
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
                    f.pulls = (f.pulls + 1).min(2);
                    save_pull_hits(mob, f.pulls);
                    if let Some(direction) = pull_direction(center, target.center) {
                        impulse(world, id, direction, 0.25, 0.85, 0.0);
                    }
                }
                if hit && member != Member::Latcher {
                    release(mob.id());
                    // Movement consumes the request on its next update.
                    // An active Winged pull still runs to its interval end.
                    f.retreat_requested = true;
                }
            }
            if now >= start + interval {
                // The goal is still running between consecutive attack cycles.
                // Its next continuation/start check refreshes or releases the claim.
                f.action = None;
            }
        }
        Some(Action::Charge(sequence, committed)) => {
            let sequence = sequence + 1;
            if sequence < HORN_WARNING_TICKS {
                f.steering = None;
                stop_motion(mob);
                f.action = Some(Action::Charge(sequence, None));
                return;
            }
            let mut path = committed.unwrap_or_else(|| {
                ChargePath::new(center, target.center, look_direction(view.yaw, view.pitch))
            });
            f.steering = Some(Steering {
                at: path.destination,
                speed: 1.5,
                routed: false,
            });
            run_steering(world, mob, view, body, f);
            let yaw = -path.direction[0].atan2(path.direction[2]).to_degrees() as f32;
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                ..EntityChange::default()
            });
            // Commit on the twelfth warning tick, but do not test impact until
            // the next goal tick. The sound/clip starts on actual forward motion.
            if sequence == HORN_WARNING_TICKS {
                f.action = Some(Action::Charge(sequence, Some(path)));
                return;
            }
            if path.trigger_animation(view.motion, false) {
                start_clip(
                    world,
                    mob,
                    f,
                    "movehornattack",
                    now + HORN_CLIP_TICKS,
                    Some("saintsdragons:whettled_strike2"),
                );
            }
            f.action = Some(Action::Charge(sequence, Some(path)));
            let hits = nearby(world, mob, 0.85);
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
            if let Some(v) = hit {
                if path.trigger_animation(view.motion, true) {
                    start_clip(
                        world,
                        mob,
                        f,
                        "movehornattack",
                        now + HORN_CLIP_TICKS,
                        Some("saintsdragons:whettled_strike2"),
                    );
                }
                impulse(world, v, path.direction, 0.2, 1.25, 0.16);
                f.retreat_requested = true;
                finish_special(f, mob.id(), member, now);
            }
            return;
        }
        Some(Action::Dive(sequence, curve)) => {
            let sequence = sequence + 1;
            let look = look_direction(view.yaw, view.pitch);
            if sequence <= DIVE_TRACK_TICKS {
                f.steering = Some(Steering {
                    at: dive_setup(view.position, target.center, look),
                    speed: 0.85,
                    routed: false,
                });
                run_steering(world, mob, view, body, f);
                f.action = Some(Action::Dive(sequence, None));
                return;
            }
            let Some(frame) = dive_frame(sequence) else {
                return;
            };
            let difference = offset(target.center, center);
            let mut view = view;
            let mut curve = curve.unwrap_or_else(|| {
                f.steering = None;
                stop_motion(mob);
                view.motion = [0.0; 3];
                start_clip(world, mob, f, "attack2", now + DIVE_CLIP_TICKS, None);
                DiveCurve::new(difference, look)
            });
            let mut velocity = curve.velocity(frame, difference);
            if view.position[1] <= target.view.position[1] + 0.45 {
                velocity[1] = velocity[1].max(0.35);
            } else if velocity[1] < 0.0
                && !mob
                    .body()
                    .is_some_and(|body| clear_body(world, body, [0.0, velocity[1] * 1.5, 0.0]))
            {
                velocity[1] = 0.45;
            }
            if length_squared(velocity) >= 1.0e-4 {
                curve.attack_direction = normalized(velocity);
                f.steering = Some(Steering {
                    at: add(view.position, curve.attack_direction.map(|v| v * 8.0)),
                    speed: length_squared(velocity).sqrt(),
                    routed: false,
                });
            }
            run_steering(world, mob, view, body, f);
            f.action = Some(Action::Dive(sequence, Some(curve)));
            let hits = nearby(world, mob, 0.85);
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
                impulse(world, v, curve.attack_direction, 0.25, 0.9, 0.12);
                f.retreat_requested = true;
                finish_special(f, mob.id(), member, now);
            }
            return;
        }
        None => {}
    }
    if !transitioned {
        update_steering(world, mob, member, view, id, target, now, f, body, in_reach);
    }
    run_steering(world, mob, view, body, f);
}

fn run_steering(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    body: EntityBody,
    f: &mut Fight,
) {
    if let Some(steering) = f.steering {
        if steering.arrived(view.position, arrival_distance(body)) {
            // The released controller clears an arrived waypoint without
            // zeroing velocity; idle friction starts on the following tick.
            f.steering = None;
            f.orbit_point = None;
            f.pursuit = Pursuit::default();
            crate::flight_route::forget(mob.id());
        } else if steering.routed {
            move_toward(world, mob, view, steering.at, steering.speed);
        } else {
            move_direct(world, mob, view, steering.at, steering.speed);
        }
    } else {
        idle_movement(world, mob, body);
    }
}

#[allow(clippy::too_many_arguments)]
fn update_steering(
    world: World<'_>,
    mob: Entity<'_>,
    member: Member,
    view: EntityView,
    id: i32,
    target: Victim,
    now: u64,
    f: &mut Fight,
    body: EntityBody,
    in_reach: bool,
) {
    if let Some((at, _)) = f.retreat {
        f.steering = Some(Steering {
            at,
            speed: member.speed() * 1.1,
            routed: false,
        });
    } else if f.orbit_active {
        if orbit_refresh_due(f, now, view.position, arrival_distance(body)) {
            let angle = orbit_angle(
                id,
                target.age,
                now,
                orbit_slot(world, mob, id, target.center),
            );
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
            f.steering = Some(Steering {
                at,
                speed: member.speed() * 0.85,
                routed: true,
            });
        }
    } else {
        let at = predicted_approach(
            member,
            target.view.position,
            target.height,
            target.view.motion,
        );
        if member == Member::Latcher {
            let arrival = arrival_distance(body);
            if f.pursuit.arrived(view.position, arrival) {
                crate::flight_route::forget(mob.id());
            }
            if let Some(at) = f.pursuit.update(view.position, arrival, in_reach, at) {
                f.steering = Some(Steering {
                    at,
                    speed: member.speed(),
                    routed: true,
                });
            } else {
                crate::flight_route::forget(mob.id());
                f.steering = None;
            }
        } else {
            f.steering = Some(Steering {
                at,
                speed: member.speed(),
                routed: false,
            });
        }
    }
}

pub fn wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase == goal_phase::STOP {
        // SuspendedFloatWanderGoal.stop leaves natural arrival deceleration
        // alone, but clears velocity and waypoint on interruption.
        if let Some(course) = forget_course(mob.id())
            && mob.view().is_none_or(|view| {
                !course.arrived(view.position, mob.body().map_or(1.0, arrival_distance))
            })
        {
            stop_motion(mob);
        }
        return false;
    }
    let (Some(view), Some(ai), Some(member)) = (mob.view(), MOB_AI.get(), Member::of(mob)) else {
        return false;
    };
    if ai.target(mob).is_some() {
        return false;
    }
    // AbstractDraconianSwarmEntity.tickNucleusLeash overrides idle wandering
    // beyond 20 blocks with a flight back toward the encounter's center.
    let leash =
        crate::nucleus::combat_center(mob).filter(|&center| needs_return(view.position, center));
    let now = tick_count();
    if phase == goal_phase::CAN_START {
        if leash.is_none() && random(WANDER_INTERVAL) != 0 {
            return false;
        }
        let at = if let Some(center) = leash {
            return_destination(world, mob, view.position, center)
        } else {
            destination(world, mob, view.position, view.yaw)
        };
        let Some(at) = at else {
            return false;
        };
        let mut locked = COURSES.lock().unwrap_or_else(PoisonError::into_inner);
        let courses = locked.get_or_insert_default();
        courses.retain(|_, course| course.until > now);
        courses.insert(
            mob.id(),
            Course {
                at,
                until: now + 200,
                returning: leash.is_some(),
            },
        );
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
    let arrival = mob.body().map_or(1.0, arrival_distance);
    let arrived = course.arrived(view.position, arrival);
    if phase == goal_phase::CONTINUE {
        return course.until > now && !arrived && (leash.is_none() || course.returning);
    }
    if phase != goal_phase::TICK || arrived {
        return false;
    }
    let speed = if course.returning {
        member.speed() * 1.1
    } else {
        match member {
            Member::Latcher => 0.34,
            Member::Winged => 0.43,
            Member::Whettled => 0.38,
        }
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
    clear_body(world, body, offset(at, from)).then_some(at)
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
        if clear_body(world, body, delta) {
            return Some(at);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_vec_close(actual: [f64; 3], expected: [f64; 3]) {
        for (a, b) in actual.into_iter().zip(expected) {
            assert!((a - b).abs() < 1.0e-9, "{actual:?} != {expected:?}");
        }
    }

    #[test]
    fn wander_stop_distinguishes_arrival_from_interruption() {
        let course = Course {
            at: [4.0, 0.0, 0.0],
            until: 200,
            returning: false,
        };
        assert!(course.arrived([3.0, 0.0, 0.0], 1.0));
        assert!(!course.arrived([2.9, 0.0, 0.0], 1.0));
        assert!(course.arrived([2.9, 0.0, 0.0], 1.4));
    }

    #[test]
    fn flight_smoothing_retains_velocity_and_brakes_with_released_weights() {
        let mut motion = FlightMotion::default();
        assert_vec_close(
            motion.steer([0.0; 3], [1.0, 0.0, 0.0], 1.5, 10.0, 1.0, true),
            [0.24, 0.0, 0.0],
        );
        assert_vec_close(
            motion.steer([9.0; 3], [0.0, 1.0, 0.0], 1.0, 10.0, 1.0, true),
            [0.2016, 0.12, 0.0],
        );
        assert_vec_close(motion.idle(), [0.2016 * 0.86, 0.12 * 0.86, 0.0]);
        motion.velocity = [0.001; 3];
        assert_eq!(motion.idle(), [0.0; 3]);
        assert_vec_close(
            motion.steer([0.5, 0.0, 0.0], [1.0, 0.0, 0.0], 1.0, 1.25, 1.0, true),
            [0.5, 0.0, 0.0],
        );
        let mut routed = FlightMotion::default();
        assert_vec_close(
            routed.steer([0.0; 3], [1.0, 0.0, 0.0], 1.0, 1.25, 1.0, false),
            [0.16, 0.0, 0.0],
        );
    }

    #[test]
    fn flight_rotation_arrival_and_look_ahead_match_release() {
        let mut state = FlightMotion {
            velocity: [1.0, 1.0, 0.0],
            ..FlightMotion::default()
        };
        assert_eq!(state.rotation(0.0, 0.0), (-7.0, -4.0));
        assert_eq!(state.direction, [1.0, 0.0, 0.0]);
        state.velocity = [0.0, 0.0, 1.0];
        state.rotation(-7.0, -4.0);
        assert_vec_close(state.direction, normalized([0.84, 0.0, 0.16]));
        assert_eq!(angle_step(179.0, -179.0, 7.0), 181.0);
        let body = EntityBody {
            min: [0.0; 3],
            max: [1.75, 2.0, 1.75],
            ..EntityBody::default()
        };
        assert!((arrival_distance(body) - 1.4).abs() < 1.0e-9);
        assert_eq!(arrival_distance(EntityBody::default()), 1.0);
        assert_vec_close(look_ahead([6.0, 8.0, 0.0]), [2.4, 3.2, 0.0]);
        assert_eq!(look_ahead([0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn clearing_combat_discards_executor_velocity_and_direction() {
        let id = -410;
        with_motion(id, |state| {
            state.velocity = [1.0; 3];
            state.direction = [1.0, 0.0, 0.0];
        });
        clear_combat(id, 0);
        with_motion(id, |state| {
            assert_eq!(state.velocity, [0.0; 3]);
            assert_eq!(state.direction, [0.0; 3]);
        });
        forget(id);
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
        let solid = CollisionBox {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let shapes = |pos| {
            Some(if pos == pellucida {
                vec![solid]
            } else {
                vec![]
            })
        };
        assert!(clear_body_with(body, delta, Some(42), shapes, state));
        assert!(!clear_body_with(body, delta, None, shapes, state));
        assert!(!clear_body_with(
            body,
            delta,
            Some(42),
            |pos| Some(if pos == pellucida || pos == stone {
                vec![solid]
            } else {
                vec![]
            }),
            state,
        ));
        assert!(!clear_body_with(
            body,
            delta,
            Some(42),
            |pos| (pos != stone).then(|| if pos == pellucida {
                vec![solid]
            } else {
                vec![]
            }),
            state,
        ));
    }

    #[test]
    fn swarm_clearance_uses_shape_bounds_not_whole_occupied_voxels() {
        let body = EntityBody {
            min: [0.25, 0.5, 0.25],
            max: [0.75, 1.5, 0.75],
            ..EntityBody::default()
        };
        let slab = CollisionBox {
            min: [0.0; 3],
            max: [1.0, 0.5, 1.0],
        };
        let shapes = |pos: Pos| Some(if pos.y == 0 { vec![slab] } else { vec![] });
        assert!(clear_body_with(body, [0.0; 3], None, shapes, |_| None));
        assert!(!clear_body_with(
            body,
            [0.0, -0.01, 0.0],
            None,
            shapes,
            |_| None,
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
        assert!(Member::Latcher.in_reach(2.425_f64.powi(2), 0.6));
        assert!(!Member::Latcher.in_reach(2.426_f64.powi(2), 0.6));
        assert_eq!(Member::Winged.melee(), (1.75, 5, 16, 1.5));
        assert_eq!(Member::Whettled.melee(), (2.5, 5, 18, 4.0));
    }

    #[test]
    fn winged_pull_hits_survive_goal_recreation_and_clamp_saved_values() {
        for (saved, expected) in [(-1, 0), (0, 0), (1, 1), (2, 2), (3, 2)] {
            let bytes = fastnbt::to_bytes(&PullHits { hits: saved }).unwrap();
            assert_eq!(decode_pull_hits(&bytes), expected);
        }
        assert_eq!(decode_pull_hits(&[]), 0);
    }

    #[test]
    fn impact_box_uses_live_body_and_overlapping_pull_has_no_impulse() {
        let body = EntityBody {
            min: [1.0, 2.0, 3.0],
            max: [4.0, 2.5, 5.0],
            ..EntityBody::default()
        };
        assert_eq!(
            inflated_body(body, 1.25),
            ([-0.25, 0.75, 1.75], [5.25, 3.75, 6.25])
        );
        assert_eq!(pull_direction([0.0; 3], [0.0; 3]), None);
        assert_eq!(pull_direction([0.0; 3], [0.001, 0.0, 0.0]), None);
        assert_eq!(
            pull_direction([1.0, 0.0, 0.0], [0.0; 3]),
            Some([1.0, 0.0, 0.0])
        );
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
    fn melee_continuation_refreshes_claim_and_checks_range_before_impact() {
        let attacker = -111;
        let target = -112;
        let other = -113;
        assert!(claim(attacker, target, 0));
        assert!(continue_melee(Member::Latcher, true, || claim(
            attacker, target, 79
        )));
        assert!(!claim(other, target, 80));
        assert!(!continue_melee(Member::Whettled, false, || panic!(
            "out-of-range claw must not refresh a reservation"
        )));
        assert!(!continue_melee(Member::Whettled, true, || claim(
            other, target, 81
        )));
        assert!(continue_melee(Member::Winged, false, || panic!(
            "active pull does not re-claim"
        )));
        release(attacker);
        assert!(claim(other, target, 82));
        release(other);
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

    #[test]
    fn retreat_preserves_active_winged_pull_but_cancels_claw_and_idle_melee() {
        let mut fight = Fight {
            action: Some(Action::Melee(10)),
            next_melee: 27,
            retreat_requested: true,
            ..Fight::default()
        };
        assert!(take_retreat_request(&mut fight));
        close_attack_window(&mut fight, Member::Winged, 12);
        assert!(matches!(fight.action, Some(Action::Melee(10))));
        assert_eq!(fight.next_melee, 27);
        // The target can reenter reach before the original impact at tick 15;
        // a closed attack window must not restart or refresh the pull.
        assert!(continue_melee(Member::Winged, false, || panic!(
            "retreating pull must not refresh a reservation"
        )));
        close_attack_window(&mut fight, Member::Whettled, 12);
        assert!(fight.action.is_none());
        assert_eq!(fight.next_melee, 12);
        fight.next_melee = 27;
        close_attack_window(&mut fight, Member::Winged, 16);
        assert_eq!(fight.next_melee, 16);
    }

    #[test]
    fn retreat_uses_body_centers_and_reverse_look_when_overlapping() {
        let feet = [0.0, 0.0, 0.0];
        let center = [0.0, 1.0, 0.0];
        assert_eq!(
            retreat_point(feet, center, [0.0, 2.0, 0.0], 0.0, 0.0, 9.0),
            [0.0, -7.5, 0.0]
        );
        assert_eq!(
            retreat_point(feet, center, center, 0.0, 0.0, 7.0),
            [0.0, 1.5, -7.0]
        );
    }

    #[test]
    fn target_loss_clears_attack_and_releases_reservation() {
        let attacker = -301;
        let target = -302;
        let other = -303;
        with_fight(attacker, |f| {
            f.target = Some(target);
            f.action = Some(Action::Charge(0, None));
            f.retreat = Some(([1.0; 3], 30));
            f.orbit_point = Some([2.0; 3]);
            f.steering = Some(Steering {
                at: [2.0; 3],
                speed: 0.5,
                routed: true,
            });
        });
        assert!(claim(attacker, target, 0));
        clear_combat(attacker, 1);
        assert!(claim(other, target, 1));
        with_fight(attacker, |f| {
            assert!(f.target.is_none() && f.action.is_none() && f.retreat.is_none());
            assert!(f.orbit_point.is_none());
            assert!(f.steering.is_none());
            assert_eq!(f.charge_cooldown, 55);
        });
        release(other);
        forget(attacker);
    }

    #[test]
    fn horn_cooldown_only_advances_in_open_attack_window() {
        let mut fight = Fight {
            action: Some(Action::Charge(0, None)),
            ..Fight::default()
        };
        cancel_action(&mut fight, 100);
        for _ in 0..100 {
            assert!(!charge_ready(&mut fight.charge_cooldown, false));
        }
        assert_eq!(fight.charge_cooldown, 55);
        for _ in 0..55 {
            assert!(!charge_ready(&mut fight.charge_cooldown, true));
        }
        assert!(charge_ready(&mut fight.charge_cooldown, true));
    }

    #[test]
    fn special_takeover_releases_movement_claim_and_defers_retreat() {
        let attacker = -401;
        let target = -402;
        let other = -403;
        let mut fight = Fight {
            action: Some(Action::Melee(10)),
            next_melee: 29,
            orbit_point: Some([1.0; 3]),
            steering: Some(Steering {
                at: [1.0; 3],
                speed: 0.5,
                routed: true,
            }),
            ..Fight::default()
        };
        assert!(claim(attacker, target, 12));
        start_special(&mut fight, attacker, Action::Charge(0, None), 12);
        assert!(matches!(fight.action, Some(Action::Charge(0, None))));
        assert_eq!(fight.next_melee, 12);
        assert!(fight.orbit_point.is_none());
        assert!(fight.steering.is_none());
        assert!(claim(other, target, 12));
        fight.retreat_requested = true;
        assert!(!take_retreat_request(&mut fight));
        assert!(fight.retreat_requested);
        finish_special(&mut fight, attacker, Member::Whettled, 48);
        assert!(fight.action.is_none());
        assert_eq!(fight.charge_cooldown, 55);
        assert!(take_retreat_request(&mut fight));
        assert!(!take_retreat_request(&mut fight));
        assert!(reserved_by_other(attacker, target, 48));
        release(other);
    }

    #[test]
    fn missed_special_restarts_species_movement_at_continuation_boundary() {
        let path = ChargePath::new([0.0; 3], [5.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert!(!Action::Charge(11, None).finished([0.0; 3]));
        assert!(!Action::Charge(35, Some(path)).finished([0.0; 3]));
        assert!(Action::Charge(36, Some(path)).finished([0.0; 3]));
        assert!(Action::Charge(12, Some(path)).finished(path.destination));
        assert!(!Action::Dive(28, None).finished([0.0; 3]));
        assert!(Action::Dive(29, None).finished([0.0; 3]));
        let mut fight = Fight {
            action: Some(Action::Charge(36, Some(path))),
            ..Fight::default()
        };
        finish_special(&mut fight, -404, Member::Whettled, 100);
        assert_eq!(fight.orbit_until, 100);
        assert_eq!(fight.charge_cooldown, 55);
        fight.action = Some(Action::Dive(29, None));
        finish_special(&mut fight, -404, Member::Winged, 200);
        assert!((225..250).contains(&fight.orbit_until));
        assert!(!fight.retreat_requested);
    }

    #[test]
    fn orbit_uses_target_age_and_refreshes_on_arrival() {
        assert!((orbit_angle(2, Some(10), 999, 0.5) - 1.2).abs() < 1.0e-9);
        assert!((orbit_angle(3, Some(10), 999, 0.5) + 0.2).abs() < 1.0e-9);
        assert!((orbit_angle(2, None, 10, 0.5) - 1.2).abs() < 1.0e-9);
        let fight = Fight {
            orbit_point: Some([4.0, 0.0, 0.0]),
            orbit_refresh: 20,
            ..Fight::default()
        };
        assert!(!orbit_refresh_due(&fight, 11, [2.9, 0.0, 0.0], 1.0));
        assert!(orbit_refresh_due(&fight, 11, [3.0, 0.0, 0.0], 1.0));
        assert!(orbit_refresh_due(&fight, 20, [0.0; 3], 1.0));
    }

    #[test]
    fn movement_phase_transitions_retain_the_previous_steering_command() {
        let routed = Steering {
            at: [8.0, 3.0, 0.0],
            speed: 0.43,
            routed: true,
        };
        let direct = Steering {
            at: [12.0, 1.5, 0.0],
            speed: 0.5,
            routed: false,
        };
        let mut fight = Fight {
            orbit_active: true,
            orbit_until: 30,
            orbit_point: Some(routed.at),
            steering: Some(routed),
            ..Fight::default()
        };
        assert!(transition_movement(
            &mut fight,
            Member::Winged,
            30,
            [0.0; 3],
            || { panic!("orbit expiry must not run the approach reservation check") }
        ));
        assert!(!fight.orbit_active);
        assert_eq!(fight.steering, Some(routed));
        fight.steering = Some(direct);
        assert!(transition_movement(
            &mut fight,
            Member::Winged,
            31,
            [0.0; 3],
            || true
        ));
        assert!(fight.orbit_active);
        assert_eq!(fight.steering, Some(direct));
        for member in [Member::Winged, Member::Whettled] {
            fight.retreat = Some((direct.at, 60));
            assert!(transition_movement(
                &mut fight,
                member,
                60,
                [0.0; 3],
                || { panic!("retreat exit must not execute the replacement phase") }
            ));
            assert!(fight.retreat.is_none());
            assert_eq!(fight.orbit_active, member == Member::Winged);
            assert_eq!(fight.steering, Some(direct));
        }
        assert!(!direct.arrived([0.0; 3], 1.0));
        assert!(direct.arrived(direct.at, 1.0));
    }

    #[test]
    fn latcher_refreshes_on_eighth_goal_tick_and_finishes_active_bite_range_route() {
        let mut pursuit = Pursuit::default();
        let first = [10.0, 0.0, 0.0];
        let next = [12.0, 0.0, 0.0];
        assert_eq!(pursuit.update([0.0; 3], 1.0, false, first), Some(first));
        for _ in 0..7 {
            assert_eq!(pursuit.update([0.0; 3], 1.0, true, next), Some(first));
        }
        assert_eq!(pursuit.update([0.0; 3], 1.0, true, next), Some(next));
        assert_eq!(pursuit.update([11.0, 0.0, 0.0], 1.0, true, first), None);
        assert_eq!(pursuit.refresh_ticks, 0);
        assert_eq!(pursuit.update([0.0; 3], 1.0, false, first), Some(first));
        assert_eq!(pursuit.update(first, 1.0, false, next), Some(next));
    }

    #[test]
    fn approach_uses_released_species_prediction_and_height() {
        let feet = [10.0, 20.0, 30.0];
        let velocity = [1.0, 0.5, -2.0];
        assert_eq!(
            predicted_approach(Member::Latcher, feet, 2.0, velocity),
            [12.0, 21.5, 26.0]
        );
        assert_eq!(
            predicted_approach(Member::Winged, feet, 2.0, velocity),
            [13.0, 21.6, 24.0]
        );
        assert_eq!(
            predicted_approach(Member::Whettled, feet, 2.0, velocity),
            [12.0, 21.6, 26.0]
        );
    }

    #[test]
    fn horn_animation_waits_for_forward_motion_or_successful_impact() {
        let mut path = ChargePath::new([0.0; 3], [4.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(path.direction, [1.0, 0.0, 0.0]);
        assert_eq!(path.destination, [11.0, 0.0, 0.0]);
        assert!(!path.passed([10.99, 0.0, 0.0]));
        assert!(path.passed([11.0, 0.0, 0.0]));
        assert!(!path.trigger_animation([0.0; 3], false));
        assert!(!path.trigger_animation([-1.5, 0.0, 0.0], false));
        assert!(!path.trigger_animation([0.0, 0.0, 1.5], false));
        assert!(!path.trigger_animation([0.219, 0.0, 0.0], false));
        assert!(path.trigger_animation([0.22, 0.0, 0.0], false));
        assert!(!path.trigger_animation([1.5, 0.0, 0.0], true));

        let mut overlap = ChargePath::new([0.0; 3], [0.0; 3], [-1.0, 0.0, 0.0]);
        assert_eq!(overlap.direction, [-1.0, 0.0, 0.0]);
        assert_eq!(overlap.destination, [-7.0, 0.0, 0.0]);
        assert!(overlap.trigger_animation([0.0; 3], true));
        assert!(!overlap.trigger_animation([0.0; 3], true));
    }

    #[test]
    fn dive_tracks_eight_ticks_and_has_twenty_one_curve_frames() {
        assert!((0..=8).all(|tick| dive_frame(tick).is_none()));
        assert_eq!(dive_frame(9), Some(0.0));
        assert_eq!(dive_frame(29), Some(20.0 / 21.0));
        assert_eq!((0..=40).filter_map(dive_frame).count(), 21);
        assert_eq!(dive_frame(30), None);
    }

    #[test]
    fn dive_uses_release_overlap_fallback_and_early_steering() {
        let look = [1.0, 0.0, 0.0];
        assert_eq!(
            dive_setup([4.0, 0.0, 2.0], [4.0, 2.0, 2.0], look),
            [1.0, 8.0, 2.0]
        );
        let mut curve = DiveCurve::new([0.0, -5.0, 0.0], look);
        assert_eq!(curve.direction, look);
        assert_eq!(curve.horizontal, 0.1);
        assert!((curve.vertical - 0.45).abs() < 1e-9);
        let initial = curve.velocity(0.0, [0.0, -5.0, 4.0]);
        assert!(initial[0] > 0.0 && initial[2] > 0.0 && initial[1] < 0.0);
        assert!(curve.horizontal > 0.1);
        let direction = curve.direction;
        let correction = curve.horizontal;
        let late = curve.velocity(0.55, [-4.0, -5.0, 0.0]);
        assert_eq!(curve.direction, direction);
        assert_eq!(curve.horizontal, correction);
        assert!(late[0] > 0.0 && late[2] > 0.0 && late[1] > 0.0);
        let mut vertical = DiveCurve::new([0.0; 3], [0.0, 1.0, 0.0]);
        assert_eq!(vertical.velocity(0.0, [0.0; 3]), [0.0; 3]);
    }
}
