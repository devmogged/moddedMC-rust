//! Native recruit AI goals, shared by all 12 registered recruit classes.
//! Ownership and orders are saved per mob; runtime goal memory is transient.
//! Attack filtering consults the save-global faction and treaty policy.
//! The original NeoForge target selector and formation code are far larger;
//! host capabilities are described in INTEGRATION.md.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::{
        ENTITY_ALIVE, Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::{Goal, MobAi, goal_control, goal_phase},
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
const NOBLE_REST: u64 = 12;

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

static NEXT_ATTACK: OnceLock<Mutex<HashMap<i32, u64>>> = OnceLock::new();
static MELEE_PATHING: OnceLock<Mutex<HashMap<i32, u64>>> = OnceLock::new();
static BOW_DRAW: OnceLock<Mutex<HashMap<i32, BowDraw>>> = OnceLock::new();
static CROSSBOW_CHARGE: OnceLock<Mutex<HashMap<i32, CrossbowCharge>>> = OnceLock::new();
static WANDER_MEMORY: OnceLock<Mutex<HashMap<i32, WanderMemory>>> = OnceLock::new();
static HOLD_RETRY: OnceLock<Mutex<HashMap<i32, u8>>> = OnceLock::new();
static MOVE_RETRY: OnceLock<Mutex<HashMap<i32, u64>>> = OnceLock::new();
static FOLLOW_RETRY: OnceLock<Mutex<HashMap<i32, u64>>> = OnceLock::new();
static FACE_ROTATIONS: OnceLock<Mutex<HashMap<i32, FaceRotation>>> = OnceLock::new();
static CAVALRY_CHARGE: OnceLock<Mutex<HashMap<i32, ChargeRun>>> = OnceLock::new();
static DISMOUNT_COOLDOWNS: OnceLock<Mutex<HashMap<i32, DismountCooldown>>> = OnceLock::new();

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

#[cfg(test)]
#[test]
fn deliberate_dismount_expires_after_180_ticks_and_respects_new_mount_orders() {
    let mut state = Recruit::new(Class::Recruit, [0.; 3]);
    assert!(state.hire([1; 16], [0.; 3]));
    let cooldown = DismountCooldown::new(&state, 1000);
    assert!(cooldown.active(&state, 1000));
    assert!(cooldown.active(&state, 1179));
    assert!(!cooldown.active(&state, 1180));
    state.target_order = Some(crate::orders::TargetOrder::Mount([3; 16], 10));
    assert!(!cooldown.active(&state, 1001));
    state.target_order = None;
    assert!(state.transfer([1; 16], [2; 16]));
    assert!(!cooldown.active(&state, 1001));
}

pub(crate) fn begin_dismount(id: i32, state: &Recruit) {
    DISMOUNT_COOLDOWNS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id, DismountCooldown::new(state, tick_count()));
}

pub(crate) fn cancel_dismount(id: i32) {
    if let Some(cooldowns) = DISMOUNT_COOLDOWNS.get() {
        cooldowns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

fn dismount_cooldown_active(mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(cooldowns) = DISMOUNT_COOLDOWNS.get() else {
        return false;
    };
    let mut cooldowns = cooldowns.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(cooldown) = cooldowns.get(&mob.id()) else {
        return false;
    };
    if !cooldown.active(state, tick_count()) {
        cooldowns.remove(&mob.id());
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
    FACE_ROTATIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(mob.id(), FaceRotation { yaw, remaining });
}

pub(crate) fn face_yaw(id: i32) -> Option<f32> {
    FACE_ROTATIONS
        .get()?
        .lock()
        .ok()?
        .get(&id)
        .map(|rotation| rotation.yaw)
}

fn tick_face(ai: MobAi, mob: Entity<'_>) {
    let Some(rotations) = FACE_ROTATIONS.get() else {
        return;
    };
    let change = {
        let mut rotations = rotations.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(rotation) = rotations.get_mut(&mob.id()) else {
            return;
        };
        let change = rotation.tick(ai.navigating(mob));
        if rotation.remaining == 0 {
            rotations.remove(&mob.id());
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
    if Class::from_id(kind) == Some(Class::Noble) {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: NOBLE_REST,
                priority: 4,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    for (key, priority, controls) in [
        (GUARD_TARGET, 1, goal_control::TARGET),
        (FIGHT, 2, goal_control::MOVE | goal_control::LOOK),
        (SHIELD, 2, 0),
        (UPKEEP, 3, goal_control::MOVE | goal_control::LOOK),
        (MOUNT, 3, goal_control::MOVE),
        (STRATEGIC_FIRE, 3, goal_control::LOOK),
        (MOVE_TO, 3, goal_control::MOVE),
        (PATROL, 3, goal_control::MOVE),
        (FOLLOW, 4, goal_control::MOVE),
        (WANDER, 8, goal_control::MOVE),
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
    Ok(())
}

pub fn clear(id: i32) {
    crate::noble::clear_bed(id);
    cancel_dismount(id);
    clear_cavalry_charge(id);
    clear_ranged_charge(id);
    clear_move_retry(id);
    clear_follow_retry(id);
    clear_melee_pathing(id);
    clear_hold_retry(id);
    if let Some(rotations) = FACE_ROTATIONS.get() {
        rotations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
    if let Some(map) = NEXT_ATTACK.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
    if let Some(map) = WANDER_MEMORY.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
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
    owner_pose(world, owner).map(|(position, _)| position)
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

fn owner_pose(world: World<'_>, owner: [u8; 16]) -> Option<([f64; 3], f32)> {
    let mobs = MOBS.get()?;
    let entities = ENTITIES.get()?;
    entities.with_entity(world, mobs.by_uuid(world, &owner)?, |e| {
        if e.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(e) == Some(3) {
            return None;
        }
        e.view().map(|view| (view.position, view.yaw))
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
    let rules = crate::config::faction_rules();
    if state.aggression == Aggression::Passive
        || !factions.can_harm(
            owner,
            target,
            now,
            rules.global_team.then_some(rules.friendly_fire),
        )
    {
        return false;
    }
    // Neutral targets enemy factions and retaliates against attackers. Aggressive
    // and Raid also target neutral players/recruits; allies and treaties remain safe.
    retaliating
        || state.aggression != Aggression::Neutral
        || factions.player_relation(owner, target) == Relation::Enemy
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
        && !crate::special::delivering(other)
        && state.aggression != Aggression::Passive
        && (state.owner.is_some() || source_team.is_some())
        && (other.owner.is_some() || target_team.is_some())
        && !(state.owner.is_some() && state.owner == other.owner)
        && factions.can_harm_factions(
            source_team,
            target_team,
            now,
            rules.global_team.then_some(rules.friendly_fire),
        )
        && (retaliating
            || state.aggression != Aggression::Neutral
            || source_team
                .zip(target_team)
                .is_some_and(|(a, b)| factions.relation(a, b) == Relation::Enemy))
        && !state.group.is_some_and(|group| other.group == Some(group))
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
            if mobs
                .uuid(enemy)
                .is_some_and(|uuid| state.owner == Some(uuid) || matches!(state.target_order, Some(crate::orders::TargetOrder::Protect(target)) if target == uuid))
            {
                return false;
            }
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
                        });
                }
                // Unowned and broken-state recruits are never considered enemy.
                return false;
            }
            if matches!(enemy.type_id(), "minecraft:player" | "player") {
                if state.village_guard && state.owner.is_none() {
                    return enemy.view().is_some_and(|view| within_melee_post(state, view.position))
                        && mob.view().is_some_and(|view| {
                            crate::villages::hostile_player(world, view.position, enemy)
                        });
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
                return mobs.uuid(enemy).is_some_and(|uuid| {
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
                });
            }
            hostile(enemy.type_id())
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
    if let Some((attacker, _)) = ai.last_hurt_by(mob)
        && target_allowed(state, world, mob, attacker, true, &factions)
        && visible_target(world, mob, state, attacker)
    {
        return Some(attacker);
    }
    let protected = match state.target_order {
        Some(crate::orders::TargetOrder::Protect(target)) => Some(target),
        _ => state.owner,
    };
    if let Some(owner) = protected
        && let Some(mobs) = MOBS.get()
        && let Some(owner_id) = mobs.by_uuid(world, &owner)
        && let Some(attacker) = entities
            .with_entity(world, owner_id, |e| ai.last_hurt_by(e).map(|(id, _)| id))
            .flatten()
        && target_allowed(state, world, mob, attacker, true, &factions)
        && visible_target(world, mob, state, attacker)
    {
        return Some(attacker);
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
        .entities_in(world, min, max, mob.id())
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
                    && mobs.health(mob).is_some_and(|(health, maximum)| {
                        next.needs_to_eat(health, maximum, ai.target(mob).is_some())
                    }) {
                    crate::units::eat_reserved(&mut next)
                } else {
                    None
                };
                if (!changed && eaten.is_none()) || mobs.set_state(mob, &next.encode()) {
                    if (morale_due && state.class != Class::Noble) || eaten.is_some() {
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
                if ai.target(mob).is_some() {
                    let _ = ai.set_target(world, mob, None);
                }
                return false;
            }
            let existing = validate_retained_target(
                ai.target(mob),
                |id| can_attack(state, world, mob, id),
                || {
                    let _ = ai.set_target(world, mob, None);
                },
            );
            let helm = if state.class == Class::Captain && mob.vehicle().is_some() {
                mob.vehicle()
                    .filter(|_| crate::captain::mounted(world, mob, state))
            } else {
                None
            };
            let choose_target = || {
                helm.map_or_else(
                    || target_candidate(world, mob, state),
                    |ship| crate::captain::target_candidate(world, mob, state, ship),
                )
            };
            if let Some(target) = existing {
                let center = mob.view().map(|v| v.position);
                let enemy = ENTITIES.get().and_then(|entities| {
                    entities
                        .with_entity(world, target, |e| e.view().map(|v| v.position))
                        .flatten()
                });
                if center.zip(enemy).is_some_and(|(a, b)| {
                    if helm.is_some() {
                        near(a, b, crate::captain::CONTACT_RANGE)
                    } else {
                        near(a, b, target_retention(state)) && within_melee_post(state, b)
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

// RecruitFollowOwnerGoal.java:27–30 checks eligibility at most every 10 ticks.
// shortcut: stagger by entity ID instead of retaining a per-goal timestamp.
// Pumpkin checks goal starts on alternate entity ticks, so each slot spans
// two server ticks to accommodate either selector phase.
fn follow_start_check_due(order: Order, now: u64, id: i32) -> bool {
    order != Order::Follow || (now >= 10 && (now % 10) / 2 == id.rem_euclid(5) as u64)
}

fn clear_follow_retry(id: i32) {
    if let Some(retries) = FOLLOW_RETRY.get() {
        retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

// RecruitFollowOwnerGoal.java:59–61,71–76: reset the path timer on start.
fn follow_retry_due(id: i32, now: u64, starting: bool) -> bool {
    move_retry_due(
        FOLLOW_RETRY
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id)
            .or_default(),
        now,
        starting,
    )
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
    let Some((owner_pos, yaw)) = owner_pose(world, follow_target) else {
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
            if follow_retry_due(mob.id(), tick_count(), phase == goal_phase::START) {
                ai.look_at(mob, owner_pos);
                let _ = ai.walk_to(mob, target, 1.05);
            }
            false
        }
        _ => false,
    }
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
                && near(view.position, target_pos, 32.)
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
        let mut draws = BOW_DRAW
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let draw = draws.entry(mob.id()).or_default();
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
        let mut charges = CROSSBOW_CHARGE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let charge = charges.entry(mob.id()).or_default();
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
    CROSSBOW_CHARGE.get().is_some_and(|charges| {
        charges
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .is_some_and(|charge| stage_charged(charge.stage))
    })
}

fn stop_ranged_use(mob: Entity<'_>, state: &Recruit) {
    crate::shield::ranged_use(mob, false);
    if clear_ranged_charge(mob.id()) {
        crate::shield::sync_main_hand(mob, state, false);
    }
}

fn clear_ranged_charge(id: i32) -> bool {
    if let Some(draws) = BOW_DRAW.get() {
        draws
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
    CROSSBOW_CHARGE.get().is_some_and(|charges| {
        charges
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
            .is_some_and(|charge| stage_charged(charge.stage))
    })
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
    if let Some(map) = MELEE_PATHING.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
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
    if let Some(charges) = CAVALRY_CHARGE.get() {
        charges
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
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
        ENTITY_ALIVE,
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
    let mut charges = CAVALRY_CHARGE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let ground = cavalry_ground(position);
    let run = charges.entry(id).or_insert(ChargeRun {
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
                    let mut paths = MELEE_PATHING
                        .get_or_init(Default::default)
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let now = tick_count();
                    let id = mob.id();
                    melee_chase_speed(paths.entry(id).or_default(), now, squared, || {
                        world
                            .random_int(4)
                            .map_or((now ^ id as u64) % 4, |draw| draw as u64)
                    })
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
                    if let Some(run) = CAVALRY_CHARGE
                        .get_or_init(Default::default)
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get_mut(&mob.id())
                    {
                        run.exit = Some((exit, now.saturating_add(126)));
                    }
                    let _ = ai.walk_to(mob, exit, 1.15);
                } else {
                    ai.stop(mob);
                }
                let mut deadlines = NEXT_ATTACK
                    .get_or_init(|| Mutex::new(HashMap::new()))
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let now = tick_count();
                if deadlines
                    .get(&mob.id())
                    .is_none_or(|deadline| now >= *deadline)
                {
                    let (amount, interval) = melee_damage_and_cooldown(state);
                    deadlines.insert(mob.id(), now.saturating_add(interval));
                    drop(deadlines);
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
    if let Some(retries) = HOLD_RETRY.get() {
        retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

// RecruitHoldPosGoal.java:20–23,38–46: reset on start and count only ticks
// spent away from the post.
fn hold_retry_due(id: i32, phase: u32, needs_move: bool) -> bool {
    if phase == goal_phase::START {
        clear_hold_retry(id);
        return false;
    }
    if phase != goal_phase::TICK || !needs_move {
        return false;
    }
    let mut retries = HOLD_RETRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let remaining = retries.entry(id).or_default();
    *remaining = remaining.saturating_sub(1);
    if *remaining != 0 {
        return false;
    }
    *remaining = 10;
    true
}

fn wander(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_hold_retry(mob.id());
        if let Some(memory) = WANDER_MEMORY.get() {
            memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&mob.id());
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
            goal_phase::CAN_START => tick_count().is_multiple_of(20),
            goal_phase::CONTINUE => true,
            goal_phase::START | goal_phase::TICK => {
                let now = tick_count();
                let search = {
                    let memory = WANDER_MEMORY.get_or_init(|| Mutex::new(HashMap::new()));
                    let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                    // Wander has its own transient origin, not the saved hold/return anchor.
                    let entry = memory
                        .entry(mob.id())
                        .or_insert_with(|| WanderMemory::new(current, now));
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
            if let Some(memory) = WANDER_MEMORY.get() {
                memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&mob.id());
            }
            let needs_move = !at_order_anchor(state, current);
            let due = if state.order == Order::Return {
                clear_hold_retry(mob.id());
                phase == goal_phase::START || tick_count().is_multiple_of(10)
            } else {
                hold_retry_due(mob.id(), phase, needs_move)
            };
            if needs_move {
                if due {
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
    if let Some(retries) = MOVE_RETRY.get() {
        retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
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

// RecruitMoveToPosGoal.java:23-48: retry navigation every ten ticks and
// switch to holding the actual arrival position within squared XZ distance 10.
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
            let due = move_retry_due_at(
                MOVE_RETRY
                    .get_or_init(Default::default)
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(mob.id())
                    .or_default(),
                tick_count(),
                phase == goal_phase::START,
                if mob.vehicle().is_some() { 5 } else { 10 },
            );
            if mob.horizontal_collision() == Some(true) {
                ai.request_jump(mob);
            }
            if due {
                let Some(current) = navigation_position(world, mob) else {
                    return false;
                };
                let mut next = state.clone();
                if next.finish_move(current) {
                    if MOBS
                        .get()
                        .is_some_and(|mobs| mobs.set_state(mob, &next.encode()))
                    {
                        clear_move_retry(mob.id());
                        ai.stop(mob);
                    }
                } else {
                    let _ = ai.walk_to(mob, target.map(f64::from), 1.05);
                }
            }
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if let Some(result) = crate::pillagers::goal(key, phase, world, mob) {
        return result;
    }
    if let Some(result) = crate::patrols::caravan_goal(key, phase, world, mob) {
        return result;
    }
    let Some(mut state) = state(mob) else {
        return false;
    };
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
    if key == SHIELD {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => true,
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
                    || state.route.is_some())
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
        NOBLE_REST => crate::noble::rest(phase, world, mob, &state),
        UPKEEP => crate::upkeep::goal(phase, world, mob, &state),
        MOUNT => mount(phase, world, mob, &state),
        STRATEGIC_FIRE => strategic_fire(phase, world, mob, &state),
        FOLLOW => follow(phase, world, mob, &state),
        WANDER => wander(phase, world, mob, &state),
        MOVE_TO => move_to(phase, world, mob, &state),
        PATROL if state.route.is_some() => crate::routes::goal(phase, world, mob, &state),
        PATROL => crate::patrols::goal(phase, world, mob, &state),
        _ => false,
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn moving_formation_rotates_with_commander() {
        let slot = moving_formation_slot([10., 64., 20.], 90., [2., 3.]);
        assert!((slot[0] - 7.).abs() < 1e-9);
        assert!((slot[2] - 22.).abs() < 1e-9);
        assert!((slot[1] - 64.).abs() < 1e-9);
    }

    #[test]
    fn move_retries_are_relative_to_each_goal_start() {
        let mut first = 0;
        let mut second = 0;
        assert!(move_retry_due(&mut first, 3, true));
        assert!(move_retry_due(&mut second, 7, true));
        assert!(!move_retry_due(&mut first, 10, false));
        assert!(!move_retry_due(&mut second, 10, false));
        assert!(move_retry_due(&mut first, 13, false));
        assert!(!move_retry_due(&mut second, 13, false));
        assert!(move_retry_due(&mut second, 17, false));
        assert!(move_retry_due(&mut first, 18, true));
        assert!(!move_retry_due(&mut first, 23, false));
        assert!(move_retry_due(&mut first, 28, false));
    }

    #[test]
    fn melee_chase_uses_source_speed_at_every_distance() {
        for squared in [9.0, 64.0, 81.0, 257.0, 2025.0] {
            let mut next = 0;
            let speed = melee_chase_speed(&mut next, 100, squared, || 0).unwrap();
            assert!((speed - 1.05).abs() < 1e-9);
            assert!(melee_chase_speed(&mut next, 101, squared, || panic!("early draw")).is_none());
        }
    }

    #[test]
    fn melee_chase_waits_between_path_requests_and_backs_off_at_distance() {
        for (squared, extra) in [(256.0, 0), (257.0, 5), (2024.0, 5), (2025.0, 10)] {
            for draw in 0..4 {
                let mut next = 0;
                assert!(melee_path_due(&mut next, 100, squared, || draw));
                assert_eq!(next, 104 + draw + extra);
                let deadline = next;
                for tick in 101..deadline {
                    assert!(!melee_path_due(&mut next, tick, squared, || panic!(
                        "early draw"
                    )));
                    assert_eq!(next, deadline);
                }
                assert!(melee_path_due(&mut next, deadline, squared, || 0));
            }
        }
    }

    #[test]
    fn passive_regeneration_heals_gradually_at_the_source_hunger_threshold() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.hunger = 70;
        assert!(recruit.owner.is_none());
        let mut health = 10.0;
        for _ in 0..50 {
            health += passive_heal_amount(recruit.hunger, health, 20.0);
        }
        assert!((health - 11.0).abs() < 0.0001);
        assert!((passive_heal_amount(70, 10.0, 20.0) - 0.02).abs() < 0.0001);
        assert!(passive_heal_amount(69, 10.0, 20.0).abs() < 0.0001);
        assert!(passive_heal_amount(100, 20.0, 20.0).abs() < 0.0001);
        assert!((passive_heal_amount(70, 19.99, 20.0) - 0.01).abs() < 0.0001);
    }

    #[test]
    fn unhired_recruits_advance_hunger_and_recover_morale() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(recruit.owner.is_none());
        for tick in 1..=60 {
            assert!(advance_periodic_needs(&mut recruit, tick == 60, || true));
        }
        assert_eq!(recruit.hunger, 48);
        assert_eq!(recruit.morale, 52);
        let restored = Recruit::decode(&recruit.encode()).unwrap();
        assert!(restored.owner.is_none());
        assert_eq!(restored.hunger, 48);
        assert_eq!(restored.morale, 52);

        let mut noble = Recruit::new(Class::Noble, [0.; 3]);
        assert!(!advance_periodic_needs(&mut noble, true, || true));
        assert_eq!(noble.hunger, 50);
        assert_eq!(noble.morale, 50);
    }

    #[test]
    fn bowmen_and_crossbowmen_keep_following_distant_owners_while_shooting() {
        let position = [0., 64., 0.];
        let distant = [10.01, 64., 0.];
        for class in [Class::Bowman, Class::Crossbowman] {
            let mut recruit = Recruit::new(class, position);
            recruit.order = Order::Follow;
            let destination = ranged_follow_destination(&recruit, position, Some(distant)).unwrap();
            assert!(distance_squared(destination, distant) < 1e-10);
            assert!(ranged_follow_destination(&recruit, position, Some([10., 64., 0.])).is_none());
            assert!(ranged_follow_destination(&recruit, position, None).is_none());
            recruit.order = Order::Wander;
            assert!(ranged_follow_destination(&recruit, position, Some(distant)).is_none());
        }
        let mut nomad = Recruit::new(Class::Nomad, position);
        nomad.order = Order::Follow;
        assert!(ranged_follow_destination(&nomad, position, Some(distant)).is_none());
    }

    #[test]
    fn wandering_crossbowmen_shoot_without_chasing_distant_targets() {
        let mut recruit = Recruit::new(Class::Crossbowman, [0.; 3]);
        recruit.order = Order::Wander;
        assert!(!ranged_chases_distant_target(&recruit, 3500.));
        assert!(!ranged_chases_distant_target(&recruit, 4499.));
        recruit.order = Order::Follow;
        assert!(ranged_chases_distant_target(&recruit, 3500.));
        assert!(!ranged_chases_distant_target(&recruit, 3499.));
        let mut bowman = Recruit::new(Class::Bowman, [0.; 3]);
        bowman.order = Order::Wander;
        assert!(ranged_chases_distant_target(&bowman, 3500.));
    }

    #[test]
    fn bowmen_retreat_from_close_targets_only_when_free_to_move() {
        let mut bowman = Recruit::new(Class::Bowman, [0., 64., 0.]);
        let position = [0., 64., 0.];
        let target = [5., 64., 0.];
        bowman.order = Order::Wander;
        let destination = bowman_retreat(&bowman, position, target, None).unwrap();
        assert!((destination[0] + 10.).abs() < 0.00001);
        assert!((destination[1] - 64.).abs() < 0.00001);
        assert!(bowman_retreat(&bowman, position, [10., 64., 7.], None).is_some());
        assert!(bowman_retreat(&bowman, position, [10., 64., 8.], None).is_none());
        assert!(bowman_retreat(&bowman, position, [4.9, 64., 0.], None).is_none());
        bowman.order = Order::Follow;
        assert!(bowman_retreat(&bowman, position, target, Some([10., 64., 0.])).is_some());
        assert!(bowman_retreat(&bowman, position, target, Some([11., 64., 0.])).is_none());
        assert!(bowman_retreat(&bowman, position, target, None).is_none());
        bowman.order = Order::Hold;
        assert!(bowman_retreat(&bowman, position, target, None).is_none());
        bowman.order = Order::HoldHere;
        assert!(bowman_retreat(&bowman, position, target, None).is_none());
        for class in [Class::Crossbowman, Class::Nomad] {
            let mut recruit = Recruit::new(class, position);
            recruit.order = Order::Wander;
            assert!(bowman_retreat(&recruit, position, target, None).is_none());
        }
    }

    #[test]
    fn melee_start_range_depends_on_recruit_class() {
        for class in [Class::Bowman, Class::Crossbowman, Class::Nomad] {
            assert!(melee_start_allowed(class, 25.0));
            assert!(!melee_start_allowed(class, 25.01));
        }
        for class in [Class::Recruit, Class::Shieldman, Class::Horseman] {
            assert!(melee_start_allowed(class, 1024.0));
            assert!(!melee_start_allowed(class, 1024.01));
        }
    }

    #[test]
    fn melee_reach_matches_upstream_squared_distance_boundary() {
        assert!(within_melee_reach(4.99));
        assert!(within_melee_reach(5.0));
        assert!(!within_melee_reach(5.01));
        assert!(!within_melee_reach(6.25));
    }

    #[test]
    fn bow_draw_waits_for_full_charge_and_distance_delay() {
        // RecruitRangedBowAttackGoal.java:145–156; NomadAttackAI.java:126–137.
        let mut draw = BowDraw::default();
        let delay = crate::ranged::bow_interval(44.) - 20;
        for now in 100..120 {
            assert!(!draw.tick(1, now, delay, true));
        }
        assert!(draw.tick(1, 120, delay, true));
        for now in 121..160 {
            assert!(!draw.tick(1, now, delay, true));
        }
        assert!(draw.tick(1, 160, delay, true));
    }

    #[test]
    fn bow_draw_restarts_after_ammunition_loss_or_target_change() {
        // RecruitRangedBowAttackGoal.java:98–105,145–156.
        let mut draw = BowDraw::default();
        assert!(!draw.tick(1, 0, 10, true));
        assert!(!draw.tick(1, 19, 10, false));
        assert!(!draw.tick(1, 20, 10, true));
        assert!(!draw.tick(2, 39, 10, true));
        assert!(!draw.tick(2, 58, 10, true));
        assert!(draw.tick(2, 59, 10, true));
    }

    #[test]
    fn crossbow_reloads_before_first_and_subsequent_shots() {
        // CrossbowWeapon.java:44-46; RecruitRangedCrossbowAttackGoal.java:
        // 102-105, 173-230. Reload starts on the tick after IDLE; aiming
        // includes the visibility accumulated during reload.
        let mut charge = CrossbowCharge::default();
        for now in 0..43 {
            assert!(!charge.tick(1, now, true));
        }
        assert!(charge.tick(1, 43, true));
        for now in 44..87 {
            assert!(!charge.tick(1, now, true));
        }
        assert!(charge.tick(1, 87, true));
    }

    #[test]
    fn crossbow_cancels_charge_on_ammo_loss_and_target_change() {
        // RecruitRangedCrossbowAttackGoal.java:40-78, 173-178, 245-247.
        let mut charge = CrossbowCharge::default();
        for now in 0..43 {
            assert!(!charge.tick(1, now, true));
        }
        assert!(!charge.tick(1, 43, false));
        for now in 44..87 {
            assert!(!charge.tick(1, now, true));
        }
        for now in 87..130 {
            assert!(!charge.tick(2, now, true));
        }
        assert!(charge.tick(2, 130, true));
    }

    #[test]
    fn aggression_never_flags_passive_villagers_or_players_as_hostile() {
        for benign in [
            "minecraft:villager",
            "minecraft:player",
            "minecraft:wolf",
            "minecraft:iron_golem",
            "minecraft:allay",
        ] {
            assert!(!hostile(benign), "{benign}");
            assert!(
                !hostile(benign.strip_prefix("minecraft:").unwrap()),
                "{benign}"
            );
        }
        for hostile_name in [
            "minecraft:zombie",
            "minecraft:pillager",
            "minecraft:warden",
            "minecraft:creeper",
            "minecraft:shulker",
        ] {
            assert!(hostile(hostile_name), "{hostile_name}");
            assert!(
                hostile(hostile_name.strip_prefix("minecraft:").unwrap()),
                "{hostile_name}"
            );
        }
        assert!(!hostile("other:zombie"));
    }

    #[test]
    fn hostile_classification_includes_missing_undead_and_illager_types() {
        for id in ["zombie_villager", "giant", "illusioner"] {
            assert!(hostile(id));
            assert!(hostile(&format!("minecraft:{id}")));
            assert!(!hostile(&format!("other:{id}")));
        }
    }

    #[test]
    fn ordinary_piglins_are_monsters_for_neutral_recruits() {
        // AbstractRecruitEntity.java:1935-1950 includes Enemy implementations.
        assert!(hostile("piglin"));
        assert!(hostile("minecraft:piglin"));
        assert!(!hostile("other:piglin"));
        assert!(!crate::config::target_blacklisted("minecraft:piglin"));
    }

    #[test]
    fn hostile_classification_allows_configurable_blacklisted_monsters() {
        // AbstractRecruitEntity.java:1915-1919,1935-1950 separates the
        // blacklist from the Enemy classification.
        for id in ["enderman", "zombified_piglin"] {
            assert!(hostile(id));
            assert!(hostile(&format!("minecraft:{id}")));
            assert!(!hostile(&format!("other:{id}")));
        }
    }

    #[test]
    fn raids_never_damage_same_owner_or_same_group_recruits() {
        let mut shooter = Recruit::new(Class::Bowman, [0., 64., 0.]);
        assert!(shooter.hire([1; 16], [0., 64., 0.]));
        shooter.aggression = Aggression::Raid;
        shooter.group = Some([3; 16]);
        let mut other = Recruit::new(Class::Recruit, [0., 64., 0.]);
        let factions = Factions::default();
        assert!(!can_attack_recruit(&shooter, &other, &factions, 0, false));
        other.owner = shooter.owner;
        other.group = Some([4; 16]);
        assert!(!can_attack_recruit(&shooter, &other, &factions, 0, false));
        other.owner = Some([2; 16]);
        other.group = shooter.group;
        assert!(!can_attack_recruit(&shooter, &other, &factions, 0, false));
        other.group = Some([4; 16]);
        assert!(can_attack_recruit(&shooter, &other, &factions, 0, false));
        shooter.aggression = Aggression::Neutral;
        assert!(!can_attack_recruit(&shooter, &other, &factions, 0, false));
        assert!(can_attack_recruit(&shooter, &other, &factions, 0, true));
        shooter.aggression = Aggression::Aggressive;
        assert!(can_attack_recruit(&shooter, &other, &factions, 0, false));
        shooter.aggression = Aggression::Passive;
        assert!(!can_attack_recruit(&shooter, &other, &factions, 0, true));
    }

    #[test]
    fn neutral_scout_filters_diplomacy_and_active_messengers() {
        let mut scout = Recruit::new(Class::Scout, [0.; 3]);
        assert!(scout.hire([1; 16], [0.; 3]));
        scout.aggression = Aggression::Neutral;
        let mut messenger = Recruit::new(Class::Messenger, [0.; 3]);
        assert!(messenger.hire([2; 16], [0.; 3]));
        let mut factions = Factions::default();
        for (id, uuid) in [("red", [1; 16]), ("blue", [2; 16])] {
            factions.teams.insert(
                id.into(),
                factions::Faction {
                    id: id.into(),
                    display_name: id.into(),
                    leader: uuid,
                    members: vec![factions::Member {
                        uuid,
                        name: id.into(),
                    }],
                    invitations: vec![],
                    requests: vec![],
                    unit_color: 0,
                    team_color: 0,
                    banner: vec![],
                    max_npcs_per_player: None,
                    friendly_fire: false,
                },
            );
        }
        assert!(!can_attack_recruit(&scout, &messenger, &factions, 0, false));
        factions
            .relations
            .entry("red".into())
            .or_default()
            .insert("blue".into(), Relation::Enemy);
        assert!(can_attack_recruit(&scout, &messenger, &factions, 0, false));
        let mut released = messenger.clone();
        assert!(released.release(Some("blue".into())));
        assert!(can_attack_recruit(&scout, &released, &factions, 0, false));
        assert!(!can_attack_recruit(
            &released, &messenger, &factions, 0, false
        ));
        messenger.mission = Some(crate::special::Mission::Messenger {
            recipient: [1; 16],
            delivery: crate::special::Delivery::Message("Hello".into()),
            seconds: 300,
            phase: crate::special::MessengerPhase::Outbound,
        });
        assert!(!can_attack_recruit(&scout, &messenger, &factions, 0, false));
    }

    #[test]
    fn goal_ranges_remain_finite_and_do_not_leak_across_dimensions() {
        assert!(near([0., 64., 0.], [4., 64., 0.], 4.));
        assert!(!near([0., 64., 0.], [4.1, 64., 0.], 4.));
        assert!(!near([0., 64., 0.], [0., 100., 0.], 32.));
        assert_eq!(
            distance_squared([0., 64., 0.], [3., 64., 0.]),
            FOLLOW_START_SQUARED
        );
        assert!(distance_squared([0., 64., 0.], [2.5, 64., 0.]) < FOLLOW_STOP_SQUARED);
    }

    #[test]
    fn idle_target_scans_are_staggered_across_recruits() {
        for now in 0..60 {
            let due = (0..60).filter(|&id| idle_target_scan_due(now, id)).count();
            assert_eq!(due, 3);
        }
        for id in [-1, 0, 3, 19, 20, 59] {
            let due: Vec<_> = (0..60)
                .filter(|&now| idle_target_scan_due(now, id))
                .collect();
            assert_eq!(due.len(), 3);
            assert_eq!((due[0] as i32 + id).rem_euclid(20), 0);
            assert!(due.windows(2).all(|pair| pair[1] - pair[0] == 20));
        }
    }

    #[test]
    fn engaged_target_scans_are_staggered_every_sixty_ticks() {
        for id in [0, 1, 20, 59, 60, -1] {
            let due: Vec<_> = (0..180)
                .filter(|&now| engaged_target_scan_due(now, id))
                .collect();
            assert_eq!(due.len(), 3);
            assert_eq!(due[1] - due[0], 60);
            assert_eq!(due[2] - due[1], 60);
        }
        assert!(engaged_target_scan_due(59, 1));
        assert!(!engaged_target_scan_due(19, 1));
        assert!(idle_target_scan_due(19, 1));
    }

    #[test]
    fn area_target_scan_draws_only_from_the_ten_closest_eligible_enemies() {
        assert_eq!(choose_nearby_target([], |_| panic!("empty draw")), None);
        assert_eq!(
            choose_nearby_target([(1, 100.), (2, 1.)], |bound| {
                assert_eq!(bound, 2);
                1
            }),
            Some(1)
        );
        for index in 0..10 {
            let candidates = (1..=15).rev().map(|id| (id, f64::from(id)));
            assert_eq!(
                choose_nearby_target(candidates, |bound| {
                    assert_eq!(bound, 10);
                    index
                }),
                Some(index + 1)
            );
        }
    }

    #[test]
    fn area_target_scan_inflates_the_entire_body_by_forty_blocks() {
        let (min, max) = target_search_bounds([9.5, 64., -5.5], [10.5, 66., -4.5]);
        assert_eq!(min, [-30.5, 24., -45.5]);
        assert_eq!(max, [50.5, 106., 35.5]);
    }

    #[test]
    fn invalid_retained_targets_clear_without_waiting_for_area_scan() {
        let mut cleared = 0;
        assert_eq!(
            validate_retained_target(Some(42), |id| id == 42, || cleared += 1),
            Some(42)
        );
        assert_eq!(cleared, 0);
        assert_eq!(
            validate_retained_target(Some(42), |_| false, || cleared += 1),
            None
        );
        assert_eq!(cleared, 1);
        assert_eq!(
            validate_retained_target(None, |_| panic!("no target to check"), || cleared += 1),
            None
        );
        assert_eq!(cleared, 1);
    }

    #[test]
    fn retained_targets_release_on_staggered_visibility_checks() {
        for id in [0, 3, 7, -1] {
            let mut checks = Vec::new();
            for now in 0..30 {
                let retained = retained_target_visible(now, id, || {
                    checks.push(now);
                    false
                });
                assert_eq!(retained, checks.last() != Some(&now));
            }
            assert_eq!(checks.len(), 3);
            assert_eq!((checks[0] as i32 + id).rem_euclid(10), 0);
            assert!(checks.windows(2).all(|pair| pair[1] - pair[0] == 10));
            assert!(retained_target_visible(checks[0], id, || true));
        }
    }

    #[test]
    fn follow_start_checks_are_ten_ticks_apart_and_leave_protect_unchanged() {
        for id in [0, 7, 12] {
            for selector_phase in [0, 1] {
                let checks: Vec<_> = (0..40)
                    .filter(|&now| {
                        now % 2 == selector_phase && follow_start_check_due(Order::Follow, now, id)
                    })
                    .collect();
                assert_eq!(checks.len(), 3);
                assert!(checks[0] >= 10);
                assert!(checks.windows(2).all(|pair| pair[1] - pair[0] == 10));
            }
        }
        assert!(follow_start_check_due(Order::Protect, 11, 7));
    }

    #[test]
    fn follow_retries_are_independent_and_reset_when_restarted() {
        let first = -101;
        let second = -102;
        assert!(follow_retry_due(first, 7, true));
        assert!(follow_retry_due(second, 9, true));
        assert!(!follow_retry_due(first, 10, false));
        assert!(!follow_retry_due(second, 10, false));
        assert!(follow_retry_due(first, 17, false));
        assert!(!follow_retry_due(second, 17, false));
        assert!(follow_retry_due(second, 19, false));
        clear_follow_retry(first);
        assert!(follow_retry_due(first, 20, true));
        assert!(!follow_retry_due(first, 27, false));
        assert!(follow_retry_due(first, 30, false));
        clear_follow_retry(first);
        clear_follow_retry(second);
    }

    #[test]
    fn protect_movement_uses_owner_distance_not_formation_slot() {
        let owner = [0., 64., 0.];
        assert!(!protect_needs_move([9., 64., 0.], owner, false));
        assert!(!protect_needs_move([10., 64., 0.], owner, false));
        assert!(protect_needs_move([10.01, 64., 0.], owner, false));
        assert!(!protect_needs_move([6., 72., 0.], owner, false));
        assert!(protect_needs_move([6., 73., 0.], owner, false));
        assert!(!protect_needs_move([20., 64., 0.], owner, true));
        assert!(protect_needs_move([20.01, 64., 0.], owner, true));
    }

    #[test]
    fn protect_path_retries_are_relative_to_goal_start() {
        let id = -103;
        assert!(protect_path_due(id, 9, true, true));
        assert!(!protect_path_due(id, 10, false, true));
        assert!(!protect_path_due(id, 18, false, true));
        assert!(!protect_path_due(id, 19, false, false));
        assert!(protect_path_due(id, 19, false, true));
        clear_follow_retry(id);
        assert!(protect_path_due(id, 21, true, true));
        assert!(!protect_path_due(id, 30, false, true));
        assert!(protect_path_due(id, 31, false, true));
        clear_follow_retry(id);
    }

    #[test]
    fn melee_yields_to_active_move_orders_until_arrival() {
        let mut recruit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(combat_allowed(&recruit, false));
        recruit.move_to([20, 64, 0]);
        assert!(!combat_allowed(&recruit, false));
        assert!(combat_allowed(&recruit, true));
        assert!(!recruit.finish_move([10., 64., 0.]));
        assert!(!combat_allowed(&recruit, false));
        assert!(recruit.finish_move([20., 64., 0.]));
        assert!(combat_allowed(&recruit, false));
    }

    #[test]
    fn crossbow_combat_respects_active_move_destination_and_target_range() {
        let mut recruit = Recruit::new(Class::Crossbowman, [0., 64., 0.]);
        assert!(ranged_move_attack_allowed(&recruit, [20., 64.2, 0.], 40.));
        recruit.move_to([0, 64, 0]);
        // Squared block distance 14 is allowed, 16 is not.
        assert!(ranged_move_attack_allowed(&recruit, [3., 65.5, 2.], 31.99));
        assert!(!ranged_move_attack_allowed(&recruit, [4., 64.2, 0.], 10.));
        assert!(!ranged_move_attack_allowed(&recruit, [0., 64.2, 0.], 32.));
        assert!(recruit.finish_move([0., 64., 0.]));
        assert!(ranged_move_attack_allowed(&recruit, [20., 64.2, 0.], 40.));
    }

    #[test]
    fn bowman_combat_respects_active_move_destination_and_target_range() {
        let mut bowman = Recruit::new(Class::Bowman, [0., 64., 0.]);
        assert!(ranged_move_attack_allowed(&bowman, [20., 64.2, 0.], 40.));
        bowman.move_to([0, 64, 0]);
        // Squared block distance 150 is allowed, 153 is not.
        assert!(ranged_move_attack_allowed(&bowman, [10., 65.2, 7.], 17.8));
        assert!(!ranged_move_attack_allowed(&bowman, [10., 66.2, 7.], 10.));
        assert!(!ranged_move_attack_allowed(&bowman, [0., 64.2, 0.], 17.9));
        assert!(bowman.finish_move([0., 64., 0.]));
        assert!(ranged_move_attack_allowed(&bowman, [20., 64.2, 0.], 40.));
    }

    #[test]
    fn hold_retries_count_only_ticks_away_from_the_post() {
        let id = -6401;
        assert!(!hold_retry_due(id, goal_phase::START, true));
        assert!(hold_retry_due(id, goal_phase::TICK, true));
        for _ in 0..4 {
            assert!(!hold_retry_due(id, goal_phase::TICK, true));
        }
        for _ in 0..20 {
            assert!(!hold_retry_due(id, goal_phase::TICK, false));
        }
        for _ in 0..5 {
            assert!(!hold_retry_due(id, goal_phase::TICK, true));
        }
        assert!(hold_retry_due(id, goal_phase::TICK, true));
        assert!(!hold_retry_due(id, goal_phase::START, false));
        assert!(hold_retry_due(id, goal_phase::TICK, true));
        clear_hold_retry(id);
    }

    #[test]
    fn hold_orders_correct_small_displacements_and_bound_melee_pursuit() {
        let home = [0., 64., 0.];
        let mut soldier = Recruit::new(Class::Recruit, home);
        for order in [Order::Hold, Order::HoldHere] {
            soldier.order = order;
            // RecruitHoldPosGoal.java:38–46 uses a squared 0.3 threshold.
            assert!(at_order_anchor(&soldier, [0.5, 64., 0.]));
            assert!(!at_order_anchor(&soldier, [0.6, 64., 0.]));
            // RecruitMeleeAttackGoal.java:134–143 uses a strict squared 400 leash.
            assert!(within_melee_post(&soldier, [19.99, 64., 0.]));
            assert!(!within_melee_post(&soldier, [20., 64., 0.]));
            assert!(!within_melee_post(&soldier, [0., 84., 0.]));
        }
        soldier.order = Order::Follow;
        assert!(within_melee_post(&soldier, [21., 64., 0.]));
        soldier.order = Order::Return;
        assert!(at_order_anchor(&soldier, [1., 64., 0.]));
    }

    #[test]
    fn wandering_yields_to_distant_living_targets() {
        let current = [0., 64., 0.];
        assert!(wander_target_allowed(current, None));
        assert!(wander_target_allowed(current, Some([10., 73., 10.])));
        assert!(!wander_target_allowed(current, Some([10., 74., 10.])));
        assert!(!wander_target_allowed(current, Some([18., 64., 0.])));
    }

    #[test]
    fn wandering_starts_at_current_position_and_keeps_its_own_leash_and_cadence() {
        let home = [100.5, 64.0, 100.5];
        let mut memory = WanderMemory::new(home, 20);
        let seed = memory.next_seed(123, 20).unwrap();
        let first =
            wander_destination(home, home, seed, false, |_| Some(0.), |_| None, |_| true).unwrap();
        assert!(near(first, home, PATROL_DISTANCE));
        assert!((220..270).contains(&memory.next_move));
        assert!(memory.next_seed(123, 219).is_none());

        let outside = [121.5, 64.0, 100.5];
        let due = memory.next_move;
        let seed = memory.next_seed(123, due).unwrap();
        assert_eq!(
            wander_destination(home, outside, seed, false, |_| Some(0.), |_| None, |_| true),
            Some(home)
        );
        let edge = [119.5, 64.0, 100.5];
        for _ in 0..50 {
            let due = memory.next_move;
            let seed = memory.next_seed(123, due).unwrap();
            let next =
                wander_destination(home, edge, seed, false, |_| Some(0.), |_| None, |_| true)
                    .unwrap();
            assert!(near(next, home, PATROL_DISTANCE));
        }
    }

    #[test]
    fn wandering_rejects_unsafe_destinations_and_tries_a_step() {
        // RecruitWanderGoal.java:101–110 chooses land positions and may return null.
        let home = [0.5, 64., 0.5];
        let next = wander_destination(
            home,
            home,
            123,
            false,
            |pos| (pos.y == 65).then_some(0.),
            |_| None,
            |_| true,
        )
        .unwrap();
        assert_eq!(next[1], 65.);
        assert!(near(next, home, PATROL_DISTANCE));
        assert_eq!(
            wander_destination(home, home, 123, false, |_| None, |_| Some(0.), |_| true),
            None
        );

        let feet = Pos { x: 1, y: 64, z: 2 };
        assert!(standable(feet, |below| below.y == 63, |_| true));
        assert!(!standable(feet, |_| false, |_| true));
        assert!(!standable(feet, |_| true, |cell| cell.y != 64));
        assert!(!standable(feet, |_| true, |cell| cell.y != 65));
    }

    #[test]
    fn water_wandering_expands_leash_and_search_and_prefers_dry_land() {
        // RecruitWanderGoal.java:101–109: water uses 32/16 search, a 150
        // block restriction and DefaultRandomPos only if LandRandomPos fails.
        let home = [0.5, 64., 0.5];
        let current = [60.5, 64., 0.5];
        let distant_land = |pos: Pos| {
            ((pos.x - 60).abs().max(pos.z.abs()) > 10 && (pos.y - 64).abs() > 1).then_some(0.)
        };
        let target = (0..100)
            .find_map(|seed| {
                wander_destination(home, current, seed, true, distant_land, |_| None, |_| true)
            })
            .unwrap();
        assert!(near(target, home, WATER_PATROL_DISTANCE));
        assert!((target[0] - current[0]).abs() <= 32.);
        assert!((target[2] - current[2]).abs() <= 32.);
        assert!((target[1] - current[1]).abs() <= 16.);
        assert!(!near(target, home, PATROL_DISTANCE));
        assert_eq!(
            wander_destination(
                home,
                current,
                123,
                false,
                distant_land,
                |_| Some(0.),
                |_| true
            ),
            None
        );
        assert!(
            wander_destination(
                home,
                current,
                123,
                true,
                |_| Some(0.),
                |_| { panic!("fallback must not run when dry land is accepted") },
                |_| true
            )
            .is_some()
        );
        assert!(
            wander_destination(home, current, 123, true, |_| None, |_| Some(0.), |_| true)
                .is_some()
        );
        assert_eq!(
            wander_destination(
                home,
                [151.5, 64., 0.5],
                123,
                true,
                |_| None,
                |_| Some(0.),
                |_| true
            ),
            None
        );
    }

    #[test]
    fn wander_tries_reachable_lower_scores_then_water() {
        let home = [0.5, 64., 0.5];
        let target = wander_destination(
            home,
            home,
            123,
            false,
            |pos| Some(pos.y as f32),
            |_| None,
            |point| point[1] == 63.,
        );
        assert_eq!(target.map(|point| point[1]), Some(63.));

        let target = wander_destination(
            home,
            home,
            123,
            true,
            |pos| (pos.y == 64).then_some(0.),
            |pos| (pos.y == 65).then_some(0.),
            |point| point[1] == 65.,
        );
        assert_eq!(target.map(|point| point[1]), Some(65.));
    }

    #[test]
    fn wandering_selects_the_highest_native_preference() {
        let home = [0.5, 64., 0.5];
        let target = wander_destination(
            home,
            home,
            123,
            false,
            |p| Some(p.y as f32),
            |_| None,
            |_| true,
        );
        assert_eq!(target.map(|p| p[1]), Some(65.));
    }

    #[test]
    fn morale_effects_match_source_bands_and_amplifiers() {
        // AbstractRecruitEntity.java:1534-1560.
        assert_eq!(
            morale_effects(0),
            &[
                ("minecraft:weakness", 3),
                ("minecraft:slowness", 2),
                ("minecraft:nausea", 1)
            ]
        );
        assert_eq!(morale_effects(19), morale_effects(0));
        assert_eq!(
            morale_effects(20),
            &[("minecraft:weakness", 1), ("minecraft:slowness", 1)]
        );
        assert_eq!(morale_effects(39), morale_effects(20));
        assert!(morale_effects(40).is_empty());
        assert!(morale_effects(89).is_empty());
        assert_eq!(
            morale_effects(90),
            &[("minecraft:strength", 0), ("minecraft:resistance", 0)]
        );
        assert_eq!(morale_effects(100), morale_effects(90));
    }

    #[test]
    fn melee_cooldowns_depend_on_the_weapon_used_for_the_swing() {
        for (weapon, interval) in [
            (None, 12),
            (Some("minecraft:iron_sword"), 20),
            (Some("minecraft:stone_axe"), 32),
            (Some("minecraft:iron_axe"), 29),
            (Some("minecraft:diamond_axe"), 27),
            (Some("minecraft:trident"), 25),
            (Some("minecraft:mace"), 40),
        ] {
            assert_eq!(melee_attack_interval(default_melee_speed(weapon)), interval);
        }
    }

    #[test]
    fn melee_components_apply_main_hand_modifiers_in_native_order() {
        let raw = fastnbt::to_bytes(&serde_json::json!({
            "value": [
                {"type":"minecraft:attack_damage","amount":3.5,"operation":"add_value","slot":"mainhand"},
                {"type":"minecraft:attack_damage","amount":0.5,"operation":"add_multiplied_base","slot":"hand"},
                {"type":"minecraft:attack_damage","amount":0.5,"operation":"add_multiplied_total"},
                {"type":"minecraft:attack_damage","amount":70.0,"operation":"add_value","slot":"offhand"},
                {"type":"minecraft:attack_speed","amount":-3.0,"operation":"add_value","slot":"any"}
            ]
        }))
        .unwrap();
        let attrs: ItemAttributes = fastnbt::from_bytes(&raw).unwrap();
        let damage = main_hand_attribute(&attrs.value, "attack_damage", 0.5, 2048., 0.);
        assert!((damage - 9.).abs() < f64::EPSILON);
        let speed = main_hand_attribute(&attrs.value, "attack_speed", 4., 1024., 0.);
        assert_eq!(melee_attack_interval(speed), 27);
        assert_eq!(melee_attack_interval(0.), 6);
    }

    #[test]
    fn stock_carrier_fallback_weapon_damage_is_positive_and_tied_to_morale() {
        for class in crate::model::CLASSES {
            let mut soldier = Recruit::new(class, [0.0, 64.0, 0.0]);
            let (normal, _) = melee_damage_and_cooldown(&soldier);
            assert!(normal > 0.0 && normal.is_finite());
            soldier.morale = 10;
            assert!(melee_damage_and_cooldown(&soldier).0 < normal);
            soldier.level = 20;
            assert!(melee_damage_and_cooldown(&soldier).0 > 0.0);
        }
    }

    #[test]
    fn class_knockback_resistance_keeps_its_base_when_leveling() {
        for (class, base) in [
            (Class::Recruit, 0.1),
            (Class::Shieldman, 0.2),
            (Class::Bowman, 0.05),
            (Class::Crossbowman, 0.05),
            (Class::Horseman, 0.05),
            (Class::Nomad, 0.05),
            (Class::Messenger, 0.1),
            (Class::Scout, 0.1),
            (Class::PatrolLeader, 0.1),
            (Class::Captain, 0.1),
            (Class::Noble, 0.1),
            (Class::SiegeEngineer, 0.1),
        ] {
            let mut recruit = Recruit::new(class, [0.; 3]);
            assert!((level_knockback_resistance(&recruit) - base).abs() < 0.00001);
            recruit.level = 2;
            assert!((level_knockback_resistance(&recruit) - base - 0.0012).abs() < 0.00001);
            recruit.level = 20;
            assert!((level_knockback_resistance(&recruit) - base - 0.012).abs() < 0.00001);
        }
    }

    #[test]
    fn melee_level_damage_stops_increasing_after_level_eleven() {
        // AbstractRecruitEntity.java:891–903,1433–1443.
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.morale = 60;
        recruit.level = 2;
        assert!((melee_damage_and_cooldown(&recruit).0 - 3.53).abs() < 0.00001);
        recruit.level = 11;
        let maximum = melee_damage_and_cooldown(&recruit).0;
        assert!((maximum - 3.8).abs() < 0.00001);
        recruit.level = 20;
        assert_eq!(melee_damage_and_cooldown(&recruit).0, maximum);
    }

    #[test]
    fn broken_weapon_and_ranged_weapon_do_not_grant_phantom_melee_damage() {
        // AbstractRecruitEntity.java:1420-1430 delegates to native melee and
        // damages the actual main-hand item; RecruitEntity.java:49 sets base 0.5.
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.morale = 60;
        assert_eq!(melee_damage_and_cooldown(&recruit).0, 3.5);
        recruit.equipment[0] = None;
        assert_eq!(melee_damage_and_cooldown(&recruit).0, 0.5);
        let mut bowman = Recruit::new(Class::Bowman, [0.; 3]);
        bowman.morale = 60;
        assert_eq!(melee_damage_and_cooldown(&bowman).0, 0.5);
        let mut crossbowman = Recruit::new(Class::Crossbowman, [0.; 3]);
        crossbowman.morale = 60;
        assert_eq!(melee_damage_and_cooldown(&crossbowman).0, 1.5);
    }

    #[test]
    fn face_rotation_waits_for_navigation_and_expires_after_forty_idle_ticks() {
        let mut rotation = FaceRotation {
            yaw: -135.0,
            remaining: 40,
        };
        for _ in 0..50 {
            assert!(rotation.tick(true).is_none());
        }
        for _ in 0..40 {
            let change = rotation.tick(false).expect("idle facing tick");
            assert_eq!(change.mask, SET_YAW | SET_HEAD_YAW | SET_BODY_YAW);
            for yaw in [change.yaw, change.head_yaw, change.body_yaw] {
                assert!((yaw + 135.0).abs() < 0.001);
            }
        }
        assert!(rotation.tick(false).is_none());
    }

    #[test]
    fn squad_formation_offsets_are_stable_and_within_a_fixed_ring() {
        let home = [123.5, 72.0, -560.5];
        for id in 0..255u8 {
            let mut uuid = [0u8; 16];
            uuid[0] = id;
            uuid[14] = id.wrapping_mul(13);
            let target = formation_position(home, uuid, Some([7; 16]));
            assert_eq!(target, formation_position(home, uuid, Some([7; 16])));
            assert!(near(home, target, 9.));
            assert_eq!(target[1], home[1]);
        }
    }
}

#[cfg(test)]
mod cavalry_tests {
    use super::*;

    #[test]
    fn desert_cavalry_rolls_the_source_mount_odds() {
        assert_eq!(
            cavalry_mount_kind(Class::Horseman, true, |bound| {
                assert_eq!(bound, 2);
                Some(0)
            }),
            "minecraft:camel"
        );
        assert_eq!(
            cavalry_mount_kind(Class::Nomad, true, |bound| {
                assert_eq!(bound, 3);
                Some(2)
            }),
            "minecraft:horse"
        );
        assert_eq!(
            cavalry_mount_kind(Class::Nomad, false, |_| panic!("no desert roll")),
            "minecraft:horse"
        );
    }

    #[test]
    fn mounted_paths_use_release_geometry() {
        assert_eq!(
            cavalry_exit([-7.5, 65., 2.], [-3.5, 65., 2.]),
            [6., 65., 2.]
        );
        assert_eq!(nomad_circle([0., 64., 0.], [10., 68., 0.]), [10., 68., 20.]);
    }
}
