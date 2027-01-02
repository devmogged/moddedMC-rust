//! Native recruit AI goals, shared by all 12 registered recruit classes.
//! Ownership and orders are saved per mob; runtime goal memory is transient.
//! Attack filtering consults the save-global faction and treaty policy.
//! The original NeoForge target selector and formation code are far larger;
//! host capabilities are described in INTEGRATION.md.

mod fire;
mod float;
mod owner_hit;
mod watch;

pub(crate) use owner_hit::clear as clear_owner_hit;

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::{
        ENTITY_ALIVE, Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::{self, Goal, MobAi, StatefulGoal, goal_control, goal_phase},
    tick_count,
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS,
    factions::{self, Factions, Relation},
    model::{Aggression, Class, Order, Recruit},
};

const FOLLOW: u64 = 1;
const GUARD_TARGET: u64 = 2;
const FIGHT: u64 = 3;
const WANDER: u64 = 4;
const MOVE_TO: u64 = 5;
const PATROL: u64 = 6;
const MOUNT: u64 = 7;
const STRATEGIC_FIRE: u64 = 8;
const SHIELD: u64 = 9;
const PROVISION_HORSE: u64 = 10;
const UPKEEP: u64 = 11;
const REST: u64 = 12;
const FLEE_FIRE: u64 = 13;
const FLOAT: u64 = 14;
const QUAFF: u64 = 15;
const WATCH_PLAYER: u64 = 16;
const LOOK_AROUND: u64 = 17;
const PRESENCE: u64 = 18;

static LIVE_RECRUITS: AtomicUsize = AtomicUsize::new(0);
static PRESENCE_TRACKED: AtomicBool = AtomicBool::new(false);

pub(crate) fn has_live_recruits() -> bool {
    !PRESENCE_TRACKED.load(Ordering::Acquire) || LIVE_RECRUITS.load(Ordering::Acquire) > 0
}

struct RecruitPresence;

impl Default for RecruitPresence {
    fn default() -> Self {
        LIVE_RECRUITS.fetch_add(1, Ordering::Release);
        Self
    }
}

impl Drop for RecruitPresence {
    fn drop(&mut self) {
        LIVE_RECRUITS.fetch_sub(1, Ordering::Release);
    }
}

impl StatefulGoal for RecruitPresence {
    fn can_start(&mut self, _world: World<'_>, _mob: Entity<'_>) -> bool {
        false
    }
}

// RecruitWanderGoal restricts ground wandering to 20 blocks from goal start.
const PATROL_DISTANCE: f64 = 20.0;
const WATER_PATROL_DISTANCE: f64 = 150.0;
// Java compares squared distance directly to 9 and 7.
const FOLLOW_START_SQUARED: f64 = 9.0;
const FOLLOW_STOP_SQUARED: f64 = 7.0;
// RecruitHoldPosGoal.java:38–46 compares squared distance to 0.3.
const HOLD_DISTANCE_SQUARED: f64 = 0.3;
const RETURN_DISTANCE: f64 = 1.5;
const TARGET_SCAN_INFLATION: f64 = 40.0;
const MELEE_TARGET_RETENTION: f64 = 36.0;

#[derive(Default)]
struct RecruitAiRuntime {
    fleeing: bool,
    last_float_check: i64,
    owner_hit: owner_hit::Cursor,
    defense: DefenseMemory,
    next_attack: Option<u64>,
    melee_pathing: u64,
    bow_draw: Option<BowDraw>,
    crossbow_charge: Option<CrossbowCharge>,
    wander_memory: Option<WanderMemory>,
    hold_retry: u8,
    move_retry: u64,
    follow_retry: u64,
    protected: Option<ProtectedTarget>,
    face_rotation: Option<FaceRotation>,
    look: Option<watch::Look>,
    cavalry_charge: Option<ChargeRun>,
    dismount_cooldown: Option<DismountCooldown>,
}

static RUNTIME: LazyLock<Mutex<HashMap<i32, RecruitAiRuntime>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn runtime() -> std::sync::MutexGuard<'static, HashMap<i32, RecruitAiRuntime>> {
    RUNTIME.lock().unwrap_or_else(PoisonError::into_inner)
}

// RecruitDismountEntity.java:22–39 prevents incidental riding for 180 ticks
// after a deliberate dismount. This is transient, like the source counter.
struct DismountCooldown {
    owner: Option<[u8; 16]>,
    epoch: u64,
    until: u64,
}

impl DismountCooldown {
    fn new(state: &Recruit, now: u64) -> Self {
        Self {
            owner: state.owner,
            epoch: state.ownership_epoch,
            until: now.saturating_add(180),
        }
    }

    fn active(&self, state: &Recruit, now: u64) -> bool {
        now < self.until
            && self.owner == state.owner
            && self.epoch == state.ownership_epoch
            && !matches!(
                state.target_order,
                Some(crate::orders::TargetOrder::Mount(..))
            )
    }
}

pub(crate) fn begin_dismount(id: i32, state: &Recruit) {
    runtime().entry(id).or_default().dismount_cooldown =
        Some(DismountCooldown::new(state, tick_count()));
}

pub(crate) fn cancel_dismount(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.dismount_cooldown = None;
    }
}

fn dismount_cooldown_active(mob: Entity<'_>, state: &Recruit) -> bool {
    let mut map = runtime();
    let Some(rt) = map.get_mut(&mob.id()) else {
        return false;
    };
    let Some(cooldown) = rt.dismount_cooldown.as_ref() else {
        return false;
    };
    if !cooldown.active(state, tick_count()) {
        rt.dismount_cooldown = None;
        return false;
    }
    true
}

fn tick_dismount(mob: Entity<'_>, state: &Recruit) {
    if dismount_cooldown_active(mob, state) && mob.vehicle().is_some() {
        let _ = mob.stop_riding();
    }
}

struct ChargeRun {
    target: i32,
    exit: Option<([f64; 3], u64)>,
    sampled_at: u64,
    last_block: Pos,
}

// AbstractRecruitEntity.java:193–198,261–266: rotate for 40 idle ticks,
// without consuming the timer while navigation is active.
struct FaceRotation {
    yaw: f32,
    remaining: u8,
}

impl FaceRotation {
    fn tick(&mut self, navigating: bool) -> Option<EntityChange> {
        if navigating || self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        Some(EntityChange {
            mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
            yaw: self.yaw,
            head_yaw: self.yaw,
            body_yaw: self.yaw,
            ..Default::default()
        })
    }
}

pub fn request_face(world: World<'_>, mob: Entity<'_>, state: &Recruit, yaw: f32) {
    let remaining = if crate::captain::mounted(world, mob, state) {
        200
    } else {
        40
    };
    runtime().entry(mob.id()).or_default().face_rotation = Some(FaceRotation { yaw, remaining });
}

pub(crate) fn face_yaw(id: i32) -> Option<f32> {
    runtime()
        .get(&id)
        .and_then(|rt| rt.face_rotation.as_ref())
        .map(|rotation| rotation.yaw)
}

fn tick_face(ai: MobAi, mob: Entity<'_>) {
    let change = {
        let mut map = runtime();
        let Some(rt) = map.get_mut(&mob.id()) else {
            return;
        };
        let Some(rotation) = rt.face_rotation.as_mut() else {
            return;
        };
        let change = rotation.tick(ai.navigating(mob));
        if rotation.remaining == 0 {
            rt.face_rotation = None;
        }
        change
    };
    if let Some(change) = change {
        mob.change(&change);
    }
}

struct WanderMemory {
    home: [f64; 3],
    next_move: u64,
}

impl WanderMemory {
    fn new(home: [f64; 3], now: u64) -> Self {
        Self {
            home,
            next_move: now,
        }
    }

    fn next_seed(&mut self, id: i32, now: u64) -> Option<u64> {
        if now < self.next_move {
            return None;
        }
        let seed = (id as i64 as u64)
            .wrapping_mul(0x9E3779B97F4A7C15)
            .wrapping_add(now);
        // The source chooses a new ground destination every 200–249 ticks.
        self.next_move = now.saturating_add(200 + seed % 50);
        Some(seed)
    }
}

// RecruitWanderGoal.java:101–110 expands the search in water (32 horizontal,
// 16 vertical, 150 home restriction), preferring land over DefaultRandomPos.
fn wander_destination(
    home: [f64; 3],
    current: [f64; 3],
    seed: u64,
    in_water: bool,
    mut accept: impl FnMut(Pos) -> Option<f32>,
    mut fallback: impl FnMut(Pos) -> Option<f32>,
    mut reachable: impl FnMut([f64; 3]) -> bool,
) -> Option<[f64; 3]> {
    let block = |point: [f64; 3]| Pos {
        x: point[0].floor() as i32,
        y: point[1].floor() as i32,
        z: point[2].floor() as i32,
    };
    let center = |pos: Pos| {
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ]
    };
    let origin = block(current);
    let (radius, leash) = if in_water {
        (32, WATER_PATROL_DISTANCE)
    } else {
        (10, PATROL_DISTANCE)
    };
    if near(current, home, leash) {
        let mut candidates = Vec::new();
        let mut dry = Vec::new();
        for attempt in 0..10u64 {
            let sample = seed.wrapping_add(attempt.wrapping_mul(0x9E3779B97F4A7C15));
            let span = (radius * 2 + 1) as u64;
            let dx = (sample.rotate_left(17) % span) as i32 - radius;
            let dz = (sample.rotate_left(33) % span) as i32 - radius;
            if dx == 0 && dz == 0 {
                continue;
            }
            // Prefer the current elevation, but permit a one-block step.
            let water_dy = (sample.rotate_left(49) % 33) as i32 - 16;
            let heights = [0, 1, -1, water_dy];
            for &dy in &heights[..if in_water { 4 } else { 3 }] {
                let pos = Pos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                };
                let target = center(pos);
                if near(target, home, leash) {
                    if let Some(score) = accept(pos) {
                        dry.push((target, score));
                    } else if in_water {
                        candidates.push(pos);
                    }
                }
            }
        }
        dry.sort_by(|a, b| b.1.total_cmp(&a.1));
        if let Some((target, _)) = dry.into_iter().find(|&(target, _)| reachable(target)) {
            return Some(target);
        }
        let mut wet: Vec<_> = candidates
            .into_iter()
            .filter_map(|pos| Some((center(pos), fallback(pos)?)))
            .collect();
        wet.sort_by(|a, b| b.1.total_cmp(&a.1));
        if let Some((target, _)) = wet.into_iter().find(|&(target, _)| reachable(target)) {
            return Some(target);
        }
    }
    let pos = block(home);
    let target = center(pos);
    (accept(pos).is_some() && reachable(target)).then_some(target)
}

fn standable(
    feet: Pos,
    support: impl FnOnce(Pos) -> bool,
    mut clear: impl FnMut(Pos) -> bool,
) -> bool {
    support(Pos {
        y: feet.y - 1,
        ..feet
    }) && clear(feet)
        && clear(Pos {
            y: feet.y + 1,
            ..feet
        })
}

pub fn register(ai: MobAi, reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    // AbstractRecruitEntity registers door interaction at priority 6. Reuse
    // native wooden-door handling; this does not implement the original's
    // fence-gate or neighboring-door behavior.
    ai.add_navigation_goal(
        reg,
        kind,
        moddedmc_api::mob_ai::native_goal_kind::OPEN_DOOR,
        6,
        1.0,
    )?;

    if matches!(Class::from_id(kind), Some(Class::Horseman | Class::Nomad)) {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: PROVISION_HORSE,
                priority: 0,
                controls: 0,
            },
        )?;
    }
    for (key, priority, controls) in [
        (FLOAT, 0, goal_control::JUMP),
        (GUARD_TARGET, 1, goal_control::TARGET),
        (QUAFF, 1, 0),
        (FLEE_FIRE, 1, goal_control::REDUCED_TICK),
        (FIGHT, 2, goal_control::MOVE | goal_control::LOOK),
        (SHIELD, 2, 0),
        (UPKEEP, 3, goal_control::MOVE | goal_control::LOOK),
        (MOUNT, 3, goal_control::MOVE),
        (STRATEGIC_FIRE, 3, goal_control::LOOK),
        (MOVE_TO, 3, goal_control::MOVE),
        (PATROL, 3, goal_control::MOVE),
        (REST, 4, goal_control::MOVE | goal_control::LOOK),
        (FOLLOW, 4, goal_control::MOVE),
        (WANDER, 8, goal_control::MOVE),
        (
            WATCH_PLAYER,
            11,
            goal_control::LOOK | goal_control::REDUCED_TICK,
        ),
        (LOOK_AROUND, 12, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key,
                priority,
                controls,
            },
        )?;
    }
    if let Ok(stateful) = mob_ai::require_stateful_goals() {
        stateful.add::<RecruitPresence>(
            reg,
            &Goal {
                kind,
                key: PRESENCE,
                priority: 15,
                controls: 0,
            },
        )?;
        PRESENCE_TRACKED.store(true, Ordering::Release);
    }
    Ok(())
}

pub fn clear(id: i32) {
    crate::noble::clear_bed(id);
    runtime().remove(&id);
}

pub(crate) fn state(mob: Entity<'_>) -> Option<Recruit> {
    let mobs = MOBS.get()?;
    let class = Class::from_id(mobs.kind(mob)?)?;
    let bytes = mobs.state(mob)?;
    if bytes.is_empty() {
        let state = Recruit::new(class, mob.view()?.position);
        return mobs.set_state(mob, &state.encode()).then_some(state);
    }
    let state = Recruit::decode(&bytes)?;
    (state.class == class).then_some(state)
}

fn near(a: [f64; 3], b: [f64; 3], radius: f64) -> bool {
    distance_squared(a, b) <= radius * radius
}

fn with_cavalry_mount<T>(
    world: World<'_>,
    mob: Entity<'_>,
    use_mount: impl FnOnce(Entity<'_>) -> Option<T>,
) -> Option<T> {
    ENTITIES
        .get()?
        .with_entity(world, mob.vehicle()?, |mount| {
            if mount.flags() & ENTITY_ALIVE == 0 || !mount.is_equine() {
                return None;
            }
            use_mount(mount)
        })?
}

fn mounted_position(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    with_cavalry_mount(world, mob, |mount| mount.view().map(|view| view.position))
}

fn cavalry_momentum(world: World<'_>, rider: Entity<'_>) {
    let Some(impulse) = rider.view().map(|view| view.motion) else {
        return;
    };
    if impulse == [0.; 3] || !impulse.iter().all(|axis| axis.is_finite()) {
        return;
    }
    // HorsemanEntity.aiStep and NomadEntity.aiStep carry twice the rider's
    // movement into the horse, in addition to the mount's own navigation.
    let _ = with_cavalry_mount(world, rider, |mount| {
        let motion = mount.view()?.motion;
        let combined = std::array::from_fn(|axis| motion[axis] + impulse[axis] * 2.);
        Some(mount.change(&EntityChange {
            mask: SET_MOTION,
            motion: combined,
            ..Default::default()
        }))
    });
}

fn navigation_position(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    mounted_position(world, mob).or_else(|| mob.view().map(|view| view.position))
}

fn cavalry_mount_kind(
    class: Class,
    desert: bool,
    draw: impl FnOnce(i32) -> Option<i32>,
) -> &'static str {
    let chance = if class == Class::Horseman { 2 } else { 3 };
    if desert && draw(chance) == Some(0) {
        "minecraft:camel"
    } else {
        "minecraft:horse"
    }
}

fn desert_cavalry(world: World<'_>, state: &Recruit) -> bool {
    if let Some(villager) = state.original_villager.as_deref()
        && let Ok(snapshot) = fastnbt::from_bytes::<fastnbt::Value>(villager)
        && let fastnbt::Value::Compound(fields) = snapshot
        && let Some(fastnbt::Value::Compound(data)) = fields.get("VillagerData")
        && let Some(fastnbt::Value::String(kind)) = data.get("type")
    {
        return matches!(kind.as_str(), "minecraft:desert" | "desert");
    }
    let [x, y, z] = state.anchor.map(|value| value.floor() as i32);
    let pos = Pos { x, y, z };
    [
        "minecraft:desert",
        "minecraft:eroded_badlands",
        "#c:is_desert",
    ]
    .into_iter()
    .any(|biome| world.in_biome(pos, biome) == Some(true))
        || (world.in_biome(pos, "#c:is_sandy") == Some(true)
            && world.in_biome(pos, "#c:is_wet_overworld") == Some(false))
}

// HorsemanEntity and NomadEntity provision their mount once. The saved flag
// survives both deliberate dismounts and loss of a horse.
fn provision_horse(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    if state.had_horse
        || (!crate::config::cavalry_horses() && state.patrol.is_none())
        || !matches!(state.class, Class::Horseman | Class::Nomad)
    {
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get())
            else {
                return false;
            };
            let mut next = state.clone();
            next.had_horse = true;
            if let Some(vehicle) = mob.vehicle() {
                if mounted_position(world, mob).is_some() {
                    next.remembered_mount = entities
                        .with_entity(world, vehicle, |mount| mobs.uuid(mount))
                        .flatten();
                    let _ = mobs.set_state(mob, &next.encode());
                }
                return false;
            }
            if phase != goal_phase::START && !tick_count().is_multiple_of(20) {
                return false;
            }
            let Some(view) = mob.view() else {
                return false;
            };
            let kind = cavalry_mount_kind(state.class, desert_cavalry(world, state), |limit| {
                world.random_int(limit)
            });
            let Some(id) = mobs.spawn(world, kind, view.position) else {
                return false;
            };
            let prepared = entities
                .with_entity(world, id, |horse| {
                    (ai.prepare_horse(horse, state.owner) && mobs.make_persistent(horse))
                        .then(|| mobs.uuid(horse))
                        .flatten()
                })
                .flatten();
            if let Some(uuid) = prepared {
                ai.stop(mob);
                next.remembered_mount = Some(uuid);
                if mob.start_riding(id, false) {
                    if mobs.set_state(mob, &next.encode()) {
                        return false;
                    }
                    let _ = mob.stop_riding();
                }
            }
            let _ = entities.with_entity(world, id, |horse| horse.discard());
            false
        }
        _ => false,
    }
}

pub(crate) fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(left, right)| (left - right).powi(2))
        .sum::<f64>()
}

fn at_order_anchor(state: &Recruit, position: [f64; 3]) -> bool {
    if state.order == Order::Return {
        near(position, state.anchor, RETURN_DISTANCE)
    } else {
        distance_squared(position, state.anchor) < HOLD_DISTANCE_SQUARED
    }
}

// RecruitMeleeAttackGoal.java:134–143 limits hold-position melee targets
// to strictly less than 20 blocks from the saved post.
fn within_melee_post(state: &Recruit, target: [f64; 3]) -> bool {
    state.is_ranged_weapon()
        || !matches!(state.order, Order::Hold | Order::HoldHere)
        || distance_squared(state.anchor, target) < 400.0
}

/// Spread a squad into a deterministic low-density ring around its leader.
/// This avoids all recruited villagers pathing toward one block when dozens
/// of owners issue the same Follow command at once. UUID makes the slot stable
/// across reboot without extra distributed global formation state.
fn formation_position(owner: [f64; 3], uuid: [u8; 16], group: Option<[u8; 16]>) -> [f64; 3] {
    let salt = group.map_or(0u16, |bytes| u16::from_be_bytes([bytes[14], bytes[15]]));
    let hash =
        u16::from_be_bytes([uuid[0], uuid[1]]) ^ u16::from_be_bytes([uuid[14], uuid[15]]) ^ salt;
    const OFFSETS: [(f64, f64); 16] = [
        (-2.5, -2.5),
        (0., -3.5),
        (2.5, -2.5),
        (3.5, 0.),
        (2.5, 2.5),
        (0., 3.5),
        (-2.5, 2.5),
        (-3.5, 0.),
        (-5., -5.),
        (0., -6.),
        (5., -5.),
        (6., 0.),
        (5., 5.),
        (0., 6.),
        (-5., 5.),
        (-6., 0.),
    ];
    let (dx, dz) = OFFSETS[usize::from(hash) % OFFSETS.len()];
    [owner[0] + dx, owner[1], owner[2] + dz]
}

pub(crate) fn owner_position(world: World<'_>, owner: [u8; 16]) -> Option<[f64; 3]> {
    owner_pose(world, owner).map(|(position, _, _)| position)
}

pub(crate) fn mounted_destination(world: World<'_>, state: &Recruit) -> Option<[f64; 3]> {
    state
        .move_target
        .map(|pos| pos.map(|value| f64::from(value) + 0.5))
        .or_else(|| match (state.order, state.target_order) {
            (Order::Protect, Some(crate::orders::TargetOrder::Protect(target))) => {
                let id = MOBS.get()?.by_uuid(world, &target)?;
                ENTITIES
                    .get()?
                    .with_entity(world, id, |target| target.view().map(|view| view.position))
                    .flatten()
            }
            (Order::Follow | Order::Protect, _) => owner_position(world, state.owner?),
            (Order::Hold | Order::HoldHere, _) => Some(state.anchor),
            _ => None,
        })
}

fn owner_pose(world: World<'_>, owner: [u8; 16]) -> Option<([f64; 3], f32, i32)> {
    let mobs = MOBS.get()?;
    let entities = ENTITIES.get()?;
    entities.with_entity(world, mobs.by_uuid(world, &owner)?, |e| {
        if e.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(e) == Some(3) {
            return None;
        }
        e.view().map(|view| (view.position, view.yaw, e.id()))
    })?
}

fn moving_formation_slot(center: [f64; 3], yaw: f32, [x, z]: [f64; 2]) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    [
        center[0] + cos * x - sin * z,
        center[1],
        center[2] + sin * x + cos * z,
    ]
}

fn may_target_owner(
    state: &Recruit,
    target: [u8; 16],
    factions: &Factions,
    now: u64,
    retaliating: bool,
) -> bool {
    let Some(owner) = state.owner else {
        return false;
    };
    if state.aggression == Aggression::Passive || owner == target {
        return false;
    }
    // Defense and retained targets use the guard's resolved teams in admit.
    // A saved player faction can be stale until the next scoreboard sync.
    if retaliating {
        return true;
    }
    let rules = crate::config::faction_rules();
    if !factions.can_harm(
        owner,
        target,
        now,
        rules.global_team.then_some(rules.friendly_fire),
    ) {
        return false;
    }
    // Neutral targets enemy factions and retaliates against attackers. Aggressive
    // and Raid also target neutral players/recruits; allies and treaties remain safe.
    state.aggression != Aggression::Neutral
        || factions.player_relation(owner, target) == Relation::Enemy
}

fn protects(state: &Recruit, uuid: [u8; 16]) -> bool {
    state.owner == Some(uuid)
        || state.target_order == Some(crate::orders::TargetOrder::Protect(uuid))
}

fn recruit_may_harm_recruit(state: &Recruit, other: &Recruit) -> bool {
    !crate::special::delivering(other)
        && !state.group.is_some_and(|group| other.group == Some(group))
        && !(state.owner.is_some() && state.owner == other.owner)
        // RecruitEvents.canAttackRecruit protects units escorting the same
        // living subject, even when their owners or roster groups differ.
        && !matches!(
            (state.target_order, other.target_order),
            (
                Some(crate::orders::TargetOrder::Protect(a)),
                Some(crate::orders::TargetOrder::Protect(b)),
            ) if a == b
        )
}

fn can_attack_recruit(
    state: &Recruit,
    other: &Recruit,
    factions: &Factions,
    now: u64,
    retaliating: bool,
) -> bool {
    let source_team = factions.recruit_team(state);
    let target_team = factions.recruit_team(other);
    let rules = crate::config::faction_rules();
    !crate::special::delivering(state)
        && recruit_may_harm_recruit(state, other)
        && state.aggression != Aggression::Passive
        && (state.owner.is_some() || source_team.is_some())
        && (other.owner.is_some() || target_team.is_some())
        && (retaliating
            || (factions.can_harm_factions(
                source_team,
                target_team,
                now,
                rules.global_team.then_some(rules.friendly_fire),
            ) && (state.aggression != Aggression::Neutral
                || source_team
                    .zip(target_team)
                    .is_some_and(|(a, b)| factions.relation(a, b) == Relation::Enemy))))
}

pub(crate) fn can_attack(state: &Recruit, world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    // Existing targets and projectile impacts must still pass diplomacy even
    // if they were acquired while defending the owner.
    target_allowed(state, world, mob, id, true, &std::cell::OnceCell::new())
}

pub(crate) fn target_allowed(
    state: &Recruit,
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    retaliating: bool,
    snapshot: &std::cell::OnceCell<Option<Factions>>,
) -> bool {
    target_allowed_if(
        state,
        world,
        mob,
        id,
        retaliating,
        snapshot,
        |_, _, _, _, _| true,
    )
}

// Let defense inspect the same entity and decoded state that passed the
// guard's attack policy. Ordinary scans need no secondary permission.
fn target_allowed_if(
    state: &Recruit,
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    retaliating: bool,
    snapshot: &std::cell::OnceCell<Option<Factions>>,
    check: impl FnOnce(
        Entity<'_>,
        Option<[u8; 16]>,
        Option<&Recruit>,
        Option<&str>,
        Option<&str>,
    ) -> bool,
) -> bool {
    if state.aggression == Aggression::Passive
        || (state.owner.is_none()
            && state.patrol.is_none()
            && state.retained_faction.is_none()
            && !state.village_guard)
    {
        return false;
    }
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    entities
        .with_entity(world, id, |enemy| {
            if enemy.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            let uuid = mobs.uuid(enemy);
            if uuid.is_some_and(|uuid| protects(state, uuid)) {
                return false;
            }
            // Check the guard even for ordinary scans and retained targets.
            // Otherwise a vetoed hostile can be picked again by the area scan.
            let admit = |player, recruit: Option<&Recruit>| {
                let teams = snapshot.get().and_then(Option::as_ref);
                let target = DefenseParty::team(enemy, recruit, teams);
                let Some(target) = target else {
                    return check(enemy, player, recruit, None, None);
                };
                // Non-player monsters normally have no team. Only a named
                // opponent needs the save-wide diplomacy lookup here.
                let policy;
                let teams = match teams {
                    Some(teams) => teams,
                    None => {
                        let Some(current) = factions::target_policy(world) else {
                            return false;
                        };
                        policy = current;
                        policy.as_ref()
                    }
                };
                let source = DefenseParty::team(mob, Some(state), Some(teams));
                team_permits(source.as_deref(), Some(&target), teams, || {
                    native_damage_allowed(world, mob.id(), id)
                }) && check(enemy, player, recruit, source.as_deref(), Some(&target))
            };
            let kind = mobs.kind(enemy);
            // AbstractRecruitEntity.java:1915–1919 rejects blacklisted types
            // before considering aggression or faction rules.
            if crate::config::target_blacklisted(kind.unwrap_or_else(|| enemy.type_id())) {
                return false;
            }
            if let Some(kind) = kind
                && let Some(recruit) = Class::from_id(kind)
            {
                if let Some(other) = mobs.state(enemy).and_then(|bytes| Recruit::decode(&bytes))
                    && other.class == recruit
                {
                    return snapshot
                        .get_or_init(|| factions::load(world))
                        .as_ref()
                        .is_some_and(|factions| {
                            can_attack_recruit(
                                state,
                                &other,
                                factions,
                                factions::now_seconds(),
                                retaliating,
                            )
                        })
                        && admit(None, Some(&other));
                }
                // Unowned and broken-state recruits are never considered enemy.
                return false;
            }
            if matches!(enemy.type_id(), "minecraft:player" | "player") {
                if state.village_guard && state.owner.is_none() {
                    return enemy
                        .view()
                        .is_some_and(|view| within_melee_post(state, view.position))
                        && mob.view().is_some_and(|view| {
                            crate::villages::hostile_player(world, view.position, enemy)
                        })
                        && admit(uuid, None);
                }
                if !matches!(mobs.game_mode(enemy), Some(0 | 2))
                    || enemy.is_attackable() == Some(false)
                    || !state
                        .owner
                        .and_then(|owner| mobs.by_uuid(world, &owner))
                        .is_some_and(|owner| {
                            EFFECTS
                                .get()
                                .is_some_and(|effects| effects.can_harm_player(world, owner, id))
                        })
                {
                    return false;
                }
                return uuid.is_some_and(|uuid| {
                    snapshot
                        .get_or_init(|| factions::load(world))
                        .as_ref()
                        .is_some_and(|factions| {
                            may_target_owner(
                                state,
                                uuid,
                                factions,
                                factions::now_seconds(),
                                retaliating,
                            )
                        })
                }) && admit(uuid, None);
            }
            hostile(enemy.type_id()) && admit(None, None)
        })
        .unwrap_or(false)
}

pub(crate) fn hostile(id: &str) -> bool {
    // AbstractRecruitEntity.java:1935-1950 (Recruits 1.15.2):
    // neutral recruits recognize vanilla Enemy implementations as monsters.
    matches!(
        id.strip_prefix("minecraft:").unwrap_or(id),
        "zombie"
            | "zombie_villager"
            | "giant"
            | "husk"
            | "drowned"
            | "skeleton"
            | "stray"
            | "bogged"
            | "spider"
            | "cave_spider"
            | "creeper"
            | "pillager"
            | "vindicator"
            | "evoker"
            | "illusioner"
            | "ravager"
            | "witch"
            | "phantom"
            | "enderman"
            | "endermite"
            | "silverfish"
            | "slime"
            | "magma_cube"
            | "blaze"
            | "breeze"
            | "ghast"
            | "piglin"
            | "piglin_brute"
            | "zombified_piglin"
            | "hoglin"
            | "zoglin"
            | "guardian"
            | "elder_guardian"
            | "shulker"
            | "warden"
            | "witherskeleton"
            | "wither_skeleton"
            | "ender_dragon"
            | "wither"
    )
}

#[derive(serde::Deserialize)]
struct ItemAttributes {
    value: Vec<ItemAttribute>,
}

#[derive(serde::Deserialize)]
struct ItemAttribute {
    #[serde(rename = "type")]
    attribute: String,
    slot: Option<String>,
    amount: f64,
    operation: String,
}

fn main_hand_attribute(
    modifiers: &[ItemAttribute],
    name: &str,
    base: f64,
    max: f64,
    spawn_modifier: f64,
) -> f64 {
    equipped_attribute(
        modifiers,
        name,
        &["hand", "mainhand"],
        base,
        max,
        spawn_modifier,
    )
}

fn equipped_attribute(
    modifiers: &[ItemAttribute],
    name: &str,
    slots: &[&str],
    base: f64,
    max: f64,
    spawn_modifier: f64,
) -> f64 {
    let (mut add, mut multiply_base, mut multiply_total) = (0., spawn_modifier, 1.);
    for modifier in modifiers {
        if modifier
            .attribute
            .strip_prefix("minecraft:")
            .unwrap_or(&modifier.attribute)
            != name
            || modifier
                .slot
                .as_deref()
                .is_some_and(|slot| slot != "any" && !slots.contains(&slot))
            || !modifier.amount.is_finite()
        {
            continue;
        }
        match modifier.operation.as_str() {
            "add_value" => add += modifier.amount,
            "add_multiplied_base" => multiply_base += modifier.amount,
            "add_multiplied_total" => multiply_total *= 1. + modifier.amount,
            _ => {}
        }
    }
    let value = (base + add) * (1. + multiply_base) * multiply_total;
    if value.is_nan() {
        base
    } else {
        value.clamp(0., max)
    }
}

fn read_stack_attributes(stack: &[u8]) -> Option<Vec<ItemAttribute>> {
    let stacks = moddedmc_api::stacks::require().ok()?;
    stacks
        .require_extension(moddedmc_api::stacks::StacksExtension::Component)
        .ok()?;
    match stacks.component(stack, "minecraft:attribute_modifiers") {
        Some(raw) => fastnbt::from_bytes::<ItemAttributes>(&raw)
            .ok()
            .map(|component| component.value),
        None => Some(Vec::new()),
    }
}

pub(crate) fn spare_attack_damage(stack: &[u8]) -> Option<f64> {
    let modifiers = read_stack_attributes(stack)?;
    Some(main_hand_attribute(
        &modifiers,
        "attack_damage",
        0.,
        2048.,
        0.,
    ))
}

pub(crate) fn spare_armor_attributes(stack: &[u8], slot: usize) -> Option<(f64, f64)> {
    let slot = ["feet", "legs", "chest", "head"].get(slot.checked_sub(2)?)?;
    let modifiers = read_stack_attributes(stack)?;
    let slots = ["armor", *slot];
    Some((
        equipped_attribute(&modifiers, "armor", &slots, 0., 30., 0.),
        equipped_attribute(&modifiers, "armor_toughness", &slots, 0., 20., 0.),
    ))
}

fn melee_damage_and_cooldown(state: &Recruit) -> (f32, u64) {
    let base = state.class.profile().damage + state.level_bonuses().1;
    let main = state.equipment[0].as_deref();
    let (damage, speed) = match main.and_then(read_stack_attributes) {
        Some(modifiers) => (
            main_hand_attribute(
                &modifiers,
                "attack_damage",
                f64::from(base),
                2048.,
                state.spawn_bonuses[1],
            ) as f32,
            main_hand_attribute(&modifiers, "attack_speed", 4., 1024., 0.),
        ),
        None => (
            ((base + state.weapon_damage_bonus()) * (1. + state.spawn_bonuses[1] as f32))
                .min(2048.),
            default_melee_speed(main.and_then(crate::model::item_id).as_deref()),
        ),
    };
    (
        damage * state.attack_multiplier(),
        melee_attack_interval(speed),
    )
}

// AttackUtil.java:19-28,43-48 uses round(20 / attack speed) + 7 after a swing.
fn melee_attack_interval(speed: f64) -> u64 {
    if speed == 0. {
        // Java's Math.round(infinity) narrows from Long.MAX_VALUE to -1 here.
        return 6;
    }
    ((20.0 / speed).round() as u64).saturating_add(7)
}

fn default_melee_speed(weapon: Option<&str>) -> f64 {
    match weapon {
        Some(
            "minecraft:wooden_sword"
            | "minecraft:copper_sword"
            | "minecraft:stone_sword"
            | "minecraft:golden_sword"
            | "minecraft:iron_sword"
            | "minecraft:diamond_sword"
            | "minecraft:netherite_sword",
        ) => 1.6,
        Some("minecraft:wooden_axe" | "minecraft:copper_axe" | "minecraft:stone_axe") => 0.8,
        Some("minecraft:iron_axe") => 0.9,
        Some("minecraft:golden_axe" | "minecraft:diamond_axe" | "minecraft:netherite_axe") => 1.0,
        Some("minecraft:trident") => 1.1,
        Some("minecraft:mace") => 0.6,
        _ => 4.0,
    }
}

fn level_knockback_resistance(state: &Recruit) -> f64 {
    state.class.base_knockback_resistance() + state.level_bonuses().2
}

pub(crate) fn sync_level_attributes(mob: Entity<'_>, state: &Recruit) {
    let Some(health) = crate::MOB_HEALTH.get() else {
        return;
    };
    let lifecycle = moddedmc_api::mobs::require_lifecycle().ok();
    let profile = state.class.profile();
    let (extra_health, damage, _, speed) = state.level_bonuses();
    let knockback = level_knockback_resistance(state);
    if lifecycle.and_then(|api| api.attribute_base(mob, "minecraft:knockback_resistance"))
        != Some(knockback)
    {
        let _ = health.set_attribute(mob, "minecraft:knockback_resistance", knockback);
    }
    if state.level <= 1 {
        return;
    }
    for (attribute, value) in [
        ("minecraft:max_health", profile.health + extra_health),
        (
            "minecraft:attack_damage",
            f64::from(profile.damage + damage),
        ),
        ("minecraft:movement_speed", profile.speed + speed),
    ] {
        if lifecycle.and_then(|api| api.attribute_base(mob, attribute)) != Some(value) {
            let _ = health.set_attribute(mob, attribute, value);
        }
    }
}

// AbstractRecruitEntity.java:1534-1560. Existing effects are left alone,
// including effects from other sources or the previous morale band.
fn morale_effects(morale: u8) -> &'static [(&'static str, u8)] {
    match morale {
        0..=19 => &[
            ("minecraft:weakness", 3),
            ("minecraft:slowness", 2),
            ("minecraft:nausea", 1),
        ],
        20..=39 => &[("minecraft:weakness", 1), ("minecraft:slowness", 1)],
        90..=100 => &[("minecraft:strength", 0), ("minecraft:resistance", 0)],
        _ => &[],
    }
}

pub(crate) fn apply_morale_effects(mob: Entity<'_>, state: &Recruit) {
    let Some(effects) = crate::EFFECTS.get() else {
        return;
    };
    for &(id, amplifier) in morale_effects(state.morale) {
        if effects.has_effect(mob, id) == Some(false) {
            let _ = effects.add_effect_with_flags(mob, id, 200, amplifier, false, false, true);
        }
    }
}

fn target_search_bounds(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (
        min.map(|coordinate| coordinate - TARGET_SCAN_INFLATION),
        max.map(|coordinate| coordinate + TARGET_SCAN_INFLATION),
    )
}

fn target_retention(state: &Recruit) -> f64 {
    if state.is_ranged_weapon() {
        crate::ranged::ABANDON_SQUARED.sqrt()
    } else {
        MELEE_TARGET_RETENTION
    }
}

fn visible_target(world: World<'_>, mob: Entity<'_>, state: &Recruit, id: i32) -> bool {
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return false;
    };
    entities
        .with_entity(world, id, |enemy| {
            enemy
                .view()
                .is_some_and(|view| within_melee_post(state, view.position))
                && ai.can_see(mob, enemy)
        })
        .unwrap_or(false)
}

// The escort, owner and self-defense goals each remember the hit
// timestamp on start. An old hit cannot keep overriding a new order.
#[derive(Clone, Copy)]
struct DefenseHit {
    subject: i32,
    attacker: i32,
    timestamp: i32,
}

impl DefenseHit {
    fn read(ai: MobAi, subject: Entity<'_>) -> Option<Self> {
        let (attacker, timestamp) = ai.last_hurt_by(subject)?;
        Some(Self {
            subject: subject.id(),
            attacker,
            timestamp,
        })
    }
}

// RecruitEvents.canAttack checks the victim's relationships independently.
// A passive recruit may be defended, even though it won't seek a target itself.
#[derive(Default)]
struct DefenseParty {
    id: i32,
    player: Option<[u8; 16]>,
    recruit: Option<Recruit>,
    team: Option<String>,
}

impl DefenseParty {
    fn read(entity: Entity<'_>, factions: &Factions) -> Option<Self> {
        let mobs = MOBS.get()?;
        if entity.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        let mut player = None;
        let mut recruit = None;
        if entity.as_player().is_some() {
            player = Some(mobs.uuid(entity)?);
        } else if let Some(class) = mobs.kind(entity).and_then(Class::from_id) {
            let other = Recruit::decode(&mobs.state(entity)?)?;
            if other.class != class {
                return None;
            }
            recruit = Some(other);
        }
        let team =
            Self::team(entity, recruit.as_ref(), Some(factions)).map(std::borrow::Cow::into_owned);
        Some(Self {
            id: entity.id(),
            player,
            recruit,
            team,
        })
    }

    fn team<'a>(
        entity: Entity<'_>,
        recruit: Option<&'a Recruit>,
        factions: Option<&'a Factions>,
    ) -> Option<std::borrow::Cow<'a, str>> {
        // A scoreboard move takes effect before the next faction sync.
        // A newly hired guard may still be waiting for its first team sync.
        if let Some(team) = MOBS.get()?.team(entity) {
            return Some(std::borrow::Cow::Owned(team));
        }
        // A player without a live team has left it, even if still on the roster.
        factions?
            .recruit_team(recruit?)
            .map(std::borrow::Cow::Borrowed)
    }

    fn may_harm(
        &self,
        attacker: &Self,
        factions: &Factions,
        native: impl FnOnce() -> bool,
    ) -> bool {
        if let Some(subject) = &self.recruit {
            if attacker.player.is_some_and(|uuid| protects(subject, uuid)) {
                return false;
            }
            if let Some(other) = &attacker.recruit
                && !recruit_may_harm_recruit(subject, other)
            {
                return false;
            }
        }
        team_permits(
            self.team.as_deref(),
            attacker.team.as_deref(),
            factions,
            native,
        )
    }
}

fn native_damage_allowed(world: World<'_>, source: i32, target: i32) -> bool {
    EFFECTS
        .get()
        .is_some_and(|effects| effects.teams_allow_damage(world, source, target))
}

// RecruitEvents.canHarmTeam reads the actual scoreboard flag. Unmanaged
// teams have no entry in the faction settings. Alliance is directional,
// whereas the treaty manager sorts its two keys.
fn team_permits(
    source: Option<&str>,
    target: Option<&str>,
    factions: &Factions,
    native: impl FnOnce() -> bool,
) -> bool {
    let (Some(a), Some(b)) = (source, target) else {
        return true;
    };
    // A saved faction name cannot establish native damage permission.
    native()
        && factions.relation(a, b) != Relation::Ally
        && (factions.treaties.is_empty() || !factions.treaty_active(a, b, factions::now_seconds()))
}

#[derive(Clone, Copy, Default)]
struct DefenseGoal {
    timestamp: i32,
    running: bool,
}

#[derive(Clone, Copy, Default)]
struct DefenseMemory {
    protected: DefenseGoal,
    owner: DefenseGoal,
    retaliation: DefenseGoal,
    // Only RecruitHurtByTargetGoal.start sets TargetGoal.targetMob.
    fallback: Option<i32>,
    unseen_ticks: u16,
}

impl DefenseMemory {
    fn running(&self) -> bool {
        self.protected.running || self.owner.running || self.retaliation.running
    }

    fn shared_target_cleared(&mut self) -> Option<i32> {
        self.protected.running = false;
        self.owner.running = false;
        self.fallback
    }

    fn stop(&mut self) {
        let _ = self.shared_target_cleared();
        self.retaliation.running = false;
        self.fallback = None;
        self.unseen_ticks = 0;
    }

    fn observe_fallback(&mut self, visible: bool) {
        // Java reduces 300 ticks for its half-rate selector. GUARD_TARGET
        // ticks every frame. Keep the memory private while cover blocks sight.
        if visible {
            self.unseen_ticks = 0;
        } else {
            self.unseen_ticks += 1;
            if self.unseen_ticks > 300 {
                self.stop();
            }
        }
    }

    fn select(
        &mut self,
        protected: Option<DefenseHit>,
        owner: Option<DefenseHit>,
        retaliation: Option<DefenseHit>,
        mut resolve: impl FnMut(i32) -> Option<(DefenseParty, bool)>,
        mut eligible: impl FnMut(i32, &DefenseParty) -> bool,
    ) -> Option<i32> {
        // The two flagless goals start first. RecruitHurtByTargetGoal
        // claims TARGET afterwards and can overwrite both in the same pass.
        let mut selected = None;
        let mut checked: Option<(i32, Option<(DefenseParty, bool)>)> = None;
        for (hit, goal, needs_subject_check) in [
            (protected, &mut self.protected, true),
            (owner, &mut self.owner, true),
            (retaliation, &mut self.retaliation, false),
        ] {
            let Some(hit) = hit else { continue };
            if goal.running || goal.timestamp == hit.timestamp || hit.subject == hit.attacker {
                continue;
            }
            if checked.as_ref().is_none_or(|(id, _)| *id != hit.attacker) {
                checked = Some((hit.attacker, resolve(hit.attacker)));
            }
            // Only RecruitHurtByTargetGoal ignores line of sight on start.
            // A hidden hit rejected by both subject goals can still start it.
            if let Some((_, Some((enemy, visible)))) = &checked
                && (!needs_subject_check || (*visible && eligible(hit.subject, enemy)))
            {
                goal.timestamp = hit.timestamp;
                goal.running = true;
                if !needs_subject_check {
                    self.fallback = Some(hit.attacker);
                    self.unseen_ticks = 0;
                }
                selected = Some(hit.attacker);
            }
        }
        selected
    }
}

fn defense_continues(
    center: [f64; 3],
    target: [f64; 3],
    range: f64,
    team: Option<&str>,
    other_team: Option<&str>,
) -> bool {
    near(center, target, range) && !(team.is_some() && team == other_team)
}

fn stop_defense(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.defense.stop();
    }
}

fn target_candidate(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> Option<i32> {
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return None;
    };
    let center = mob.view()?.position;

    // An owned recruit defends its captain and self when harmed, even in the
    // neutral state. Passive units never retaliate or seek targets.
    if state.aggression == Aggression::Passive
        || (state.owner.is_none()
            && state.patrol.is_none()
            && state.retained_faction.is_none()
            && !state.village_guard)
    {
        return None;
    }
    let factions = std::cell::OnceCell::new();
    if let Some(mobs) = MOBS.get() {
        // Only the owner's outgoing hit can designate an opponent. Read both
        // owner relations once, even when the owner is also the protectee.
        // getProtectingMob searches 64 blocks, even though movement uses 32.
        let escort_hit = |subject: Entity<'_>, hit: Option<DefenseHit>| {
            let hit = hit?;
            (subject.flags() & ENTITY_ALIVE != 0
                && overlaps_search(mob.body()?, subject.body()?, 64.0))
            .then_some(hit)
        };
        let protect = match state.target_order {
            Some(crate::orders::TargetOrder::Protect(uuid)) => Some(uuid),
            _ => None,
        };
        let (incoming, outgoing, mut protected) = state
            .owner
            .and_then(|uuid| {
                entities.with_entity(world, mobs.by_uuid(world, &uuid)?, |player| {
                    let hit = DefenseHit::read(*ai, player);
                    let escort = if protect == Some(uuid) {
                        escort_hit(player, hit)
                    } else {
                        None
                    };
                    (hit, owner_hit::read(*mobs, player, uuid), escort)
                })
            })
            .unwrap_or_default();
        if let Some(uuid) = protect.filter(|uuid| Some(*uuid) != state.owner) {
            protected = mobs.by_uuid(world, &uuid).and_then(|id| {
                entities.with_entity(world, id, |subject| {
                    escort_hit(subject, DefenseHit::read(*ai, subject))
                })?
            });
        }
        let retaliation = DefenseHit::read(*ai, mob);
        if protected.is_some() || incoming.is_some() || retaliation.is_some() {
            // Do not hold the runtime lock across host or diplomacy queries.
            let mut defense = runtime().entry(mob.id()).or_default().defense;
            let resolve = |id| {
                let mut party = None;
                target_allowed_if(
                    state,
                    world,
                    mob,
                    id,
                    true,
                    &factions,
                    |enemy, player, recruit, _, team| {
                        if !enemy
                            .view()
                            .is_some_and(|view| within_melee_post(state, view.position))
                        {
                            return false;
                        }
                        party = Some((
                            DefenseParty {
                                id: enemy.id(),
                                player,
                                recruit: recruit.cloned(),
                                team: team.map(str::to_owned),
                            },
                            ai.can_see(mob, enemy),
                        ));
                        true
                    },
                );
                party
            };
            let eligible = |id, enemy: &DefenseParty| {
                let Some(teams) = factions.get_or_init(|| factions::load(world)) else {
                    return false;
                };
                entities
                    .with_entity(world, id, |subject| {
                        DefenseParty::read(subject, teams).is_some_and(|subject| {
                            subject.may_harm(enemy, teams, || {
                                native_damage_allowed(world, id, enemy.id)
                            })
                        })
                    })
                    .unwrap_or(false)
            };
            if let Some(attacker) =
                defense.select(protected, incoming, retaliation, resolve, eligible)
            {
                runtime().entry(mob.id()).or_default().defense = defense;
                return Some(attacker);
            }
        }
        if let Some(target) = owner_hit::candidate(world, mob, state, outgoing)
            && target_allowed(state, world, mob, target, true, &factions)
            && visible_target(world, mob, state, target)
        {
            return Some(target);
        }
    }
    if state.village_guard
        && state.owner.is_none()
        && let Some(player) = entities
            .players(world)
            .into_iter()
            .find(|id| target_allowed(state, world, mob, *id, false, &factions))
    {
        return Some(player);
    }
    // AbstractRecruitEntity.searchForTargetsSync inflates the recruit's
    // bounding box, including when protecting another entity.
    let (body_min, body_max) = mob
        .body()
        .map_or((center, center), |body| (body.min, body.max));
    let (min, max) = target_search_bounds(body_min, body_max);
    let candidates = entities
        .entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter(|id| target_allowed(state, world, mob, *id, false, &factions))
        .filter_map(|id| {
            entities
                .with_entity(world, id, |enemy| {
                    let position = enemy.view()?.position;
                    (within_melee_post(state, position) && ai.can_see(mob, enemy))
                        .then_some((id, distance_squared(center, position)))
                })
                .flatten()
        });
    choose_nearby_target(candidates, |bound| world.random_int(bound).unwrap_or(0))
}

// AbstractRecruitEntity.searchForTargetsSync draws from the ten nearest
// eligible enemies. Keep that pool bounded even during large battles.
fn choose_nearby_target(
    candidates: impl IntoIterator<Item = (i32, f64)>,
    draw: impl FnOnce(i32) -> i32,
) -> Option<i32> {
    let mut nearest = [(0, 0.); 10];
    let mut len = 0;
    for candidate in candidates {
        let index = nearest[..len].partition_point(|&(_, distance)| distance <= candidate.1);
        if index == nearest.len() {
            continue;
        }
        len = (len + 1).min(nearest.len());
        nearest.copy_within(index..len - 1, index + 1);
        nearest[index] = candidate;
    }
    (len > 0).then(|| nearest[draw(len as i32) as usize].0)
}

// AbstractRecruitEntity.java:136–142,248–258: release occluded targets even
// when no attack goal is running, without raycasting every tick.
fn retained_target_visible(now: u64, id: i32, visible: impl FnOnce() -> bool) -> bool {
    !(now % 10 + id.rem_euclid(10) as u64).is_multiple_of(10) || visible()
}

// AbstractRecruitEntity.java:238-239 clears dead or removed targets every tick,
// independently of the area scan schedule.
fn validate_retained_target(
    target: Option<i32>,
    allowed: impl FnOnce(i32) -> bool,
    clear: impl FnOnce(),
) -> Option<i32> {
    let id = target?;
    if allowed(id) {
        Some(id)
    } else {
        clear();
        None
    }
}

// AbstractRecruitEntity.java:134-139,234-235,267-273 staggers idle scans.
fn idle_target_scan_due(now: u64, id: i32) -> bool {
    (now % 20 + id.rem_euclid(20) as u64).is_multiple_of(20)
}

// AbstractRecruitEntity.java:267-273 slows area scans to 60 ticks
// while a recruit has a living target.
fn engaged_target_scan_due(now: u64, id: i32) -> bool {
    (now % 60 + id.rem_euclid(60) as u64).is_multiple_of(60)
}

// AbstractRecruitEntity.java:205–224 heals injured recruits every server tick,
// including before hiring, as long as hunger is at least 70.
fn passive_heal_amount(hunger: u8, health: f32, maximum: f32) -> f32 {
    if hunger >= 70 && health < maximum {
        (1.0_f32 / 50.0).min(maximum - health)
    } else {
        0.0
    }
}

// RecruitEatGoal.java:23-35 runs for unowned recruits too, with morale
// evaluated before hunger. AbstractRecruitEntity.java:1513-1523 restricts
// morale penalties to owned recruits, but not recovery.
fn advance_periodic_needs(
    state: &mut Recruit,
    morale_due: bool,
    healthy: impl FnOnce() -> bool,
) -> bool {
    let morale_changed = morale_due && state.update_morale(healthy());
    state.needs_interval() || morale_changed
}

fn guard(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START => {
            owner_hit::start(world, mob, state);
            if state.spawn_bonuses != [0.; 4]
                && let Ok(attributes) = moddedmc_api::mobs::require_attribute_modifiers()
            {
                use moddedmc_api::mobs::AttributeOperation;
                for ((attribute, id), bonus) in [
                    ("minecraft:max_health", "recruits:health_bonus"),
                    ("minecraft:attack_damage", "recruits:attack_bonus"),
                    ("minecraft:knockback_resistance", "recruits:knockback_bonus"),
                    ("minecraft:movement_speed", "recruits:speed_bonus"),
                ]
                .into_iter()
                .zip(state.spawn_bonuses)
                {
                    let _ = attributes.set(
                        mob,
                        attribute,
                        id,
                        bonus,
                        AttributeOperation::AddMultipliedBase,
                        true,
                    );
                }
            }
            false
        }
        goal_phase::STOP => {
            stop_defense(mob.id());
            let _ = ai.set_target(world, mob, None);
            false
        }
        goal_phase::TICK => {
            if state.hunger >= 70
                && let Some(mobs) = MOBS.get()
                && let Some((health, maximum)) = mobs.health(mob)
            {
                let amount = passive_heal_amount(state.hunger, health, maximum);
                if amount > 0.0 {
                    let _ = mobs.heal(mob, amount);
                }
            }
            // RecruitEatGoal.java:23-35 skips periodic morale and hunger when disabled.
            if crate::config::update_hunger_and_morale()
                && tick_count().is_multiple_of(20)
                && let Some(mobs) = MOBS.get()
            {
                let mut next = state.clone();
                let morale_due = tick_count().is_multiple_of(1200);
                let mut changed = advance_periodic_needs(&mut next, morale_due, || {
                    mobs.health(mob)
                        .is_some_and(|(health, maximum)| health >= maximum * 0.85)
                });
                // updateHunger applies starvation before RecruitEatGoal.canUse
                // checks whether eating can start. Publish the hunger first so
                // lethal damage and damage callbacks see the pre-meal inventory.
                if let Some(amount) = next.starvation_damage(crate::config::starving()) {
                    if changed && !mobs.set_state(mob, &next.encode()) {
                        return false;
                    }
                    let _ = mob.hurt("minecraft:starve", amount);
                    if mob.flags() & ENTITY_ALIVE == 0 {
                        return false;
                    }
                    let Some(current) = self::state(mob) else {
                        return false;
                    };
                    next = current;
                    changed = false;
                }
                let eaten = if !next.food_reserve.is_empty()
                    && crate::shield::idle_hands(mob)
                    && mobs.health(mob).is_some_and(|(health, maximum)| {
                        next.needs_to_eat(health, maximum, ai.target(mob).is_some())
                    }) {
                    crate::units::eat_reserved(mob, &mut next)
                } else {
                    None
                };
                if eaten.is_some() || !changed || mobs.set_state(mob, &next.encode()) {
                    if morale_due && state.class != Class::Noble {
                        apply_morale_effects(mob, &next);
                    }
                    if let Some(amount) = eaten {
                        let _ = mobs.heal(mob, amount);
                    }
                }
            }
            if state.owner.is_none()
                && state.patrol.is_none()
                && state.retained_faction.is_none()
                && !state.village_guard
            {
                stop_defense(mob.id());
                if ai.target(mob).is_some() {
                    let _ = ai.set_target(world, mob, None);
                }
                return false;
            }
            tick_face(*ai, mob);
            if (state.route.is_some() && crate::routes::retreat_if_needed(world, mob))
                || state.aggression == Aggression::Passive
                || crate::tactics::ignoring(world, mob, state)
                || matches!(
                    state.mission,
                    Some(crate::special::Mission::Messenger { .. })
                )
            {
                owner_hit::pause(mob);
                stop_defense(mob.id());
                if ai.target(mob).is_some() {
                    let _ = ai.set_target(world, mob, None);
                }
                return false;
            }
            // TargetGoal.canContinueToUse follows the mob's shared current
            // target, even when a different goal selected it. The two flagless
            // goals never set a fallback target or require continued sight.
            let current = ai.target(mob);
            let (defending, fallback) = runtime()
                .get_mut(&mob.id())
                .filter(|rt| rt.defense.running())
                .map_or((false, None), |rt| {
                    let fallback = if current.is_none() {
                        rt.defense.shared_target_cleared()
                    } else {
                        None
                    };
                    (rt.defense.running(), fallback)
                });
            let mut position = None;
            let snapshot: std::cell::OnceCell<Option<Factions>> = std::cell::OnceCell::new();
            let inspect = |enemy: Entity<'_>,
                           _: Option<[u8; 16]>,
                           _: Option<&Recruit>,
                           source: Option<&str>,
                           other: Option<&str>| {
                position = enemy.view().map(|v| v.position);
                if !defending {
                    return true;
                }
                let Some((center, target)) = mob.view().zip(position) else {
                    return false;
                };
                let range = mob
                    .attribute_value("minecraft:follow_range")
                    .unwrap_or(state.class.profile().follow_range);
                defense_continues(center.position, target, range, source, other)
                    && within_melee_post(state, target)
            };
            let mut existing = validate_retained_target(
                current.or(fallback),
                |id| target_allowed_if(state, world, mob, id, true, &snapshot, inspect),
                || {
                    let _ = ai.set_target(world, mob, None);
                },
            );
            if defending && existing.is_none() {
                stop_defense(mob.id());
            }
            let helm = if state.class == Class::Captain && mob.vehicle().is_some() {
                mob.vehicle()
                    .filter(|_| crate::captain::mounted(world, mob, state))
            } else {
                None
            };
            if let Some(target) = fallback.and(existing) {
                // A clear order removes entity memories immediately. Recheck
                // the running goal independently, including sight on this tick.
                if helm.is_some() {
                    stop_defense(mob.id());
                } else {
                    let visible = visible_target(world, mob, state, target);
                    if let Some(rt) = runtime().get_mut(&mob.id()) {
                        rt.defense.observe_fallback(visible);
                    }
                    if visible {
                        if ai.set_target(world, mob, Some(target)) {
                            return false;
                        }
                        stop_defense(mob.id());
                    }
                }
                existing = None;
            }
            let choose_target = || {
                helm.map_or_else(
                    || target_candidate(world, mob, state),
                    |ship| crate::captain::target_candidate(world, mob, state, ship),
                )
            };
            if let Some(target) = existing {
                let center = mob.view().map(|v| v.position);
                if center.zip(position).is_some_and(|(a, b)| {
                    if helm.is_some() {
                        near(a, b, crate::captain::CONTACT_RANGE)
                    } else {
                        (defending || near(a, b, target_retention(state)))
                            && within_melee_post(state, b)
                    }
                }) {
                    if !retained_target_visible(tick_count(), mob.id(), || {
                        helm.map_or_else(
                            || visible_target(world, mob, state, target),
                            |ship| {
                                crate::captain::visible_contact(world, mob, ship, target).is_some()
                            },
                        )
                    }) {
                        // TargetGoal checks its own fallback on the next tick.
                        let _ = ai.set_target(world, mob, None);
                    } else if engaged_target_scan_due(tick_count(), mob.id())
                        && let Some(next) = choose_target()
                        && next != target
                    {
                        let _ = ai.set_target(world, mob, Some(next));
                    }
                    return false;
                }
            }
            // Mob goal selector already ticks each frame: avoid an area
            // scan every tick across large armies; fast retaliation handled above.
            if idle_target_scan_due(tick_count(), mob.id()) {
                let next = choose_target();
                if next != ai.target(mob) {
                    let _ = ai.set_target(world, mob, next);
                }
            }
            false
        }
        _ => false,
    }
}

// Mob::server_ai_step only asks CAN_START on alternate *entity* ticks.
// The server clock can be on either parity when a mob spawns. Leave both
// phases an opening in the staggered second; running goals keep their own
// tick cadence, including the once-per-second bed search.
pub(crate) fn idle_start_due(now: u64, id: i32) -> bool {
    (now % 20 + id.rem_euclid(20) as u64) % 20 < 2
}

// RecruitFollowOwnerGoal.java:27–30 checks eligibility at most every 10 ticks.
// shortcut: stagger by entity ID instead of retaining a per-goal timestamp.
// Pumpkin checks goal starts on alternate entity ticks, so each slot spans
// two server ticks to accommodate either selector phase.
fn follow_start_check_due(order: Order, now: u64, id: i32) -> bool {
    order != Order::Follow || (now >= 10 && (now % 10) / 2 == id.rem_euclid(5) as u64)
}

fn clear_follow_retry(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.follow_retry = 0;
    }
}

// RecruitFollowOwnerGoal.java:59–61,71–76: reset the path timer on start.
fn follow_retry_due(id: i32, now: u64, starting: bool) -> bool {
    move_retry_due(
        &mut runtime().entry(id).or_default().follow_retry,
        now,
        starting,
    )
}

// RecruitFollowOwnerGoal.tick requests adjustedTickDelay(5) when riding and
// adjustedTickDelay(10) on foot. Its original selector ticks every other game
// tick; this shared native FOLLOW goal also handles protect orders and ticks
// every game tick, so convert those 3 or 5 selector updates back to game ticks.
fn advance_owner_follow_retry(next: &mut u64, now: u64, starting: bool, mounted: bool) -> bool {
    let java_delay: u64 = if mounted { 5 } else { 10 };
    move_retry_due_at(next, now, starting, 2 * java_delay.div_ceil(2))
}

/// Java keeps a living-entity reference after the initial 32-block search.
/// Keep the equivalent cache transient and scoped to the order's owner and tenure.
#[derive(Clone, Copy, Eq, PartialEq)]
struct ProtectedTarget {
    owner: [u8; 16],
    epoch: u64,
    target: [u8; 16],
}

fn reconcile_protect_target(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> Option<Recruit> {
    let key = match (
        state.owner,
        state.order,
        state.target_order,
        state.army_leader,
    ) {
        (Some(owner), Order::Protect, Some(crate::orders::TargetOrder::Protect(target)), None) => {
            ProtectedTarget {
                owner,
                epoch: state.ownership_epoch,
                target,
            }
        }
        _ => {
            // Patrol leaders are assigned by the roster, not this goal.
            if let Some(rt) = runtime().get_mut(&mob.id()) {
                rt.protected = None;
            }
            return None;
        }
    };
    if let Some(rt) = runtime().get_mut(&mob.id()) {
        if rt.protected == Some(key) {
            return None;
        }
        // A different owner, tenure or target cannot inherit the old reference,
        // even if the new target is not loaded yet.
        rt.protected = None;
    }
    let mobs = MOBS.get()?;
    let target = mobs.by_uuid(world, &key.target)?;
    let source_box = mob.body()?;
    let target_box = ENTITIES.get()?.with_entity(world, target, |e| {
        // The existing death path informs the owner; absence is not evidence of death.
        (e.flags() & ENTITY_ALIVE != 0).then(|| e.body()).flatten()
    })??;
    if overlaps_recruit_search(source_box, target_box) {
        runtime().entry(mob.id()).or_default().protected = Some(key);
        return None;
    }
    // The UUID resolves to a live but never acquired target outside the search.
    // Vanilla clears protection without sending the target-death message.
    let mut next = state.clone();
    crate::units::set_hold_post(&mut next, mob.view()?.position);
    if !mobs.set_state(mob, &next.encode()) {
        return None;
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(rt) = runtime().get_mut(&mob.id()) {
        rt.protected = None;
    }
    Some(next)
}

// RecruitProtectEntityGoal.java:36–41,55–63: ground guards move at
// 1.15 only when farther than ten blocks from the protected entity.
fn protect_needs_move(position: [f64; 3], owner: [f64; 3], horseback: bool) -> bool {
    distance_squared(position, owner) > if horseback { 400.0 } else { 100.0 }
}

fn is_boat(entity: Entity<'_>) -> bool {
    crate::captain::vessel(entity).is_some() || vanilla_boat_kind(entity.type_id())
}

fn vanilla_boat_kind(kind: &str) -> bool {
    let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
    !kind.contains(':') && (kind == "boat" || kind.ends_with("_boat") || kind.ends_with("_raft"))
}

// RecruitProtectEntityGoal.checkMounts: keep the protect order and its UUID
// when boarding a protected entity's boat, or disembark when it does.
// A mounted equine boards and disembarks with its rider still in the saddle.
fn protect_boat(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> Option<Recruit> {
    if state.order != Order::Protect || mob.flags() & ENTITY_ALIVE == 0 || state.mission.is_some() {
        return None;
    }
    let owner = state.owner?;
    let protected = match state.target_order {
        Some(crate::orders::TargetOrder::Protect(uuid)) => uuid,
        None => owner,
        _ => return None,
    };
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let position = mob.view()?.position;
    let (alive, vehicle) =
        entities.with_entity(world, mobs.by_uuid(world, &protected)?, |target| {
            let alive = target.flags() & ENTITY_ALIVE != 0;
            let vehicle = (alive
                && mobs.game_mode(target) != Some(3)
                && target
                    .view()
                    .is_some_and(|view| near(position, view.position, 32.)))
            .then(|| target.vehicle());
            (alive, vehicle)
        })?;
    // RecruitProtectEntityGoal.tick clears protection when the observed
    // target dies. An unloaded or disconnected target is not evidence of death.
    // Army companions are released by the roster reconciliation path instead.
    if !alive && state.army_leader.is_none() {
        let mut next = state.clone();
        crate::units::set_hold_post(&mut next, position);
        if !mobs.set_state(mob, &next.encode()) {
            return None;
        }
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        if let Some(id) = mobs.by_uuid(world, &owner) {
            let name = mob.display_name().unwrap_or_else(|| "Recruit".into());
            let _ = entities.with_entity(world, id, |player| {
                mobs.message(
                    player,
                    &format!("{name}: The mob under protection has been killed."),
                    false,
                )
            });
        }
        return Some(next);
    }
    let vehicle = vehicle?;
    if dismount_cooldown_active(mob, state) {
        return None;
    }
    let own_vehicle = mob.vehicle();
    let equine = own_vehicle.filter(|id| {
        entities
            .with_entity(world, *id, |mount| mount.is_equine())
            .unwrap_or(false)
    });
    let boat_vehicle = |id| entities.with_entity(world, id, is_boat).unwrap_or(false);
    if state.class == Class::Captain && own_vehicle.is_some_and(boat_vehicle) {
        return None;
    }
    let Some(vehicle) = vehicle else {
        if let Some(equine) = equine {
            let _ = entities.with_entity(world, equine, |mount| {
                if mount.vehicle().is_some_and(boat_vehicle) {
                    mount.stop_riding();
                }
            });
        } else if own_vehicle.is_some_and(boat_vehicle) {
            let _ = mob.stop_riding();
        }
        return None;
    };
    // A protected rider changing to a horse (or another non-boat vehicle)
    // is not the same as disembarking on land.
    if !boat_vehicle(vehicle) {
        return None;
    }
    if own_vehicle == Some(vehicle) {
        return None;
    }
    let uuid = entities.with_entity(world, vehicle, |boat| {
        if !is_boat(boat) {
            return None;
        }
        mobs.uuid(boat)
    })??;
    let (id, destination) = crate::orders::mount_position(world, uuid, owner, state.class)?;
    if distance_squared(position, destination) >= 50. {
        if let Some(ai) = MOB_AI.get() {
            let _ = ai.walk_to(mob, destination, 1.15);
        }
        return None;
    }
    if let Some(equine) = equine {
        let _ = entities.with_entity(world, equine, |mount| {
            if mount.vehicle() != Some(id) {
                mount.start_riding(id, false);
            }
        });
        // Remember the horse, not the vehicle carrying it.
        return None;
    }
    if !mob.start_riding(id, false) {
        return None;
    }
    let mut next = state.clone();
    next.remembered_mount = Some(uuid);
    mobs.set_state(mob, &next.encode()).then_some(next)
}

// RecruitProtectEntityGoal.java:36–41,59–63: reset the path timer on
// start and retry every ten ticks while outside the protection radius.
fn protect_path_due(id: i32, now: u64, starting: bool, needs_move: bool) -> bool {
    needs_move && follow_retry_due(id, now, starting)
}

fn follow(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_follow_retry(mob.id());
        ai.stop(mob);
        return false;
    }
    let Some(owner) = state.owner else {
        return false;
    };
    if state.order != Order::Follow && state.order != Order::Protect {
        return false;
    }
    if phase == goal_phase::CAN_START
        && !follow_start_check_due(state.order, tick_count(), mob.id())
    {
        return false;
    }
    let follow_target = match state.target_order {
        Some(crate::orders::TargetOrder::Protect(target)) => target,
        _ => owner,
    };
    let companion = if let Some((leader, epoch)) = state.army_leader {
        if leader != follow_target {
            return false;
        }
        let Some(leader_state) = crate::routes::companion_leader(world, owner, leader, epoch)
        else {
            return false;
        };
        Some(leader_state)
    } else {
        None
    };
    let Some((owner_pos, yaw, observed_owner)) = owner_pose(world, follow_target) else {
        return false;
    };
    let patrol_slot = companion.as_ref().and_then(|leader| {
        crate::routes::companion_patrol_slot(
            world,
            state,
            MOBS.get()?.uuid(mob)?,
            leader,
            owner_pos,
        )
    });
    if let Some(mut target) = patrol_slot.or_else(|| {
        state
            .formation
            .map(|offset| moving_formation_slot(owner_pos, yaw, offset))
    }) {
        let pos = Pos {
            x: target[0].floor() as i32,
            y: target[1].floor() as i32,
            z: target[2].floor() as i32,
        };
        let clear = |feet: Pos| {
            (0..3).all(|dy| {
                world
                    .collision_shape(Pos {
                        y: feet.y + dy,
                        ..feet
                    })
                    .is_some_and(|shape| shape.is_empty())
            })
        };
        let y = if clear(pos) {
            pos.y
        } else {
            let Some(y) =
                world.surface_height(pos.x, pos.z, moddedmc_api::abi::heightmap::WORLD_SURFACE)
            else {
                return false;
            };
            if !clear(Pos { y, ..pos }) {
                return false;
            }
            y
        };
        target[1] = f64::from(y);
        let Some(position) = navigation_position(world, mob) else {
            return false;
        };
        let needs_move = distance_squared(position, target) > HOLD_DISTANCE_SQUARED;
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => needs_move,
            goal_phase::START | goal_phase::TICK => {
                if needs_move
                    && follow_retry_due(mob.id(), tick_count(), phase == goal_phase::START)
                {
                    let _ = ai.walk_to(mob, target, if patrol_slot.is_some() { 0.7 } else { 1.05 });
                }
                false
            }
            _ => false,
        };
    }
    // Follow the owner directly; squad formation offsets are only useful
    // for the separate protect order.
    let target = if state.order == Order::Protect {
        MOBS.get()
            .and_then(|mobs| mobs.uuid(mob))
            .map_or(owner_pos, |uuid| {
                formation_position(owner_pos, uuid, state.group)
            })
    } else {
        owner_pos
    };
    let Some(position) = navigation_position(world, mob) else {
        return false;
    };
    if state.order == Order::Protect {
        let needs_move =
            protect_needs_move(position, owner_pos, mounted_position(world, mob).is_some());
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => needs_move,
            goal_phase::START | goal_phase::TICK => {
                if protect_path_due(
                    mob.id(),
                    tick_count(),
                    phase == goal_phase::START,
                    needs_move,
                ) {
                    let _ = ai.walk_to(mob, target, 1.15);
                }
                if needs_move && mob.horizontal_collision() == Some(true) {
                    ai.request_jump(mob);
                }
                false
            }
            _ => false,
        };
    }
    match phase {
        goal_phase::CAN_START => {
            let threshold =
                FOLLOW_START_SQUARED + if ai.target(mob).is_some() { 50.0 } else { 0.0 };
            distance_squared(position, target) >= threshold
        }
        goal_phase::CONTINUE => {
            distance_squared(position, target) > FOLLOW_STOP_SQUARED && ai.navigating(mob)
        }
        goal_phase::START | goal_phase::TICK => {
            let mounted = mob.vehicle().is_some();
            let now = tick_count();
            let id = mob.id();
            let due = advance_owner_follow_retry(
                &mut runtime().entry(id).or_default().follow_retry,
                now,
                phase == goal_phase::START,
                mounted,
            );
            if due {
                // Preserve existing mounted and assigned-leader steering. This change
                // is only for an on-foot recruit following its own living player.
                if follow_target != owner || companion.is_some() || mounted {
                    ai.look_at(mob, owner_pos);
                } else if let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get())
                    && let Some(eyes) = entities
                        .with_entity(world, observed_owner, |player| {
                            if player.flags() & ENTITY_ALIVE == 0
                                || mobs.game_mode(player).is_none_or(|mode| mode == 3)
                                || mobs.uuid(player) != Some(owner)
                            {
                                return None;
                            }
                            let mut at = player.view()?.position;
                            at[1] += player.eye_height()?;
                            Some(at)
                        })
                        .flatten()
                {
                    ai.look_at(mob, eyes);
                }
                let _ = ai.walk_to(mob, target, 1.05);
            }
            false
        }
        _ => false,
    }
}

// Both native goal searches use the recruit collision box inflated by 32, not a sphere.
fn overlaps_recruit_search(
    recruit: moddedmc_api::abi::EntityBody,
    candidate: moddedmc_api::abi::EntityBody,
) -> bool {
    overlaps_search(recruit, candidate, 32.0)
}

fn overlaps_search(
    recruit: moddedmc_api::abi::EntityBody,
    candidate: moddedmc_api::abi::EntityBody,
    inflation: f64,
) -> bool {
    (0..3).all(|axis| {
        candidate.max[axis] > recruit.min[axis] - inflation
            && candidate.min[axis] < recruit.max[axis] + inflation
    })
}

pub(crate) fn in_mount_search(
    world: World<'_>,
    mob: Entity<'_>,
    target: i32,
    position: [f64; 3],
    target_pos: [f64; 3],
) -> bool {
    let boxes = mob.body().zip(
        ENTITIES
            .get()
            .and_then(|entities| entities.with_entity(world, target, |mount| mount.body())?),
    );
    boxes.map_or_else(
        || near(position, target_pos, 32.0),
        |(recruit, mount)| overlaps_recruit_search(recruit, mount),
    )
}

fn mount(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(ai), Some(mobs), Some(owner)) = (MOB_AI.get(), MOBS.get(), state.owner) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let Some(crate::orders::TargetOrder::Mount(target, seconds)) = state.target_order else {
        return false;
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            let now = tick_count();
            let mut mounted = mob.vehicle().is_some();
            if !mounted
                && (phase == goal_phase::START || now.is_multiple_of(10))
                && let Some((id, target_pos)) =
                    crate::orders::mount_position(world, target, owner, state.class)
                && let Some(view) = mob.view()
                && in_mount_search(world, mob, id, view.position, target_pos)
            {
                if distance_squared(view.position, target_pos) < 50. {
                    ai.stop(mob);
                    mounted = mob.start_riding(id, false);
                }
                if !mounted {
                    let _ = ai.walk_to(mob, target_pos, 1.15);
                }
            }
            if mounted || (phase == goal_phase::TICK && now.is_multiple_of(20)) {
                let mut next = state.clone();
                next.remembered_mount = Some(target);
                next.target_order = if mounted || seconds <= 1 {
                    None
                } else {
                    Some(crate::orders::TargetOrder::Mount(target, seconds - 1))
                };
                if next.target_order.is_none() {
                    next.anchor = mob.view().map_or(state.anchor, |view| view.position);
                    ai.stop(mob);
                }
                let _ = mobs.set_state(mob, &next.encode());
            }
            false
        }
        _ => false,
    }
}

// RecruitRangedBowAttackGoal.java:140–156: wait the distance-based interval,
// then draw for at least 20 ticks before releasing a shot.
#[derive(Default)]
struct BowDraw {
    target: Option<i32>,
    next_draw: u64,
    started: Option<u64>,
}

impl BowDraw {
    fn tick(&mut self, target: i32, now: u64, interval: u64, has_ammo: bool) -> bool {
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                ..Self::default()
            };
        }
        if let Some(started) = self.started {
            if !has_ammo {
                self.started = None;
            } else if now.saturating_sub(started) >= 20 {
                self.started = None;
                self.next_draw = now.saturating_add(interval);
                return true;
            }
        } else if now >= self.next_draw && has_ammo {
            self.started = Some(now);
        }
        false
    }
}

// CrossbowWeapon.java:44-46; RecruitRangedCrossbowAttackGoal.java:93-105,
// 171-231. Visibility accumulates during reload as well as aiming.
const CROSSBOW_LOAD_TICKS: u64 = 40;

#[derive(Clone, Copy, Default)]
enum CrossbowStage {
    #[default]
    Idle,
    Reload(Option<u64>),
    Aiming,
    Shoot,
}

#[derive(Default)]
struct CrossbowCharge {
    target: Option<i32>,
    stage: CrossbowStage,
    see_time: u64,
}

impl CrossbowCharge {
    fn tick(&mut self, target: i32, now: u64, has_ammo: bool) -> bool {
        if !has_ammo {
            *self = Self::default();
            return false;
        }
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                ..Self::default()
            };
        }
        self.see_time = self.see_time.saturating_add(1);
        self.stage = match self.stage {
            CrossbowStage::Idle => CrossbowStage::Reload(None),
            CrossbowStage::Reload(None) => CrossbowStage::Reload(Some(now)),
            CrossbowStage::Reload(Some(started))
                if now.saturating_sub(started) >= CROSSBOW_LOAD_TICKS =>
            {
                CrossbowStage::Aiming
            }
            CrossbowStage::Reload(started) => CrossbowStage::Reload(started),
            CrossbowStage::Aiming => {
                self.see_time = self.see_time.saturating_add(1);
                if self.see_time >= CROSSBOW_LOAD_TICKS {
                    self.see_time = 0;
                    CrossbowStage::Shoot
                } else {
                    CrossbowStage::Aiming
                }
            }
            CrossbowStage::Shoot => {
                self.stage = CrossbowStage::Idle;
                return true;
            }
        };
        false
    }
}

fn bow_tick(mob: Entity<'_>, target: i32, now: u64, interval: u64, has_ammo: bool) -> bool {
    let (ready, drawing) = {
        let mut map = runtime();
        let draw = map
            .entry(mob.id())
            .or_default()
            .bow_draw
            .get_or_insert_default();
        let ready = draw.tick(target, now, interval, has_ammo);
        (ready, draw.started.is_some())
    };
    crate::shield::ranged_use(mob, drawing);
    ready
}

fn crossbow_tick(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    target: i32,
    now: u64,
    has_ammo: bool,
) -> bool {
    let (ready, was_charged, charged, drawing) = {
        let mut map = runtime();
        let charge = map
            .entry(mob.id())
            .or_default()
            .crossbow_charge
            .get_or_insert_default();
        let was_charged = stage_charged(charge.stage);
        let ready = charge.tick(target, now, has_ammo);
        (
            ready,
            was_charged,
            stage_charged(charge.stage),
            matches!(charge.stage, CrossbowStage::Reload(Some(_))),
        )
    };
    crate::shield::ranged_use(mob, drawing);
    if charged != was_charged {
        crate::shield::sync_main_hand(mob, state, charged);
        if charged {
            crate::ranged::play_crossbow_load(world, mob);
        }
    }
    ready
}

fn stage_charged(stage: CrossbowStage) -> bool {
    matches!(stage, CrossbowStage::Aiming | CrossbowStage::Shoot)
}

fn crossbow_charged(id: i32) -> bool {
    runtime()
        .get(&id)
        .and_then(|rt| rt.crossbow_charge.as_ref())
        .is_some_and(|charge| stage_charged(charge.stage))
}

fn stop_ranged_use(mob: Entity<'_>, state: &Recruit) {
    crate::shield::ranged_use(mob, false);
    if clear_ranged_charge(mob.id()) {
        crate::shield::sync_main_hand(mob, state, false);
    }
}

fn clear_ranged_charge(id: i32) -> bool {
    let mut map = runtime();
    let Some(rt) = map.get_mut(&id) else {
        return false;
    };
    rt.bow_draw = None;
    rt.crossbow_charge
        .take()
        .is_some_and(|charge| stage_charged(charge.stage))
}

fn strategic_fire(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        stop_ranged_use(mob, state);
        return false;
    }
    let Some(crate::orders::TargetOrder::Fire(target)) = state.target_order else {
        return false;
    };
    let eligible = ai.target(mob).is_none()
        && crate::orders::can_fire(state)
        && !crate::upkeep::needs_visit(world, mob, state)
        && crate::ammo::available(state, crate::config::require_arrows());
    if !eligible {
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            if phase == goal_phase::START {
                stop_ranged_use(mob, state);
            }
            let Some(view) = mob.view() else {
                return false;
            };
            let to = target.map(f64::from);
            let distance = (to[0] - view.position[0]).hypot(to[2] - view.position[2]);
            ai.look_at(mob, [to[0], to[1] + 16., to[2]]);
            let ready = if state.class == Class::Crossbowman {
                crossbow_tick(world, mob, state, i32::MIN, tick_count(), true)
            } else {
                bow_tick(
                    mob,
                    i32::MIN,
                    tick_count(),
                    crate::ranged::bow_interval(distance) - 20,
                    true,
                )
            };
            if ready {
                crate::ranged::strategic_fire(world, mob, target, state);
            }
            false
        }
        _ => false,
    }
}

// RecruitMeleeAttackGoal.java:44,74 excludes active move orders.
fn combat_allowed(state: &Recruit, ranged_attack: bool) -> bool {
    ranged_attack || state.move_target.is_none()
}

// RecruitRangedCrossbowAttackGoal.java:249–267 and
// RecruitRangedBowAttackGoal.java:160–177 limit combat during active moves.
fn ranged_move_attack_allowed(state: &Recruit, position: [f64; 3], distance: f64) -> bool {
    let Some(destination) = state.move_target else {
        return true;
    };
    // Approximate Entity.getOnPos() using the block just below the feet.
    let on_pos = [
        position[0].floor(),
        (position[1] - 0.2).floor(),
        position[2].floor(),
    ];
    let post_distance = distance_squared(on_pos, destination.map(f64::from));
    match state.class {
        Class::Crossbowman => post_distance <= 15.0 && distance < 32.0,
        Class::Bowman => post_distance <= 150.0 && distance * distance < 320.0,
        _ => true,
    }
}

// RecruitRangedBowAttackGoal.java:180–188 and
// RecruitRangedCrossbowAttackGoal.java:275–282 leave navigation to the follow
// goal when the owner is farther than ten blocks.
fn ranged_follow_destination(
    state: &Recruit,
    position: [f64; 3],
    owner: Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    owner.filter(|owner| {
        matches!(state.class, Class::Bowman | Class::Crossbowman)
            && state.order == Order::Follow
            && distance_squared(position, *owner) > 100.
    })
}

// RecruitRangedBowAttackGoal.java:109–113,180–202; BowmanEntity.java:249–258.
fn bowman_retreat(
    state: &Recruit,
    position: [f64; 3],
    target: [f64; 3],
    owner: Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    if state.class != Class::Bowman
        || !state.is_ranged_weapon()
        || !match state.order {
            Order::Wander => true,
            Order::Follow => owner.is_some_and(|owner| distance_squared(position, owner) <= 100.),
            _ => false,
        }
    {
        return None;
    }
    let squared = distance_squared(position, target);
    if !(crate::ranged::STOP_RANGE.powi(2)..=150.).contains(&squared) {
        return None;
    }
    let scale = 10. / squared.sqrt();
    Some(std::array::from_fn(|axis| {
        position[axis] + (position[axis] - target[axis]) * scale
    }))
}

// RecruitRangedCrossbowAttackGoal.java:292-295 navigates to the
// crossbowman itself when wandering far from a target.
fn ranged_chases_distant_target(state: &Recruit, squared: f64) -> bool {
    squared >= crate::ranged::FAR_SQUARED
        && state.order != Order::HoldHere
        && !(state.class == Class::Crossbowman && state.order == Order::Wander)
}

fn clear_melee_pathing(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.melee_pathing = 0;
    }
}

// RecruitMeleeAttackGoal.java:78–80,100–101,121–129: refresh the
// chase path every 4–7 ticks, with extra delay for distant targets.
fn melee_path_due(
    next: &mut u64,
    now: u64,
    distance_squared: f64,
    jitter: impl FnOnce() -> u64,
) -> bool {
    if now < *next {
        return false;
    }
    let extra = if distance_squared > 2024.0 {
        10
    } else if distance_squared > 256.0 {
        5
    } else {
        0
    };
    *next = now.saturating_add(4 + jitter() + extra);
    true
}

// AbstractRecruitEntity.java:345 supplies 1.05 to RecruitMeleeAttackGoal;
// RecruitMeleeAttackGoal.java:121–129 varies the retry delay, not the speed.
fn melee_chase_speed(
    next: &mut u64,
    now: u64,
    distance_squared: f64,
    jitter: impl FnOnce() -> u64,
) -> Option<f64> {
    melee_path_due(next, now, distance_squared, jitter).then_some(1.05)
}

// AttackUtil.java:62–75; recruits have zero interaction range by default.
fn within_melee_reach(squared: f64) -> bool {
    squared <= 5.0
}

// RecruitMeleeAttackGoal.java:35–44 checks this range only on goal start.
fn melee_start_allowed(class: Class, squared: f64) -> bool {
    let range: f64 = match class {
        Class::Bowman | Class::Crossbowman | Class::Nomad => 5.0,
        _ => 32.0,
    };
    squared <= range * range
}

fn clear_cavalry_charge(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.cavalry_charge = None;
    }
}

fn cavalry_can_charge(world: World<'_>, enemy: [f64; 3]) -> bool {
    let Pos { x, y, z } = cavalry_ground(enemy);
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut state = [0];
    world.read(
        &[Pos {
            x,
            y: y.saturating_add(1),
            z,
        }],
        &mut state,
    ) && ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .any(|air| content.state(air) == Some(state[0]))
}

fn cavalry_exit(position: [f64; 3], enemy: [f64; 3]) -> [f64; 3] {
    let dx = enemy[0] - position[0];
    let dz = enemy[2] - position[2];
    let length = dx.hypot(dz);
    let (dx, dz) = if length > 0.001 {
        (dx / length, dz / length)
    } else {
        (1., 0.)
    };
    [
        (enemy[0] + dx * 10.).trunc(),
        position[1],
        (enemy[2] + dz * 10.).trunc(),
    ]
}

fn cavalry_impact(world: World<'_>, rider: Entity<'_>, state: &Recruit, target: i32) {
    let (Some(view), Some(entities), Some(mobs), Some(ai)) =
        (rider.view(), ENTITIES.get(), MOBS.get(), MOB_AI.get())
    else {
        return;
    };
    let position = view.position;
    let yaw = f64::from(view.yaw).to_radians();
    let snapshot = std::cell::OnceCell::new();
    for id in entities.entities_matching(
        world,
        position.map(|v| v - 2.0),
        position.map(|v| v + 2.0),
        rider.id(),
        ENTITY_ALIVE | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        if rider.vehicle() == Some(id) {
            continue;
        }
        let _ = entities.with_entity(world, id, |enemy| {
            if enemy.vehicle().is_none()
                && enemy.view().is_some_and(|view| {
                    view.kind & moddedmc_api::entities::ENTITY_LIVING != 0
                        && distance_squared(position, view.position) < 3.75
                })
                && target_allowed(state, world, rider, id, id == target, &snapshot)
            {
                let _ = mobs.projectile_knockback(enemy, 0.85, [-yaw.sin(), yaw.cos()], None);
                let _ = ai.attack(world, rider, id, 1.0);
            }
        });
    }
}

fn cavalry_ground(position: [f64; 3]) -> Pos {
    let [x, y, z] = [position[0], position[1] - 0.2, position[2]].map(|value| value.floor() as i32);
    Pos { x, y, z }
}

fn cavalry_clear_leaves(world: World<'_>, rider: Entity<'_>, owner: Option<[u8; 16]>, ground: Pos) {
    let pos = Pos {
        y: ground.y.saturating_add(1),
        ..ground
    };
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let mut state = [0];
    if world.read(&[pos], &mut state)
        && let Some(description) = content.describe_state(state[0])
        && let Ok(tags) = moddedmc_api::tags::require()
        && tags.contains(
            "block",
            "minecraft:leaves",
            description.split('[').next().unwrap_or(&description),
        )
        && crate::claim_protection::recruit_break_allowed(world, owner, pos)
    {
        let _ = world.break_block_as_entity(rider, pos, state[0], true);
    }
}

fn cavalry_motion(
    id: i32,
    target: i32,
    position: [f64; 3],
    now: u64,
) -> (Option<[f64; 3]>, Option<Pos>) {
    let mut map = runtime();
    let ground = cavalry_ground(position);
    let run = map
        .entry(id)
        .or_default()
        .cavalry_charge
        .get_or_insert(ChargeRun {
            target,
            exit: None,
            sampled_at: now,
            last_block: ground,
        });
    if run.target != target {
        *run = ChargeRun {
            target,
            exit: None,
            sampled_at: now,
            last_block: ground,
        };
    }
    let mut stalled = None;
    if now.saturating_sub(run.sampled_at) >= 15 {
        stalled = (run.last_block == ground).then_some(ground);
        run.last_block = ground;
        run.sampled_at = now;
    }
    if run.exit.is_some_and(|(mut exit, deadline)| {
        exit[1] = position[1];
        now >= deadline || distance_squared(position, exit) < 6.
    }) {
        run.exit = None;
    }
    (
        run.exit.map(|(mut exit, _)| {
            exit[1] = position[1];
            exit
        }),
        stalled,
    )
}

fn nomad_circle(position: [f64; 3], enemy: [f64; 3]) -> [f64; 3] {
    let dx = enemy[0] - position[0];
    let dz = enemy[2] - position[2];
    let length = dx.hypot(dz);
    let (dx, dz) = if length > 0.001 {
        (dx / length, dz / length)
    } else {
        (1., 0.)
    };
    [enemy[0] - dz * 20., enemy[1], enemy[2] + dx * 20.]
}

fn fight(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        stop_ranged_use(mob, state);
        clear_cavalry_charge(mob.id());
        clear_melee_pathing(mob.id());
        clear_follow_retry(mob.id());
        ai.stop(mob);
        return false;
    }
    if crate::siege::mounted(world, mob, state) || crate::captain::mounted(world, mob, state) {
        return false;
    }
    if phase == goal_phase::START {
        clear_cavalry_charge(mob.id());
        clear_melee_pathing(mob.id());
    }
    if state.route.as_ref().is_some_and(|route| route.retreating())
        || crate::upkeep::needs_visit(world, mob, state)
    {
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    if !can_attack(state, world, mob, target) {
        return false;
    }
    let Some(pos) = mob.view().map(|v| v.position) else {
        return false;
    };
    let enemy = ENTITIES.get().and_then(|entities| {
        entities
            .with_entity(world, target, |e| {
                e.view().map(|v| (v.position, ai.can_see(mob, e)))
            })
            .flatten()
    });
    let Some((enemy, visible)) = enemy else {
        return false;
    };
    if !within_melee_post(state, enemy) {
        let _ = ai.set_target(world, mob, None);
        if phase == goal_phase::TICK {
            ai.stop(mob);
        }
        return false;
    }
    let squared = distance_squared(pos, enemy);
    let distance = squared.sqrt();
    let mount_pos = if matches!(state.class, Class::Horseman | Class::Nomad) {
        mounted_position(world, mob)
    } else {
        None
    };
    let mounted_nomad = state.class == Class::Nomad && mount_pos.is_some();
    let charge_position = mount_pos.filter(|_| {
        state.class == Class::Horseman
            && state.order == Order::Wander
            && state.move_target.is_none()
            && state.upkeep.as_ref().is_none_or(|upkeep| !upkeep.forced)
            && cavalry_can_charge(world, enemy)
    });
    let ranged_attack = state.is_ranged_weapon()
        && (mounted_nomad || distance >= crate::ranged::STOP_RANGE)
        && distance * distance < crate::ranged::ABANDON_SQUARED;
    // The source hold toggle lets lower-priority movement return to the post
    // while keeping attacks available to an enemy already within reach.
    if state.hold_formation && !ranged_attack && !within_melee_reach(squared) {
        return false;
    }
    if !combat_allowed(state, ranged_attack) || !ranged_move_attack_allowed(state, pos, distance) {
        return false;
    }
    // Source bow, crossbow and melee goals drop occluded targets instead of
    // chasing them or dealing melee damage through solid blocks.
    if !visible {
        let _ = ai.set_target(world, mob, None);
        if phase == goal_phase::TICK {
            ai.stop(mob);
        }
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            distance < target_retention(state)
                && (ranged_attack || melee_start_allowed(state.class, squared))
        }
        goal_phase::CONTINUE => distance < target_retention(state),
        goal_phase::TICK => {
            let now = tick_count();
            let (exit, stalled) = if let Some(position) = charge_position {
                cavalry_motion(mob.id(), target, position, now)
            } else {
                clear_cavalry_charge(mob.id());
                (None, None)
            };
            if let Some(ground) = stalled {
                cavalry_clear_leaves(world, mob, state.owner, ground);
            }
            if let Some(exit) = exit {
                if stalled.is_none() && now.is_multiple_of(2) {
                    cavalry_impact(world, mob, state, target);
                }
                ai.look_at(mob, exit);
                if stalled.is_some() || !ai.navigating(mob) || now.is_multiple_of(10) {
                    let _ = ai.walk_to(mob, exit, 1.15);
                }
                return false;
            }
            ai.look_at(mob, enemy);
            if ranged_attack {
                let moving_ranged = (mounted_nomad
                    || matches!(state.class, Class::Crossbowman | Class::Bowman))
                    && state.move_target.is_some();
                // The source bow and crossbow goals own LOOK only. Our combined
                // fight goal owns MOVE too, so preserve the move navigation.
                if !moving_ranged && mounted_nomad {
                    if state.order == Order::Wander
                        && let Some(position) = mount_pos
                    {
                        let destination = nomad_circle(position, enemy);
                        if distance_squared(position, destination) > 3.
                            && (tick_count().is_multiple_of(5) || !ai.navigating(mob))
                        {
                            let _ = ai.walk_to(mob, destination, 1.);
                        }
                    } else if matches!(state.order, Order::Follow | Order::Protect) {
                        if follow(goal_phase::CAN_START, world, mob, state)
                            || follow(goal_phase::CONTINUE, world, mob, state)
                        {
                            follow(phase, world, mob, state);
                        } else {
                            ai.stop(mob);
                        }
                        ai.look_at(mob, enemy);
                    } else {
                        ai.stop(mob);
                    }
                } else if !moving_ranged {
                    let owner = if matches!(state.class, Class::Bowman | Class::Crossbowman)
                        && state.order == Order::Follow
                    {
                        state.owner.and_then(|owner| owner_position(world, owner))
                    } else {
                        None
                    };
                    if let Some(destination) = ranged_follow_destination(state, pos, owner) {
                        if follow_retry_due(mob.id(), tick_count(), false) {
                            let _ = ai.walk_to(mob, destination, 1.05);
                        }
                    } else if let Some(destination) = bowman_retreat(state, pos, enemy, owner) {
                        let _ = ai.walk_to(mob, destination, 1.1);
                    } else if ranged_chases_distant_target(state, squared) {
                        let _ = ai.walk_to(mob, enemy, 1.15);
                    } else {
                        ai.stop(mob);
                    }
                }
                let now = tick_count();
                let has_ammo = crate::ammo::available(state, crate::config::require_arrows());
                let ready = if state.class == Class::Crossbowman {
                    crossbow_tick(world, mob, state, target, now, has_ammo)
                } else {
                    bow_tick(
                        mob,
                        target,
                        now,
                        crate::ranged::bow_interval(distance) - 20,
                        has_ammo,
                    )
                };
                if ready {
                    crate::ranged::fire(world, mob, target, state);
                }
                if moving_ranged && let Some(next) = self::state(mob) {
                    // A shot may have persisted ammo and weapon wear.
                    move_to(phase, world, mob, &next);
                }
            } else if !within_melee_reach(squared) {
                stop_ranged_use(mob, state);
                if charge_position.is_some() && stalled.is_none() && now.is_multiple_of(2) {
                    cavalry_impact(world, mob, state, target);
                }
                let speed = {
                    let mut map = runtime();
                    let now = tick_count();
                    let id = mob.id();
                    melee_chase_speed(
                        &mut map.entry(id).or_default().melee_pathing,
                        now,
                        squared,
                        || {
                            world
                                .random_int(4)
                                .map_or((now ^ id as u64) % 4, |draw| draw as u64)
                        },
                    )
                };
                if let Some(speed) = speed {
                    let _ = ai.walk_to(
                        mob,
                        enemy,
                        if charge_position.is_some() {
                            1.15
                        } else {
                            speed
                        },
                    );
                }
            } else {
                stop_ranged_use(mob, state);
                if let Some(position) = charge_position {
                    if stalled.is_none() && now.is_multiple_of(2) {
                        cavalry_impact(world, mob, state, target);
                    }
                    let exit = cavalry_exit(position, enemy);
                    if let Some(run) = runtime()
                        .get_mut(&mob.id())
                        .and_then(|rt| rt.cavalry_charge.as_mut())
                    {
                        run.exit = Some((exit, now.saturating_add(126)));
                    }
                    let _ = ai.walk_to(mob, exit, 1.15);
                } else {
                    ai.stop(mob);
                }
                let mut map = runtime();
                let now = tick_count();
                if map
                    .get(&mob.id())
                    .and_then(|rt| rt.next_attack)
                    .is_none_or(|deadline| now >= deadline)
                {
                    let (amount, interval) = melee_damage_and_cooldown(state);
                    map.entry(mob.id()).or_default().next_attack =
                        Some(now.saturating_add(interval));
                    drop(map);
                    crate::shield::sync_main_hand(mob, state, false);
                    crate::shield::swing(mob);
                    let hit = ai
                        .attack_equipped(world, mob, target, amount)
                        .unwrap_or_else(|| ai.attack(world, mob, target, amount));
                    let victim = if hit {
                        ENTITIES
                            .get()
                            .and_then(|entities| {
                                entities.with_entity(world, target, |enemy| {
                                    (enemy.flags() & ENTITY_ALIVE == 0).then(|| enemy.type_id())
                                })
                            })
                            .flatten()
                    } else {
                        None
                    };
                    // AbstractRecruitEntity.java:1420-1430 wears the weapon
                    // for an attempted melee attack, even when damage fails.
                    if let (Some(mobs), Some(mut next)) = (MOBS.get(), self::state(mob)) {
                        let previous_level = next.level;
                        let kill_level = victim.is_some_and(|id| next.reward_kill(id, Some(world)));
                        let swing_level = next.reward_melee_attempt(Some(world));
                        let broken = crate::units::wear_main_hand(&mut next)
                            .is_some_and(|(_, broken)| broken);
                        if mobs.set_state(mob, &next.encode()) {
                            if broken {
                                crate::units::play_break_and_reequip_sound(world, mob, &next, 0);
                            }
                            if next.morale < 100
                                || state.morale < 100
                                || victim.is_some()
                                || swing_level
                            {
                                apply_morale_effects(mob, &next);
                            }
                            if kill_level || swing_level {
                                sync_level_attributes(mob, &next);
                                let _ = mobs.heal(mob, 10.);
                                crate::ranged::play_level_up_sound(
                                    world,
                                    mob,
                                    previous_level,
                                    next.level,
                                );
                            }
                        }
                    }
                }
            }
            false
        }
        _ => false,
    }
}

// RecruitWanderGoal.java:31–55: a living target at squared distance 300
// or greater prevents both starting and continuing the wander goal.
fn wander_target_allowed(current: [f64; 3], target: Option<[f64; 3]>) -> bool {
    target.is_none_or(|position| distance_squared(current, position) < 300.0)
}

fn clear_hold_retry(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.hold_retry = 0;
    }
}

// RecruitHoldPosGoal.java:20–23,38–46: reset on start and count only ticks
// spent away from the post.
fn hold_retry_due(id: i32, phase: u32, needs_move: bool, mounted: bool) -> bool {
    if phase == goal_phase::START {
        clear_hold_retry(id);
        return false;
    }
    if phase != goal_phase::TICK || !needs_move {
        return false;
    }
    let mut map = runtime();
    advance_hold_retry(&mut map.entry(id).or_default().hold_retry, mounted)
}

fn advance_hold_retry(remaining: &mut u8, mounted: bool) -> bool {
    *remaining = remaining.saturating_sub(1);
    if *remaining != 0 {
        return false;
    }
    *remaining = if mounted { 5 } else { 10 };
    true
}

// The host's ordinary walk_to may finish one block short of the requested
// cell. This leaves a guard retrying forever next to its post after a detour.
// On the final approach only, ask for a path ending inside the hold radius.
// Keep the normal route for a blocked post, a mount or a distant approach.
fn finish_hold(ai: MobAi, mob: Entity<'_>, state: &Recruit, current: [f64; 3]) -> bool {
    if state.order == Order::Return || !near(current, state.anchor, 2.0) || mob.vehicle().is_some()
    {
        return false;
    }
    let query = moddedmc_api::abi::NavigationQuery {
        target: moddedmc_api::abi::Vec3(state.anchor),
        max_nodes: 8,
        avoid_water: false,
    };
    ai.navigation_route(mob, query).is_some_and(|route| {
        at_order_anchor(state, route.endpoint.0)
            && ai.follow_navigation_route(mob, query, route.endpoint.0, 1.0)
    })
}

// RecruitWanderGoal.tick only jumps while navigation is not done. Keep
// this to the ordinary on-foot wander, not a route or another active order.
fn ordinary_wander_jump(
    state: &Recruit,
    phase: u32,
    mounted: impl FnOnce() -> bool,
    has_target: impl FnOnce() -> bool,
    navigating: impl FnOnce() -> bool,
    horizontal_collision: impl FnOnce() -> Option<bool>,
) -> bool {
    phase == goal_phase::TICK
        && state.order == Order::Wander
        && !state.rest_requested
        && state.move_target.is_none()
        && state.target_order.is_none()
        && state.route.is_none()
        && state.army_leader.is_none()
        && state.patrol.is_none()
        && state.mission.is_none()
        && !mounted()
        && !has_target()
        && navigating()
        && horizontal_collision() == Some(true)
}

fn wander(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        if let Some(rt) = runtime().get_mut(&mob.id()) {
            rt.hold_retry = 0;
            rt.wander_memory = None;
        }
        ai.stop(mob);
        return false;
    }
    if state.move_target.is_some()
        || !matches!(
            state.order,
            Order::Wander | Order::Hold | Order::HoldHere | Order::Return
        )
    {
        return false;
    }
    let Some(current) = mob.view().map(|view| view.position) else {
        return false;
    };
    if state.order == Order::Wander {
        if state.rest_requested {
            return false;
        }
        clear_hold_retry(mob.id());
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            let target = ai.target(mob).and_then(|id| {
                ENTITIES.get()?.with_entity(world, id, |entity| {
                    if entity.flags() & ENTITY_ALIVE == 0 {
                        return None;
                    }
                    entity.view().map(|view| view.position)
                })?
            });
            if !wander_target_allowed(current, target) {
                return false;
            }
        }
        return match phase {
            goal_phase::CAN_START => idle_start_due(tick_count(), mob.id()),
            goal_phase::CONTINUE => true,
            goal_phase::START | goal_phase::TICK => {
                if ordinary_wander_jump(
                    state,
                    phase,
                    || mob.vehicle().is_some(),
                    || ai.target(mob).is_some(),
                    || ai.navigating(mob),
                    || mob.horizontal_collision(),
                ) {
                    ai.request_jump(mob);
                }
                let now = tick_count();
                let search = {
                    let mut map = runtime();
                    // Wander has its own transient origin, not the saved hold/return anchor.
                    let entry = map
                        .entry(mob.id())
                        .or_default()
                        .wander_memory
                        .get_or_insert_with(|| WanderMemory::new(current, now));
                    entry
                        .next_seed(mob.id(), now)
                        .map(|seed| (entry.home, seed))
                };
                if let Some((home, seed)) = search {
                    let in_water = mob.water_contact().is_some_and(|(water, _, _)| water);
                    let destination = |pos, allow_water| {
                        if !standable(
                            pos,
                            |below| world.face_sturdy(below, 1),
                            |cell| {
                                world
                                    .collision_shape(cell)
                                    .is_some_and(|shape| shape.is_empty())
                                    && match world.fluid_id(cell).as_deref() {
                                        Some("minecraft:empty") => true,
                                        Some("minecraft:water" | "minecraft:flowing_water") => {
                                            allow_water
                                        }
                                        _ => false,
                                    }
                            },
                        ) {
                            return None;
                        }
                        let score = ai.navigation_score(mob, pos)?;
                        (score.malus == 0.).then_some(score.preference)
                    };
                    if let Some(target) = wander_destination(
                        home,
                        current,
                        seed,
                        in_water,
                        |pos| destination(pos, false),
                        |pos| destination(pos, true),
                        |target| ai.navigation_reaches(mob, target, 0.) == Some(true),
                    ) {
                        let _ = ai.walk_to(mob, target, 0.85);
                    }
                }
                false
            }
            _ => false,
        };
    }
    let home = state.anchor;
    match phase {
        // Hold owns the movement goal even when already at the post, as in
        // RecruitHoldPosGoal.java:26–36; lower-priority wandering must wait.
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            if let Some(rt) = runtime().get_mut(&mob.id()) {
                rt.wander_memory = None;
            }
            let needs_move = !at_order_anchor(state, current);
            let due = if state.order == Order::Return {
                clear_hold_retry(mob.id());
                phase == goal_phase::START || tick_count().is_multiple_of(10)
            } else {
                hold_retry_due(mob.id(), phase, needs_move, mob.vehicle().is_some())
            };
            if needs_move {
                // RecruitHoldPosGoal jumps on horizontal collision while returning
                // to its post, independently of the navigation refresh timer.
                if state.order != Order::Return && mob.horizontal_collision() == Some(true) {
                    ai.request_jump(mob);
                }
                if due && !finish_hold(*ai, mob, state, current) {
                    let _ = ai.walk_to(mob, home, 1.0);
                }
                return false;
            }
            if state.order == Order::Return
                && let Some(mobs) = MOBS.get()
            {
                let mut next = state.clone();
                next.order = Order::HoldHere;
                let _ = mobs.set_state(mob, &next.encode());
            }
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

fn clear_move_retry(id: i32) {
    if let Some(rt) = runtime().get_mut(&id) {
        rt.move_retry = 0;
    }
}

// RecruitMoveToPosGoal.java:17-20,35-36: the retry timer starts with
// each goal, rather than being aligned to the global server tick.
fn move_retry_due(next: &mut u64, now: u64, starting: bool) -> bool {
    move_retry_due_at(next, now, starting, 10)
}

fn move_retry_due_at(next: &mut u64, now: u64, starting: bool, interval: u64) -> bool {
    if !starting && now < *next {
        return false;
    }
    *next = now.saturating_add(interval);
    true
}

// The original MoveTo goal uses reduced selector updates (3 mounted or 5
// on foot). Native MOVE_TO runs each game tick, so refresh at 6 or 10.
fn explicit_move_retry_due(next: &mut u64, now: u64, starting: bool, mounted: bool) -> bool {
    move_retry_due_at(next, now, starting, if mounted { 6 } else { 10 })
}

// Only a due, unfinished MoveTo step requests navigation and checks collision.
// At arrival return the actual updated Hold state for the existing save path.
fn move_to_retry_step(
    due: bool,
    state: &Recruit,
    position: impl FnOnce() -> Option<[f64; 3]>,
    walk: impl FnOnce(),
    horizontal_collision: impl FnOnce() -> Option<bool>,
    jump: impl FnOnce(),
) -> Option<Recruit> {
    if !due {
        return None;
    }
    let current = position()?;
    let mut next = state.clone();
    if next.finish_move(current) {
        return Some(next);
    }
    walk();
    if horizontal_collision() == Some(true) {
        jump();
    }
    None
}

// RecruitMoveToPosGoal.java:23-48: refresh navigation and jump only on a
// due path retry, then hold the actual arrival within squared XZ distance 10.
fn move_to(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_move_retry(mob.id());
        ai.stop(mob);
        return false;
    }
    let Some(target) = state.move_target else {
        clear_move_retry(mob.id());
        return false;
    };
    if state.owner.is_none()
        || state.order != Order::Wander
        || crate::upkeep::needs_visit(world, mob, state)
    {
        clear_move_retry(mob.id());
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            let due = explicit_move_retry_due(
                &mut runtime().entry(mob.id()).or_default().move_retry,
                tick_count(),
                phase == goal_phase::START,
                mob.vehicle().is_some(),
            );
            let arrived = move_to_retry_step(
                due,
                state,
                || navigation_position(world, mob),
                || {
                    let _ = ai.walk_to(mob, target.map(f64::from), 1.05);
                },
                || mob.horizontal_collision(),
                || {
                    ai.request_jump(mob);
                },
            );
            if let Some(next) = arrived
                && MOBS
                    .get()
                    .is_some_and(|mobs| mobs.set_state(mob, &next.encode()))
            {
                clear_move_retry(mob.id());
                ai.stop(mob);
            }
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if matches!(key, WATCH_PLAYER | LOOK_AROUND) {
        return watch::goal(key, phase, world, mob);
    }
    if key == FLOAT {
        return float::goal(phase, world, mob);
    }
    if key == FLEE_FIRE {
        return fire::goal(phase, world, mob);
    }
    if let Some(result) = crate::pillagers::goal(key, phase, world, mob) {
        return result;
    }
    if let Some(result) = crate::patrols::caravan_goal(key, phase, world, mob) {
        return result;
    }
    let Some(mut state) = state(mob) else {
        return false;
    };
    if ((key == GUARD_TARGET && phase == goal_phase::TICK)
        || (key == FOLLOW && phase == goal_phase::CAN_START))
        && let Some(next) = reconcile_protect_target(world, mob, &state)
    {
        state = next;
    }
    // These source goals consult getFleeing(). In particular, do not let a
    // standing hold order cancel the escape path on TICK or STOP.
    if (key == WANDER || (key == FOLLOW && state.order == Order::Follow))
        && runtime().get(&mob.id()).is_some_and(|rt| rt.fleeing)
    {
        return false;
    }
    if key == GUARD_TARGET && phase == goal_phase::TICK {
        tick_dismount(mob, &state);
        if matches!(state.class, Class::Horseman | Class::Nomad) && mob.vehicle().is_some() {
            cavalry_momentum(world, mob);
        }
        crate::chunk_loading::refresh(world, mob, state.class, tick_count());
        if mob.flags() & ENTITY_ALIVE != 0
            && tick_count()
                .wrapping_add(mob.id() as u64)
                .is_multiple_of(100)
        {
            factions::sync_recruit_team(world, mob, &state);
            crate::unit_counts::observe(world, mob, &state);
        }
    }
    if key == GUARD_TARGET
        && phase == goal_phase::TICK
        && tick_count().is_multiple_of(20)
        && let Some(next) = crate::routes::reconcile_companion(world, mob, &state)
    {
        state = next;
    }
    if key == PROVISION_HORSE {
        return provision_horse(phase, world, mob, &state);
    }
    if key == QUAFF {
        return crate::shield::quaff::goal(phase, world, mob, &state);
    }
    if key == SHIELD {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => true,
            goal_phase::START => {
                crate::shield::consumption::recover(mob, &state);
                false
            }
            goal_phase::TICK => {
                crate::shield::tick(world, mob, &state);
                false
            }
            _ => false,
        };
    }
    if key != GUARD_TARGET
        && phase != goal_phase::STOP
        && matches!(
            state.mission,
            Some(crate::special::Mission::Messenger { .. })
        )
    {
        return false;
    }
    if key == GUARD_TARGET
        && phase == goal_phase::TICK
        && tick_count()
            .wrapping_add(mob.id() as u64)
            .is_multiple_of(20)
    {
        if let Some(next) = protect_boat(world, mob, &state) {
            state = next;
        }
        if crate::groups::needs_reconcile(world, mob, &state) {
            crate::maintenance::enqueue_groups(world, mob, &state);
        }
        let _ = crate::units::sync_equipment_attributes(mob, &state);
        crate::shield::sync_armor(world, mob, &state);
        let charged = state.class == Class::Crossbowman && crossbow_charged(mob.id());
        crate::shield::sync_main_hand(mob, &state, charged);
        if state.owner.is_some() {
            sync_level_attributes(mob, &state);
        }
    }
    match key {
        GUARD_TARGET => {
            let result = guard(phase, world, mob, &state);
            if mob.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            if phase == goal_phase::TICK && state.class == Class::SiegeEngineer {
                crate::siege::tick(world, mob, &state);
            }
            if phase == goal_phase::TICK && state.class == Class::Captain {
                crate::captain::tick(world, mob, &state);
            }
            if phase == goal_phase::TICK
                && tick_count().is_multiple_of(20)
                && (state.class == Class::Noble
                    || (state.owner.is_some() && crate::config::payment().enabled)
                    || state.upkeep.is_some()
                    || state.mission.is_some()
                    || state.needs_patrol_tick())
            {
                crate::maintenance::enqueue(world, mob, &state, true);
            }
            if phase == goal_phase::TICK
                && tick_count().is_multiple_of(20)
                && state.patrol.is_some()
                && let Some(current) = self::state(mob)
            {
                crate::patrols::maintain(world, mob, &current);
            }
            result
        }
        FIGHT => fight(phase, world, mob, &state),
        REST => crate::noble::rest(phase, world, mob, &state),
        UPKEEP => crate::upkeep::goal(phase, world, mob, &state),
        MOUNT => mount(phase, world, mob, &state),
        STRATEGIC_FIRE => strategic_fire(phase, world, mob, &state),
        FOLLOW => follow(phase, world, mob, &state),
        WANDER => wander(phase, world, mob, &state),
        MOVE_TO => move_to(phase, world, mob, &state),
        // The order that interrupted a patrol can clear its route before STOP.
        PATROL if phase == goal_phase::STOP => {
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            false
        }
        PATROL if state.route.is_some() => crate::routes::goal(phase, world, mob, &state),
        PATROL => crate::patrols::goal(phase, world, mob, &state),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::idle_start_due;

    #[test]
    fn idle_goals_have_one_start_opportunity_per_second_for_either_selector_phase() {
        for id in 0..20 {
            for spawned in 0..20_u64 {
                let chances = (20..40)
                    .filter(|age| (age + id as u64).is_multiple_of(2))
                    .filter(|age| idle_start_due(spawned + age, id))
                    .count();
                assert_eq!(chances, 1, "entity {id}, spawn tick {spawned}");
            }
        }
    }
}

#[cfg(test)]
mod hold_retry_tests {
    use super::{advance_hold_retry, advance_owner_follow_retry};

    #[test]
    fn owner_follow_refresh_changes_when_riding_without_shortening_other_orders() {
        let mut next = 0;
        assert!(advance_owner_follow_retry(&mut next, 91, true, false));
        assert_eq!(next, 101);
        assert!(!advance_owner_follow_retry(&mut next, 100, false, true));
        assert!(advance_owner_follow_retry(&mut next, 101, false, true));
        assert_eq!(next, 107);
        assert!(!advance_owner_follow_retry(&mut next, 106, false, true));
        assert!(advance_owner_follow_retry(&mut next, 107, false, false));
        assert_eq!(next, 117);
        assert!(advance_owner_follow_retry(&mut next, 110, true, true));
        assert_eq!(next, 116);
    }

    #[test]
    fn mounted_hold_refreshes_in_half_the_walk_interval() {
        for (mounted, interval) in [(false, 10), (true, 5)] {
            let mut remaining = 0;
            assert!(advance_hold_retry(&mut remaining, mounted));
            assert_eq!(remaining, interval);
            for _ in 1..interval {
                assert!(!advance_hold_retry(&mut remaining, mounted));
            }
            assert!(advance_hold_retry(&mut remaining, mounted));
        }
    }
}

#[cfg(test)]
mod mount_search_tests {
    use moddedmc_api::abi::EntityBody;

    use super::overlaps_recruit_search;

    #[test]
    fn mount_discovery_uses_inflated_boxes_not_center_distance() {
        let body = |min, max| EntityBody {
            min,
            max,
            ..EntityBody::default()
        };
        let recruit = body([-0.3, 0.0, -0.3], [0.3, 1.8, 0.3]);
        assert!(overlaps_recruit_search(
            recruit,
            body([29.5, 0.0, 29.5], [30.5, 1.6, 30.5])
        ));
        assert!(overlaps_recruit_search(
            recruit,
            body([32.2, 0.0, -0.5], [33.2, 1.6, 0.5])
        ));
        assert!(!overlaps_recruit_search(
            recruit,
            body([32.3, 0.0, -0.5], [33.3, 1.6, 0.5])
        ));
        assert!(!overlaps_recruit_search(
            recruit,
            body([-0.5, 34.0, -0.5], [0.5, 35.6, 0.5])
        ));
    }
}

#[cfg(test)]
mod defense_tests {
    use super::{Aggression, Class, DefenseHit, DefenseMemory, DefenseParty, Factions, Recruit};

    #[test]
    fn escort_defense_uses_the_larger_living_subject_search_box() {
        use moddedmc_api::abi::EntityBody;

        let recruit = EntityBody {
            min: [0.; 3],
            max: [1.; 3],
            ..EntityBody::default()
        };
        let subject = |x| EntityBody {
            min: [x, 0., 0.],
            max: [x + 1., 1., 1.],
            ..EntityBody::default()
        };
        assert!(!super::overlaps_recruit_search(recruit, subject(64.9)));
        assert!(super::overlaps_search(recruit, subject(64.9), 64.0));
        assert!(!super::overlaps_search(recruit, subject(65.), 64.0));
    }

    #[test]
    fn defense_continuation_includes_the_range_boundary_and_excludes_teammates() {
        use super::defense_continues;

        let center = [0.; 3];
        let edge = [0., 32., 0.];
        assert!(defense_continues(center, edge, 32., None, None));
        assert!(defense_continues(
            center,
            edge,
            32.,
            Some("red"),
            Some("blue")
        ));
        assert!(!defense_continues(
            center,
            edge,
            32.,
            Some("red"),
            Some("red")
        ));
        assert!(!defense_continues(center, [0., 32., 0.1], 32., None, None));
    }

    fn permitted(_: i32) -> Option<(DefenseParty, bool)> {
        Some((DefenseParty::default(), true))
    }

    #[test]
    fn hidden_first_hit_starts_only_self_defense_and_survives_native_timeout() {
        let mut memory = DefenseMemory::default();
        let hit = |subject| {
            Some(DefenseHit {
                subject,
                attacker: 4,
                timestamp: 10,
            })
        };
        let mut reads = 0;
        let selected = memory.select(
            hit(1),
            hit(2),
            hit(3),
            |_| {
                reads += 1;
                Some((DefenseParty::default(), false))
            },
            |_, _| panic!("subject acquisition needs sight"),
        );
        assert_eq!(reads, 1);
        assert_eq!(selected, Some(4));
        assert!(!memory.protected.running && !memory.owner.running);
        assert!(memory.retaliation.running);
        assert_eq!(memory.shared_target_cleared(), Some(4));
        for _ in 0..140 {
            memory.observe_fallback(false);
        }
        assert_eq!(memory.shared_target_cleared(), Some(4));
        memory.observe_fallback(true);
        assert_eq!(memory.unseen_ticks, 0);
        assert_eq!(
            memory.select(hit(1), hit(2), None, permitted, |_, _| true),
            Some(4)
        );
        assert!(memory.protected.running && memory.owner.running);
    }

    #[test]
    fn simultaneous_defenses_start_in_order_and_neither_replays_after_clear() {
        let mut memory = DefenseMemory::default();
        let owner = DefenseHit {
            subject: 1,
            attacker: 3,
            timestamp: 10,
        };
        let traveler = DefenseHit {
            subject: 2,
            attacker: 4,
            timestamp: 10,
        };
        let mut checked = Vec::new();
        let target = memory.select(Some(traveler), Some(owner), None, permitted, |id, _| {
            checked.push(id);
            true
        });
        assert_eq!(checked, [2, 1]);
        assert_eq!(target, Some(3));
        assert!(memory.protected.running && memory.owner.running);
        memory.stop();
        assert!(!memory.running());
        assert_eq!(
            memory.select(
                Some(traveler),
                Some(owner),
                None,
                |_| panic!("replayed hit"),
                |_, _| true
            ),
            None
        );
    }

    #[test]
    fn self_retaliation_writes_last_and_all_three_timestamps_are_consumed() {
        let mut memory = DefenseMemory::default();
        let hit = |subject, attacker| {
            Some(DefenseHit {
                subject,
                attacker,
                timestamp: 7,
            })
        };
        let mut subjects = Vec::new();
        assert_eq!(
            memory.select(hit(1, 4), hit(2, 5), hit(3, 6), permitted, |id, _| {
                subjects.push(id);
                true
            }),
            Some(6)
        );
        assert_eq!(subjects, [1, 2]);
        assert!(memory.protected.running && memory.owner.running && memory.retaliation.running);
        assert_eq!(memory.shared_target_cleared(), Some(6));
        assert!(!memory.protected.running && !memory.owner.running && memory.retaliation.running);
        memory.stop();
        assert_eq!(memory.shared_target_cleared(), None);
        assert_eq!(
            memory.select(
                hit(1, 4),
                hit(2, 5),
                hit(3, 6),
                |_| panic!("replayed"),
                |_, _| true
            ),
            None
        );
        let fresh = DefenseHit {
            subject: 2,
            attacker: 7,
            timestamp: 8,
        };
        assert_eq!(
            memory.select(None, Some(fresh), hit(3, 6), permitted, |_, _| true),
            Some(7)
        );
    }

    #[test]
    fn self_defense_remembers_only_the_running_attacker_until_sight_expires() {
        let mut memory = DefenseMemory::default();
        let hit = DefenseHit {
            subject: 1,
            attacker: 2,
            timestamp: 9,
        };
        assert_eq!(
            memory.select(None, None, Some(hit), permitted, |_, _| true),
            Some(2)
        );
        for _ in 0..300 {
            memory.observe_fallback(false);
        }
        assert_eq!(memory.shared_target_cleared(), Some(2));
        memory.observe_fallback(true);
        memory.observe_fallback(false);
        assert_eq!(memory.shared_target_cleared(), Some(2));
        for _ in 0..300 {
            memory.observe_fallback(false);
        }
        assert_eq!(memory.shared_target_cleared(), None);
        assert!(!memory.running());
        assert_eq!(
            memory.select(None, None, Some(hit), permitted, |_, _| true),
            None
        );
    }

    #[test]
    fn native_team_flag_is_live_and_alliance_and_treaty_vetoes_are_independent() {
        use super::team_permits;
        let mut factions = Factions::default();
        let native = Some("native");
        assert!(team_permits(native, native, &factions, || true));
        assert!(!team_permits(native, native, &factions, || false));
        let guard = Some("guard");
        let victim = Some("victim");
        let enemy = Some("enemy");
        let different = || true;
        assert!(!team_permits(victim, enemy, &factions, || false));
        factions
            .relations
            .entry("guard".into())
            .or_default()
            .insert("enemy".into(), super::Relation::Ally);
        assert!(!team_permits(guard, enemy, &factions, different));
        assert!(team_permits(enemy, guard, &factions, different));
        assert!(team_permits(victim, enemy, &factions, different));
        factions.treaties.insert("enemy|victim".into(), u64::MAX);
        assert!(!team_permits(victim, enemy, &factions, different));
        assert!(!team_permits(enemy, victim, &factions, different));
        factions.treaties.insert("enemy|victim".into(), 0);
        assert!(team_permits(victim, enemy, &factions, different));
    }

    #[test]
    fn running_defense_defers_a_new_attacker_until_the_shared_target_clears() {
        let mut memory = DefenseMemory::default();
        let first = DefenseHit {
            subject: 1,
            attacker: 3,
            timestamp: 10,
        };
        let next = DefenseHit {
            attacker: 5,
            timestamp: 11,
            ..first
        };
        let traveler = DefenseHit {
            subject: 2,
            attacker: 4,
            timestamp: 11,
        };
        let allow = |_: i32, _: &DefenseParty| true;
        assert_eq!(
            memory.select(None, Some(first), None, permitted, allow),
            Some(3)
        );
        assert_eq!(
            memory.select(None, Some(next), None, permitted, allow),
            None
        );
        // The independent protect goal can start. Both goals continue using
        // that replacement target until the selector stops them.
        assert_eq!(
            memory.select(Some(traveler), Some(next), None, permitted, allow),
            Some(4)
        );
        assert_eq!(
            memory.select(Some(traveler), Some(next), None, permitted, allow),
            None
        );
        memory.stop();
        assert_eq!(
            memory.select(Some(traveler), Some(next), None, permitted, allow),
            Some(5)
        );
        memory.stop();
        assert_eq!(
            memory.select(
                None,
                Some(DefenseHit {
                    attacker: 6,
                    ..next
                }),
                None,
                permitted,
                allow
            ),
            None
        );
        assert_eq!(
            memory.select(
                None,
                Some(DefenseHit {
                    timestamp: 12,
                    ..next
                }),
                None,
                permitted,
                allow
            ),
            Some(5)
        );
    }

    #[test]
    fn simultaneous_hits_share_one_attacker_snapshot_but_check_both_subjects() {
        let mut memory = DefenseMemory::default();
        let owner = DefenseHit {
            subject: 1,
            attacker: 3,
            timestamp: 10,
        };
        let traveler = DefenseHit {
            subject: 2,
            ..owner
        };
        let mut reads = 0;
        let mut checks = Vec::new();
        let selected = memory.select(
            Some(traveler),
            Some(owner),
            None,
            |id| {
                reads += 1;
                assert_eq!(id, 3);
                Some((
                    DefenseParty {
                        player: Some([3; 16]),
                        ..DefenseParty::default()
                    },
                    true,
                ))
            },
            |id, enemy| {
                checks.push((id, enemy.player));
                id == traveler.subject
            },
        );
        assert_eq!(reads, 1);
        assert_eq!(checks, [(2, Some([3; 16])), (1, Some([3; 16]))]);
        assert_eq!(selected, Some(3));
        assert!(memory.protected.running && !memory.owner.running);
        assert_eq!(
            memory.select(Some(traveler), Some(owner), None, permitted, |_, _| true),
            Some(3)
        );
    }

    #[test]
    fn protected_recruit_veto_does_not_mask_or_consume_owner_defense() {
        let mut memory = DefenseMemory::default();
        let owner = DefenseHit {
            subject: 1,
            attacker: 4,
            timestamp: 10,
        };
        let escort = DefenseHit {
            subject: 2,
            ..owner
        };
        let factions = Factions::default();
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.owner = Some([4; 16]);
        recruit.aggression = Aggression::Passive;
        let mut protected = DefenseParty {
            recruit: Some(recruit),
            ..DefenseParty::default()
        };
        let alice = DefenseParty {
            player: Some([1; 16]),
            ..DefenseParty::default()
        };
        let bob = DefenseParty {
            player: Some([4; 16]),
            ..DefenseParty::default()
        };
        // Bob hit both subjects in the same tick. Only Alice can retaliate.
        let eligible = |id, enemy: &DefenseParty| {
            let subject = if id == owner.subject {
                &alice
            } else {
                &protected
            };
            subject.may_harm(enemy, &factions, || panic!("not teammates"))
        };
        let resolve = |_| {
            Some((
                DefenseParty {
                    player: bob.player,
                    ..DefenseParty::default()
                },
                true,
            ))
        };
        assert_eq!(
            memory.select(Some(escort), Some(owner), None, resolve, eligible),
            Some(4)
        );
        assert_eq!(
            memory.select(Some(escort), Some(owner), None, resolve, eligible),
            None
        );
        // A transfer removes the veto. The rejected hit was never consumed.
        protected.recruit.as_mut().unwrap().owner = Some([5; 16]);
        let allowed = |_, enemy: &DefenseParty| {
            protected.may_harm(enemy, &factions, || panic!("not teammates"))
        };
        assert_eq!(
            memory.select(Some(escort), None, None, resolve, allowed),
            Some(4)
        );
    }

    #[test]
    fn defense_checks_alliance_from_the_injured_subjects_side() {
        let mut factions = Factions::default();
        factions
            .relations
            .entry("blue".into())
            .or_default()
            .insert("red".into(), super::Relation::Ally);
        let blue = DefenseParty {
            team: Some("blue".into()),
            ..DefenseParty::default()
        };
        let red = DefenseParty {
            team: Some("red".into()),
            ..DefenseParty::default()
        };
        assert!(!blue.may_harm(&red, &factions, || true));
        assert!(red.may_harm(&blue, &factions, || true));
        assert!(!red.may_harm(&blue, &factions, || false));
    }
}

#[cfg(test)]
mod shared_escort_tests {
    use super::{Aggression, Class, Factions, Order, Recruit, can_attack_recruit};
    use crate::orders::TargetOrder::Protect;

    #[test]
    fn different_owners_cannot_attack_another_recruit_protecting_the_same_target() {
        let factions = Factions::default();
        let mut first = Recruit::new(Class::Recruit, [0.; 3]);
        let mut second = Recruit::new(Class::Recruit, [0.; 3]);
        first.owner = Some([1; 16]);
        second.owner = Some([2; 16]);
        first.aggression = Aggression::Aggressive;
        second.aggression = Aggression::Aggressive;
        assert!(can_attack_recruit(&first, &second, &factions, 0, false));

        first.order = Order::Protect;
        first.target_order = Some(Protect([3; 16]));
        second.order = Order::Protect;
        second.target_order = Some(Protect([3; 16]));
        assert!(!can_attack_recruit(&first, &second, &factions, 0, false));
        assert!(!can_attack_recruit(&second, &first, &factions, 0, true));

        second.target_order = Some(Protect([4; 16]));
        assert!(can_attack_recruit(&first, &second, &factions, 0, false));
        second.order = Order::Wander;
        second.target_order = None;
        assert!(can_attack_recruit(&first, &second, &factions, 0, true));
    }
}

#[cfg(test)]
mod move_retry_tests {
    use super::{Class, Order, Recruit, explicit_move_retry_due, move_to_retry_step};
    use std::cell::RefCell;

    #[test]
    fn explicit_move_retry_uses_six_mounted_and_ten_on_foot_ticks() {
        let mut next = 0;
        assert!(explicit_move_retry_due(&mut next, 91, true, false));
        assert_eq!(next, 101);
        assert!(!explicit_move_retry_due(&mut next, 100, false, true));
        assert!(explicit_move_retry_due(&mut next, 101, false, true));
        assert_eq!(next, 107);
        assert!(!explicit_move_retry_due(&mut next, 106, false, true));
        assert!(explicit_move_retry_due(&mut next, 107, false, false));
        assert_eq!(next, 117);
        assert!(explicit_move_retry_due(&mut next, 110, true, true));
        assert_eq!(next, 116);
    }

    #[test]
    fn explicit_move_only_jumps_during_due_unfinished_navigation() {
        let mut recruit = Recruit::new(Class::Shieldman, [0.; 3]);
        recruit.owner = Some([1; 16]);
        recruit.move_to([10, 64, 10]);
        // The live arrival test uses horizontal distance only: 3^2 + 1^2
        // exactly 10 still moves, 3^2 is already within the post radius.
        let far = Some([13., 80., 11.]);
        let arrived = Some([13., 80., 10.]);
        for (due, position, touch, expected, steps) in [
            (false, far, Some(true), false, &[][..]),
            (false, arrived, Some(true), false, &[][..]),
            (true, None, Some(true), false, &["position"][..]),
            (
                true,
                far,
                Some(true),
                false,
                &["position", "walk", "collision", "jump"][..],
            ),
            (
                true,
                far,
                Some(false),
                false,
                &["position", "walk", "collision"][..],
            ),
            (
                true,
                far,
                None,
                false,
                &["position", "walk", "collision"][..],
            ),
            (true, arrived, Some(true), true, &["position"][..]),
        ] {
            let calls = RefCell::new(Vec::new());
            let result = move_to_retry_step(
                due,
                &recruit,
                || {
                    calls.borrow_mut().push("position");
                    position
                },
                || calls.borrow_mut().push("walk"),
                || {
                    calls.borrow_mut().push("collision");
                    touch
                },
                || calls.borrow_mut().push("jump"),
            );
            assert_eq!(calls.into_inner(), steps);
            assert_eq!(result.is_some(), expected);
            if let Some(result) = result {
                assert_eq!(result.order, Order::Hold);
                assert_eq!(result.move_target, None);
                assert_eq!(
                    result.anchor.map(f64::to_bits),
                    [13., 80., 10.].map(f64::to_bits)
                );
                assert_eq!(result.owner, recruit.owner);
            }
            assert_eq!(recruit.move_target, Some([10, 64, 10]));
            assert_eq!(recruit.order, Order::Wander);
        }
    }
}

#[cfg(test)]
mod wander_jump_tests {
    use super::{Class, Order, Recruit, goal_phase, ordinary_wander_jump};
    use std::cell::RefCell;

    #[test]
    fn ordinary_wander_jump_requires_a_tick_without_mount_target_or_idle_path() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.order = Order::Wander;
        assert!(!ordinary_wander_jump(
            &recruit,
            goal_phase::START,
            || panic!("non-tick mount read"),
            || panic!("non-tick target read"),
            || panic!("non-tick path read"),
            || panic!("non-tick collision read"),
        ));
        for (mounted, target, navigating, reads) in [
            (true, false, true, &["mount"][..]),
            (false, true, true, &["mount", "target"][..]),
            (false, false, false, &["mount", "target", "path"][..]),
        ] {
            let seen = RefCell::new(Vec::new());
            assert!(!ordinary_wander_jump(
                &recruit,
                goal_phase::TICK,
                || {
                    seen.borrow_mut().push("mount");
                    mounted
                },
                || {
                    seen.borrow_mut().push("target");
                    target
                },
                || {
                    seen.borrow_mut().push("path");
                    navigating
                },
                || panic!("ineligible path collision read"),
            ));
            assert_eq!(seen.into_inner(), reads);
        }
    }

    #[test]
    fn ordinary_wander_jump_requires_positive_contact_on_the_actual_path() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.order = Order::Wander;
        for collision in [None, Some(false), Some(true)] {
            let seen = RefCell::new(Vec::new());
            assert_eq!(
                ordinary_wander_jump(
                    &recruit,
                    goal_phase::TICK,
                    || {
                        seen.borrow_mut().push("mount");
                        false
                    },
                    || {
                        seen.borrow_mut().push("target");
                        false
                    },
                    || {
                        seen.borrow_mut().push("path");
                        true
                    },
                    || {
                        seen.borrow_mut().push("collision");
                        collision
                    },
                ),
                collision == Some(true)
            );
            assert_eq!(seen.into_inner(), ["mount", "target", "path", "collision"]);
        }
    }

    #[test]
    fn ordinary_wander_jump_does_not_observe_other_orders_and_active_roles() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.order = Order::Wander;
        let mut states = Vec::new();

        let mut hold = recruit.clone();
        hold.order = Order::Hold;
        states.push(hold);
        let mut rest = recruit.clone();
        rest.rest_requested = true;
        states.push(rest);
        let mut move_to = recruit.clone();
        move_to.move_to([10, 60, 10]);
        states.push(move_to);
        let mut mount = recruit.clone();
        mount.target_order = Some(crate::orders::TargetOrder::Mount([1; 16], 20));
        states.push(mount);
        let mut route = recruit.clone();
        route.route = crate::routes::ActiveRoute::decode(&[0; 18]);
        assert!(route.route.is_some());
        states.push(route);
        let mut army = recruit.clone();
        army.army_leader = Some(([2; 16], 1));
        states.push(army);
        let mut patrol = recruit.clone();
        patrol.patrol = crate::patrols::Patrol::decode(&[1, 0, 0, 0, 0, 0, 0]);
        assert!(patrol.patrol.is_some());
        states.push(patrol);
        recruit.mission = Some(crate::special::Mission::Scout { seconds: 10 });
        states.push(recruit);

        for state in states {
            assert!(!ordinary_wander_jump(
                &state,
                goal_phase::TICK,
                || panic!("ineligible wander mount read"),
                || panic!("ineligible wander target read"),
                || panic!("ineligible wander navigation read"),
                || panic!("ineligible wander collision read"),
            ));
        }
    }
}
