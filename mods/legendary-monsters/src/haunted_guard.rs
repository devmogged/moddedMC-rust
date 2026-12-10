//! Source-pinned 2.2.4 Collapsed Kingdom Haunted Guard encounter.
//!
//! The original 50-health possessed armor has three texture/loot variants and
//! two independent attacks: a 20-tick straight-line strike after a dash, and
//! a two-hit 90-tick combo. Every attack frame and the selected variant are
//! persisted on the mob, not on a process-local static map. The original
//! custom sweep visuals, shield cooldown and 60-tick death animation require
//! generic host and rights-cleared client assets.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityBody, EntityChange, SET_MOTION,
    },
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};

pub const ID: &str = "legendary_monsters:haunted_guard";
const TARGET: u64 = 0x4c4d_8101;
const ATTACK: u64 = 0x4c4d_8102;
const CHASE: u64 = 0x4c4d_8103;
const IDLE: u64 = 0x4c4d_8104;
const PERSIST: u64 = 0x4c4d_8105;
const WATCH: u64 = 0x4c4d_8106;
const WAKE: u64 = 0x4c4d_8107;
const SLEEP_IDLE: u64 = 0x4c4d_8108;

const FOLLOW: f64 = 18.0;
const REACH: f64 = 4.0;
const STRAIGHT_MODE: u8 = 2;
const COMBO_MODE: u8 = 3;
const STRAIGHT_DURATION: u8 = 53;
const COMBO_DURATION: u8 = 90;
const STRAIGHT_SNAPSHOT: u8 = 13;
const STRAIGHT_DASH: u8 = 17;
const STRAIGHT_HIT: u8 = 20;
const COMBO_FIRST_DASH: u8 = 21;
const COMBO_FIRST_HIT: u8 = 24;
const COMBO_SECOND_DASH: u8 = 49;
const COMBO_SECOND_HIT: u8 = 52;
const STRAIGHT_LOOK_UNTIL: u8 = 15;
const COMBO_LOOK_UNTIL: u8 = 55;
const ATTACK_DAMAGE: f32 = 14.0;
const START_CHANCE_NUM: u64 = 16;
const START_CHANCE_DEN: u64 = 35;
const WAKE_RANGE: f64 = 10.0;
const WAKE_DURATION: u8 = 15;
const SLEEPING: u8 = 1;
const AWAKENING: u8 = 2;
const MAGIC: [u8; 5] = *b"LMHG\x03";
const SOURCE_TEMPLATE_DATA: &str = "legendary_monsters:haunted_guard_structure_source";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Combat {
    mode: u8,
    frame: u8,
    variant: u8,
    cooldown: u8,
    initialized: bool,
    snapshot_valid: bool,
    sleep_state: u8,
    wake_frame: u8,
    // The source snapshots the target at frame 13 of straight mode. Saving
    // the position prevents a reload from redirecting an already-telegraphed
    // dash to an unrelated entity with the same recycled numeric ID.
    snapshot: [f64; 3],
}

impl Default for Combat {
    fn default() -> Self {
        Self {
            mode: 0,
            frame: 0,
            variant: 0,
            cooldown: 20,
            initialized: false,
            snapshot_valid: false,
            sleep_state: 0,
            wake_frame: 0,
            snapshot: [0.0; 3],
        }
    }
}

impl Combat {
    fn encode(self) -> [u8; 37] {
        // Use f64, not f32: near Minecraft's 30,000,000 block border the old
        // f32 snapshot loses whole blocks and can dash into the wrong target.
        let mut out = [0; 37];
        out[..5].copy_from_slice(&MAGIC);
        out[5] = self.mode;
        out[6] = self.frame;
        out[7] = self.variant;
        out[8] = self.cooldown;
        out[9] = u8::from(self.initialized);
        out[10] = u8::from(self.snapshot_valid);
        for (i, n) in self.snapshot.iter().enumerate() {
            out[11 + i * 8..19 + i * 8].copy_from_slice(&n.to_le_bytes());
        }
        out[35] = self.sleep_state;
        out[36] = self.wake_frame;
        out
    }

    fn decode(bytes: &[u8]) -> Self {
        let v3 = bytes.len() == 37 && bytes[..5] == MAGIC;
        let v2 = bytes.len() == 35 && bytes[..5] == *b"LMHG\x02";
        let v1 = bytes.len() == 23 && bytes[..5] == *b"LMHG\x01";
        if !v3 && !v2 && !v1 {
            return Self::default();
        }
        let mode = bytes[5];
        let frame = bytes[6];
        let max = match mode {
            0 => 0,
            STRAIGHT_MODE => STRAIGHT_DURATION,
            COMBO_MODE => COMBO_DURATION,
            _ => return Self::default(),
        };
        if frame > max || bytes[7] > 2 || bytes[8] > 20 || bytes[9] > 1 || bytes[10] > 1 {
            return Self::default();
        }
        let mut snapshot = [0.0f64; 3];
        for (i, n) in snapshot.iter_mut().enumerate() {
            *n = if v3 || v2 {
                f64::from_le_bytes(bytes[11 + i * 8..19 + i * 8].try_into().unwrap_or_default())
            } else {
                f64::from(f32::from_le_bytes(
                    bytes[11 + i * 4..15 + i * 4].try_into().unwrap_or_default(),
                ))
            };
            if !n.is_finite() || n.abs() > 30_000_000.0 {
                return Self::default();
            }
        }
        let sleep_state = if v3 { bytes[35] } else { 0 };
        let wake_frame = if v3 { bytes[36] } else { 0 };
        if sleep_state > AWAKENING
            || wake_frame > WAKE_DURATION
            || (sleep_state != AWAKENING && wake_frame != 0)
        {
            return Self::default();
        }
        Self {
            mode,
            frame,
            variant: bytes[7],
            cooldown: bytes[8],
            initialized: bytes[9] != 0,
            snapshot_valid: bytes[10] != 0,
            snapshot,
            sleep_state,
            wake_frame,
        }
    }

    fn init(self, seed: u64) -> Self {
        if self.initialized {
            self
        } else {
            Self {
                variant: (mix(seed) % 3) as u8,
                initialized: true,
                ..self
            }
        }
    }

    fn start(&mut self, mode: u8) {
        if self.mode == 0 && self.sleep_state == 0 && matches!(mode, STRAIGHT_MODE | COMBO_MODE) {
            self.mode = mode;
            self.frame = 1;
            // Every straight attack must acquire its *own* target snapshot at
            // frame 13. A previous animation's location can be stale after
            // chunk reload or target replacement and must not drive a dash.
            self.snapshot_valid = false;
            self.snapshot = [0.0; 3];
        }
    }

    fn begin_waking(&mut self) -> bool {
        if self.sleep_state != SLEEPING {
            return false;
        }
        self.sleep_state = AWAKENING;
        self.wake_frame = 0;
        self.mode = 0;
        self.frame = 0;
        true
    }

    fn advance_waking(&mut self) -> bool {
        if self.sleep_state != AWAKENING {
            return false;
        }
        self.wake_frame = self.wake_frame.saturating_add(1);
        if self.wake_frame >= WAKE_DURATION {
            self.wake_frame = 0;
            self.sleep_state = 0;
            return true;
        }
        false
    }

    fn tick(&mut self) -> GuardFrames {
        if self.cooldown > 0 {
            self.cooldown -= 1;
        }
        if self.mode == 0 {
            return GuardFrames::default();
        }
        let event = GuardFrames {
            snapshot: self.mode == STRAIGHT_MODE && self.frame == STRAIGHT_SNAPSHOT,
            dash: (self.mode == STRAIGHT_MODE && self.frame == STRAIGHT_DASH)
                || (self.mode == COMBO_MODE
                    && matches!(self.frame, COMBO_FIRST_DASH | COMBO_SECOND_DASH)),
            strike: (self.mode == STRAIGHT_MODE && self.frame == STRAIGHT_HIT)
                || (self.mode == COMBO_MODE
                    && matches!(self.frame, COMBO_FIRST_HIT | COMBO_SECOND_HIT)),
            straight: self.mode == STRAIGHT_MODE,
        };
        let max = if self.mode == STRAIGHT_MODE {
            STRAIGHT_DURATION
        } else {
            COMBO_DURATION
        };
        if self.frame >= max {
            self.frame = 0;
            self.mode = 0;
        } else {
            self.frame += 1;
        }
        event
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GuardFrames {
    snapshot: bool,
    dash: bool,
    strike: bool,
    straight: bool,
}

pub(crate) fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Both source goals independently roll `<16` out of 35 in priority order.
/// The straight-line goal is first; the combo is considered only if it
/// declines. This is not one uniform 50/50 choice between the two modes.
fn choose_attack(seed: u64) -> Option<u8> {
    if mix(seed) % START_CHANCE_DEN < START_CHANCE_NUM {
        Some(STRAIGHT_MODE)
    } else if mix(seed ^ 0xdb4f_0b91_75ae_2165) % START_CHANCE_DEN < START_CHANCE_NUM {
        Some(COMBO_MODE)
    } else {
        None
    }
}

fn should_track_target(mode: u8, frame: u8) -> bool {
    match mode {
        STRAIGHT_MODE => frame < STRAIGHT_LOOK_UNTIL,
        COMBO_MODE => frame < COMBO_LOOK_UNTIL,
        _ => false,
    }
}

fn state(mob: Entity<'_>) -> Combat {
    let saved = MOBS
        .get()
        .and_then(|mobs| mobs.state(mob))
        .map_or_else(Combat::default, |value| Combat::decode(&value));
    if saved.initialized {
        return saved;
    }
    let Some(nbt) = mob.data(SOURCE_TEMPLATE_DATA) else {
        return saved;
    };
    let Some((variant, sleeping)) = template_fields(&nbt) else {
        return saved;
    };
    let mut restored = saved;
    if let Some(variant) = variant {
        restored.variant = variant;
        restored.initialized = true;
    }
    if let Some(sleeping) = sleeping {
        restored.sleep_state = if sleeping { SLEEPING } else { 0 };
        restored.wake_frame = 0;
    }
    restored
}

fn save(mob: Entity<'_>, next: Combat) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &next.encode());
    }
}

/// `HauntedGuardEntity.readAdditionalSaveData` consumes `texture` and
/// `is_Sleep` from the original structure NBT. Keep both fields validated,
/// including the sleep flag, to reconstruct the released priority-zero
/// IAttackGoal's state-4 -> state-5 -> idle awakening transition.
fn template_fields(nbt: &[u8]) -> Option<(Option<u8>, Option<bool>)> {
    let fields: HashMap<String, Value> = fastnbt::from_bytes(nbt).ok()?;
    if let Some(Value::String(id)) = fields.get("id")
        && id != ID
    {
        return None;
    }
    let variant = fields.get("texture").and_then(|value| match value {
        Value::Int(value) if (0..=2).contains(value) => Some(*value as u8),
        Value::Byte(value) if (0..=2).contains(value) => Some(*value as u8),
        _ => None,
    });
    let sleeping = fields.get("is_Sleep").and_then(|value| match value {
        Value::Byte(0) => Some(false),
        Value::Byte(1) => Some(true),
        _ => None,
    });
    Some((variant, sleeping))
}

pub(crate) fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    let Some((variant, sleep)) = template_fields(nbt) else {
        return;
    };
    if variant.is_some() || sleep.is_some() {
        let mut restored = state(mob);
        if let Some(variant) = variant {
            restored.variant = variant;
            restored.initialized = true;
        }
        if let Some(sleeping) = sleep {
            restored.sleep_state = if sleeping { SLEEPING } else { 0 };
            restored.wake_frame = 0;
        }
        save(mob, restored);
    }
    if sleep.is_some() {
        // Preserve the original source flag for future structure saves and
        // the terminal state-4 sleep goal. The independently verified Java
        // IAttackGoal changes state 4 -> 5 when a target is within ten blocks,
        // then ends after fifteen ticks and returns to state zero.
        let mut source = HashMap::from([
            ("id".to_owned(), Value::String(ID.to_owned())),
            (
                "is_Sleep".to_owned(),
                Value::Byte(if sleep == Some(true) { 1 } else { 0 }),
            ),
        ]);
        // Missing texture stays missing so source finalizeSpawn can randomly
        // select a texture instead of silently forcing variant zero.
        if let Some(variant) = variant {
            source.insert("texture".to_owned(), Value::Int(i32::from(variant)));
        }
        if let Ok(bytes) = fastnbt::to_bytes(&source) {
            mob.set_data(SOURCE_TEMPLATE_DATA, &bytes);
        }
    }
}

pub fn damage_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:arrow" | "minecraft:trident" | "minecraft:fall"
    )
}

pub fn owns_goal(key: u64) -> bool {
    matches!(
        key,
        TARGET | ATTACK | CHASE | IDLE | PERSIST | WATCH | WAKE | SLEEP_IDLE
    )
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

pub(crate) fn candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(crate::fractured::allies)
    {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        return MOBS
            .get()?
            .game_mode(entity)
            .filter(|mode| *mode == 0 || *mode == 2)
            .map(|_| (1, view.position));
    }
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" => Some((2, view.position)),
        "snow_golem" => Some((4, view.position)),
        _ => None,
    }
}

pub(crate) fn retaliatory_target(entity: Entity<'_>) -> Option<[f64; 3]> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(crate::fractured::allies)
    {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0
        && !MOBS
            .get()?
            .game_mode(entity)
            .is_some_and(|mode| mode == 0 || mode == 2)
    {
        return None;
    }
    Some(view.position)
}

/// The released Haunted Guard and Haunted Knight AreaAttack queries every
/// nearby living entity and then applies only its team/alliance filter. It
/// does not reuse target selector eligibility: creative and spectator players
/// still occupy a sweep slot even though their hurt call is rejected by vanilla.
pub(crate) fn area_attack_target(entity: Entity<'_>) -> Option<[f64; 3]> {
    let view = entity.view()?;
    let allied = MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(crate::fractured::allies);
    if !area_attackable(
        entity.flags() & ENTITY_ALIVE != 0,
        view.kind & ENTITY_LIVING != 0,
        allied,
    ) {
        return None;
    }
    Some(view.position)
}

fn area_attackable(alive: bool, living: bool, allied: bool) -> bool {
    alive && living && !allied
}

fn source_priority(
    candidate_priority: Option<u8>,
    retaliating: bool,
    current: bool,
    in_follow_range: bool,
) -> Option<(u8, u8)> {
    match candidate_priority {
        Some(1) if in_follow_range => Some((1, 0)), // NearestAttackableTargetGoal<Player>, priority 1.
        Some(1) if retaliating => Some((2, 0)), // HurtByTargetGoal, priority 2, outside player range.
        Some(1) => None,
        Some(_) if retaliating => Some((2, 0)), // HurtByTargetGoal precedes Iron Golem at priority 2.
        Some(priority) if in_follow_range => Some((priority, 1)),
        Some(_) => None,
        None if retaliating || current => Some((2, 0)),
        None => None,
    }
}

fn challenger_preempts(current_priority: u8, challenger_priority: u8) -> bool {
    challenger_priority < current_priority
}

pub(crate) fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(ai), Some(view)) = (ENTITIES.get(), MOB_AI.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let follow_squared = FOLLOW * FOLLOW;
    let retaliator = ai
        .last_hurt_by(mob)
        .map(|(id, _)| id)
        .filter(|id| *id != mob.id());
    let old = ai.target(mob);
    let mut choices = Vec::<(u8, u8, f64, i32)>::new();
    let nearby = entities.entities_matching(
        world,
        from.map(|n| n - FOLLOW),
        from.map(|n| n + FOLLOW),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    for id in nearby {
        let is_recent = retaliator == Some(id);
        if let Some(choice) = entities
            .with_entity(world, id, |entity| {
                let (candidate_priority, at) = candidate(entity)?;
                let distance = dist2(from, at);
                let (priority, order) = source_priority(
                    Some(candidate_priority),
                    is_recent,
                    false,
                    distance <= follow_squared,
                )?;
                Some((priority, order, distance, id))
            })
            .flatten()
        {
            choices.push(choice);
        }
    }
    if let Some(id) = retaliator.filter(|id| !choices.iter().any(|choice| choice.3 == *id))
        && let Some(choice) = entities
            .with_entity(world, id, |entity| {
                let candidate = candidate(entity);
                let at = candidate
                    .map(|(_, at)| at)
                    .or_else(|| retaliatory_target(entity))?;
                let distance = dist2(from, at);
                let (priority, order) = source_priority(
                    candidate.map(|(priority, _)| priority),
                    true,
                    false,
                    distance <= follow_squared,
                )?;
                Some((priority, order, distance, id))
            })
            .flatten()
    {
        choices.push(choice);
    }
    let current = old.and_then(|id| {
        entities
            .with_entity(world, id, |entity| {
                let candidate = candidate(entity);
                let at = candidate
                    .map(|(_, at)| at)
                    .or_else(|| retaliatory_target(entity))?;
                let distance = dist2(from, at);
                let (priority, order) = source_priority(
                    candidate.map(|(priority, _)| priority),
                    retaliator == Some(id),
                    true,
                    distance <= follow_squared,
                )?;
                Some((priority, order, distance, id))
            })
            .flatten()
    });
    let best = choices.into_iter().min_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.total_cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    let selected = match (current, best) {
        (Some(current), Some(challenger)) if challenger_preempts(current.0, challenger.0) => {
            Some(challenger.3)
        }
        (Some(current), _) => Some(current.3),
        (None, Some(best)) => Some(best.3),
        (None, None) => None,
    };
    if ai.target(mob) != selected {
        ai.set_target(world, mob, selected);
    }
}

pub(crate) fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    ENTITIES.get()?.with_entity(world, id, |entity| {
        retaliatory_target(entity).map(|pos| (id, pos))
    })?
}

/// Source AreaAttack: all nonallied living targets inside a 180° frontal arc,
/// horizontal 3-block radius and 3-block vertical reach. No transient ID is
/// saved; targets are re-queried each hit frame and deduplicated.
fn in_combo_sweep(from: [f64; 3], to: [f64; 3], yaw: f32, half_width: f64) -> bool {
    if to[1] < from[1] - 3.0
        || to[1] > from[1] + 3.0
        || dist2(from, to) > (3.0 + half_width).powi(2)
    {
        return false;
    }
    let dx = to[0] - from[0];
    let dz = to[2] - from[2];
    let len = (dx * dx + dz * dz).sqrt();
    if len > 3.0 {
        return false;
    }
    let radians = f64::from(yaw).to_radians();
    dx * -radians.sin() + dz * radians.cos() >= -1e-9
}

fn straight_attack_bounds(body: EntityBody, yaw: f32) -> ([f64; 3], [f64; 3]) {
    // StraightLineAreaAttack(-0.5, 3, 3.25, ...): shrink the mob AABB by
    // half a block, inflate vertically by three, then extend it 3.25 blocks
    // along getYRot() exactly as the released AABB.expandTowards call does.
    let mut min = body.min;
    let mut max = body.max;
    min[0] += 0.5;
    max[0] -= 0.5;
    min[1] -= 3.0;
    max[1] += 3.0;
    min[2] += 0.5;
    max[2] -= 0.5;
    let radians = (f64::from(yaw) + 90.0).to_radians();
    let dx = 3.25 * radians.cos();
    let dz = 3.25 * radians.sin();
    if dx < 0.0 {
        min[0] += dx;
    } else {
        max[0] += dx;
    }
    if dz < 0.0 {
        min[2] += dz;
    } else {
        max[2] += dz;
    }
    (min, max)
}

fn aabb_intersects(min: [f64; 3], max: [f64; 3], other: EntityBody) -> bool {
    (0..3).all(|axis| {
        min[axis] <= max[axis] && other.min[axis] <= max[axis] && other.max[axis] >= min[axis]
    })
}

fn slash(world: World<'_>, mob: Entity<'_>, straight: bool) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let straight_bounds = if straight {
        let Some(body) = mob.body() else {
            return;
        };
        Some(straight_attack_bounds(body, view.yaw))
    } else {
        None
    };
    let low = [from[0] - 5.0, from[1] - 3.0, from[2] - 5.0];
    let high = [from[0] + 5.0, from[1] + 3.0, from[2] + 5.0];
    let mut victims = entities.entities_matching(
        world,
        low,
        high,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    victims.sort_unstable();
    victims.dedup();
    for id in victims {
        if entities
            .with_entity(world, id, |entity| {
                let Some(to) = area_attack_target(entity) else {
                    return false;
                };
                if straight {
                    entity.body().is_some_and(|body| {
                        straight_bounds.is_some_and(|(min, max)| aabb_intersects(min, max, body))
                    })
                } else {
                    let half_width = entity
                        .body()
                        .map_or(0.0, |body| (body.max[0] - body.min[0]) / 2.0);
                    in_combo_sweep(from, to, view.body_yaw, half_width)
                }
            })
            .unwrap_or(false)
        {
            ai.attack(world, mob, id, ATTACK_DAMAGE);
        }
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = target(world, mob);
    let reach = enemy
        .zip(mob.view())
        .is_some_and(|((_, at), from)| dist2(at, from.position) < REACH * REACH);
    match phase {
        goal_phase::CAN_START => {
            if current.sleep_state != 0 {
                return false;
            }
            if current.mode != 0 {
                return true;
            }
            if !reach || current.cooldown > 0 {
                return false;
            }
            choose_attack(moddedmc_api::tick_count() ^ (mob.id() as u64).rotate_left(5)).is_some()
        }
        goal_phase::CONTINUE => current.mode != 0 && current.sleep_state == 0,
        goal_phase::START => {
            if current.mode == 0 {
                let seed = mix(moddedmc_api::tick_count() ^ mob.id() as u64);
                let mut next = current.init(seed);
                next.start(
                    choose_attack(moddedmc_api::tick_count() ^ (mob.id() as u64).rotate_left(5))
                        .unwrap_or(STRAIGHT_MODE),
                );
                save(mob, next);
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut next = current;
            // Original IAttackGoal rotates toward the target until the
            // attack's specified look tick, then freezes heading for the
            // telegraphed corridor or follow-up sweep. The goal constructors
            // pass 15 for straight and 55 for combo.
            if should_track_target(current.mode, current.frame)
                && let Some((_, at)) = enemy
            {
                ai.look_at(mob, at);
            }
            let frame = next.tick();
            if frame.snapshot
                && let Some((_, at)) = enemy
            {
                next.snapshot = at;
                next.snapshot_valid = true;
            }
            if frame.dash
                && let Some(from) = mob.view()
            {
                if frame.straight && !next.snapshot_valid {
                    save(mob, next);
                    return false;
                }
                let at = if frame.straight {
                    next.snapshot
                } else {
                    enemy.map_or(from.position, |(_, at)| at)
                };
                let delta = [at[0] - from.position[0], at[2] - from.position[2]];
                let distance = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
                if distance > 0.05 {
                    mob.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: [
                            delta[0] / distance * 0.45,
                            from.motion[1],
                            delta[1] / distance * 0.45,
                        ],
                        ..EntityChange::default()
                    });
                }
            }
            if frame.strike {
                slash(world, mob, frame.straight);
                if let (Some(view), Some(effects)) = (mob.view(), EFFECTS.get()) {
                    effects.play_sound(
                        world,
                        view.position,
                        "minecraft:entity.player.attack.sweep",
                        moddedmc_api::effects::SOUND_NEUTRAL,
                        1.0,
                        0.8,
                    );
                }
            }
            if next != current {
                save(mob, next);
            }
            false
        }
        goal_phase::STOP => false,
        _ => false,
    }
}

fn approach(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let nearby = target(world, mob)
        .zip(mob.view())
        .filter(|((_, at), view)| {
            let state = state(mob);
            state.mode == 0 && state.sleep_state == 0 && dist2(*at, view.position) >= REACH * REACH
        });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => nearby.is_some(),
        goal_phase::START | goal_phase::TICK => {
            if let Some(((id, at), _)) = nearby
                && (phase == goal_phase::START || !ai.navigating(mob))
                && id != mob.id()
            {
                ai.walk_to(mob, at, 3.0);
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

pub(crate) fn watch_player(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let entities = ENTITIES.get()?;
    let origin = mob.view()?.position;
    let mut nearby = entities
        .entities_matching(
            world,
            origin.map(|v| v - 3.0),
            origin.map(|v| v + 3.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |entity| {
                let view = entity.view()?;
                (entity.flags() & ENTITY_ALIVE != 0
                    && view.kind & ENTITY_PLAYER != 0
                    && dist2(origin, view.position) <= 9.0)
                    .then_some((id, view.position))
            })?
        })
        .collect::<Vec<_>>();
    nearby.sort_by(|a, b| {
        dist2(origin, a.1)
            .total_cmp(&dist2(origin, b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    nearby.into_iter().next().map(|(_, at)| at)
}

fn wander(phase: u32, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    if state(mob).sleep_state != 0 {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            ai.target(mob).is_none()
                && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(160)
        }
        goal_phase::CONTINUE => ai.target(mob).is_none() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(view) = mob.view() {
                let seed = mix(moddedmc_api::tick_count() ^ mob.id() as u64);
                ai.walk_to(
                    mob,
                    [
                        view.position[0] + (seed.rotate_left(7) % 17) as f64 - 8.0,
                        view.position[1],
                        view.position[2] + (seed.rotate_left(23) % 17) as f64 - 8.0,
                    ],
                    3.0,
                );
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

/// `IStateGoal` registers at priority one with state 4: no movement/look/jump.
/// `IAttackGoal` registers at priority zero, takes over when target is within
/// strictly ten blocks, enters state 5 for fifteen ticks, then returns to 0.
fn wake(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let current = state(mob);
    let has_nearby_enemy = target(world, mob)
        .zip(mob.view())
        .is_some_and(|((_, enemy), own)| dist2(own.position, enemy) < WAKE_RANGE * WAKE_RANGE);
    match phase {
        goal_phase::CAN_START => current.sleep_state == SLEEPING && has_nearby_enemy,
        goal_phase::CONTINUE => {
            current.sleep_state == AWAKENING && current.wake_frame < WAKE_DURATION
        }
        goal_phase::START => {
            let mut next = current;
            if next.begin_waking() {
                save(mob, next);
            }
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            false
        }
        goal_phase::TICK => {
            if current.sleep_state == AWAKENING {
                if let Some(ai) = MOB_AI.get() {
                    ai.stop(mob);
                    if let Some((_, enemy)) = target(world, mob) {
                        ai.look_at(mob, enemy);
                    }
                }
                let mut next = current;
                next.advance_waking();
                save(mob, next);
            }
            false
        }
        goal_phase::STOP => {
            if current.sleep_state == AWAKENING {
                let mut next = current;
                next.sleep_state = 0;
                next.wake_frame = 0;
                save(mob, next);
            }
            false
        }
        _ => false,
    }
}

fn sleep_idle(phase: u32, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => state(mob).sleep_state == SLEEPING,
        goal_phase::START | goal_phase::TICK => {
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            if let Some(view) = mob.view() {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0, view.motion[1], 0.0],
                    ..EntityChange::default()
                });
            }
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
                let before = state(mob);
                let mut after = before.init(moddedmc_api::tick_count() ^ mob.id() as u64);
                if after.mode == 0 {
                    after.cooldown = after.cooldown.saturating_sub(1);
                }
                if after != before {
                    save(mob, after);
                }
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        CHASE => approach(phase, world, mob),
        IDLE => wander(phase, mob),
        WAKE => wake(phase, world, mob),
        SLEEP_IDLE => sleep_idle(phase, mob),
        WATCH => {
            let idle = state(mob).sleep_state == 0
                && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none());
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => {
                    idle && watch_player(world, mob).is_some()
                }
                goal_phase::TICK if idle => {
                    if let (Some(ai), Some(at)) = (MOB_AI.get(), watch_player(world, mob)) {
                        ai.look_at(mob, at);
                    }
                    false
                }
                _ => false,
            }
        }
        PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

/// The Java death handler draws a new randomized bound on every iteration,
/// not once. Preserve that unusual distribution rather than choosing a fixed
/// count from a simplified uniform range.
fn variant_bonus(variant: u8, seed: u64) -> (&'static str, u8) {
    let (name, min, upper) = match variant {
        1 => ("minecraft:gold_ingot", 0, 6),
        2 => ("minecraft:diamond", -1, 2),
        _ => ("minecraft:iron_ingot", 1, 5),
    };
    let mut count = 0;
    let mut index = 0;
    loop {
        let random = mix(seed ^ (index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let bound = min + (random % (upper - min) as u64) as i32;
        if index > bound {
            break;
        }
        count += 1;
        index += 1;
    }
    (name, count)
}

fn death(world: World<'_>, mob: Entity<'_>) {
    let Some(position) = mob.view().map(|view| view.position) else {
        return;
    };
    let Some(stacks) = moddedmc_api::stacks::require().ok() else {
        return;
    };
    let (name, count) = variant_bonus(
        state(mob).variant,
        moddedmc_api::tick_count() ^ mob.id() as u64,
    );
    for i in 0..count {
        let item = Value::Compound(HashMap::from([
            ("id".to_owned(), Value::String(name.to_owned())),
            ("count".to_owned(), Value::Int(1)),
        ]));
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let spread = i as f64 * 0.04;
            stacks.spawn(
                world,
                position,
                [spread - 0.12, 0.15, 0.12 - spread],
                &bytes,
            );
        }
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: ID,
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 50.0),
                ("minecraft:knockback_resistance", 0.7),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 10.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 1.3),
                ("minecraft:attack_damage", 11.0),
            ],
        },
    )?;
    mobs.on_death(registry, ID, death)?;
    if let Ok(structures) = moddedmc_api::mobs::require_structure_mobs() {
        structures.on_load(registry, ID, crate::encounters::structure_init)?;
    }
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (WAKE, 0, goal_control::MOVE | goal_control::LOOK),
        (SLEEP_IDLE, 1, goal_control::MOVE | goal_control::LOOK),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (CHASE, 2, goal_control::MOVE),
        (IDLE, 3, goal_control::MOVE),
        (WATCH, 2, goal_control::LOOK),
        (PERSIST, 0, 0),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knight_sweep_uses_living_team_filter_not_target_selector_game_mode() {
        // Creative/spectator eligibility belongs to target selection. The
        // original area sweep still includes any living non-ally; vanilla
        // damage then rejects invulnerable players without freeing the slot.
        assert!(area_attackable(true, true, false));
        assert!(!area_attackable(false, true, false));
        assert!(!area_attackable(true, false, false));
        assert!(!area_attackable(true, true, true));
    }

    #[test]
    fn guard_and_knight_target_priority_matches_released_goal_selector() {
        assert_eq!(source_priority(Some(1), false, false, true), Some((1, 0)));
        assert_eq!(source_priority(Some(1), true, false, true), Some((1, 0)));
        assert_eq!(source_priority(Some(1), true, false, false), Some((2, 0)));
        assert_eq!(source_priority(Some(2), true, false, false), Some((2, 0)));
        assert_eq!(source_priority(Some(2), false, false, true), Some((2, 1)));
        assert_eq!(source_priority(Some(4), false, false, true), Some((4, 1)));
        assert_eq!(source_priority(Some(4), true, false, false), Some((2, 0)));
        assert_eq!(source_priority(None, true, false, false), Some((2, 0)));
        assert_eq!(source_priority(None, false, true, false), Some((2, 0)));
        assert_eq!(source_priority(Some(2), false, false, false), None);
        assert!(challenger_preempts(4, 2));
        assert!(challenger_preempts(2, 1));
        assert!(!challenger_preempts(2, 2));
        assert!(!challenger_preempts(1, 2));
    }

    #[test]
    fn source_attack_frames_and_interrupted_restart_never_duplicate_hits() {
        for (mode, duration, expected_dash, expected_hit) in [
            (STRAIGHT_MODE, STRAIGHT_DURATION, vec![17], vec![20]),
            (COMBO_MODE, COMBO_DURATION, vec![21, 49], vec![24, 52]),
        ] {
            let mut attack = Combat::default().init(42);
            attack.start(mode);
            let mut dash = vec![];
            let mut hit = vec![];
            for frame in 1..=duration {
                let event = attack.tick();
                if event.dash {
                    dash.push(frame);
                }
                if event.strike {
                    hit.push(frame);
                }
                if frame == 19 {
                    attack = Combat::decode(&attack.encode());
                }
            }
            assert_eq!(dash, expected_dash);
            assert_eq!(hit, expected_hit);
            assert_eq!(attack.mode, 0);
            assert_eq!(attack.frame, 0);
        }
    }

    #[test]
    fn saved_variant_snapshot_and_timing_fail_closed_when_corrupt() {
        let mut state = Combat::default().init(2424);
        state.start(STRAIGHT_MODE);
        state.snapshot = [1025.5, 108.0, -11.75];
        state.snapshot_valid = true;
        assert_eq!(Combat::decode(&state.encode()), state);
        let mut corrupt = state.encode();
        corrupt[11..19].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(Combat::decode(&corrupt), Combat::default());
        let mut invalid = state.encode();
        invalid[6] = 90;
        assert_eq!(Combat::decode(&invalid), Combat::default());
        assert_eq!(Combat::decode(b"LMHG\x01"), Combat::default());
    }

    #[test]
    fn a_subsequent_attack_cannot_reuse_previous_persisted_target_position() {
        let mut first = Combat::default().init(17);
        first.start(STRAIGHT_MODE);
        first.snapshot = [400.0, 69.0, 500.0];
        first.snapshot_valid = true;
        first.mode = 0;
        first.frame = 0;
        let mut loaded = Combat::decode(&first.encode());
        loaded.start(STRAIGHT_MODE);
        assert!(!loaded.snapshot_valid);
        assert_eq!(loaded.snapshot, [0.0; 3]);
        assert_eq!(loaded.mode, STRAIGHT_MODE);
        assert_eq!(loaded.frame, 1);
    }

    #[test]
    fn world_border_snapshot_preserves_double_precision_and_migrates_old_saves() {
        let mut state = Combat::default().init(72);
        state.start(STRAIGHT_MODE);
        state.snapshot = [29_999_997.123_456, 127.01, -29_999_990.654_321];
        state.snapshot_valid = true;
        assert_eq!(state.encode().len(), 37);
        assert_eq!(Combat::decode(&state.encode()), state);
        let mut legacy = [0u8; 23];
        legacy[..5].copy_from_slice(b"LMHG\x01");
        legacy[5..11].copy_from_slice(&[STRAIGHT_MODE, 17, 2, 3, 1, 1]);
        for (i, value) in [100.5f32, 79.25, -50.75].iter().enumerate() {
            legacy[11 + i * 4..15 + i * 4].copy_from_slice(&value.to_le_bytes());
        }
        let migrated = Combat::decode(&legacy);
        assert_eq!(migrated.snapshot, [100.5, 79.25, -50.75]);
        assert_eq!(migrated.encode()[..5], MAGIC);
        assert_eq!(migrated.frame, 17);
        let mut v2 = [0u8; 35];
        v2[..5].copy_from_slice(b"LMHG\x02");
        v2[5..11].copy_from_slice(&[STRAIGHT_MODE, 19, 1, 0, 1, 1]);
        for (i, value) in [29_999_991.123_456_f64, 75.5_f64, -29_999_991.987_654_f64]
            .iter()
            .enumerate()
        {
            v2[11 + i * 8..19 + i * 8].copy_from_slice(&value.to_le_bytes());
        }
        let migrated_v2 = Combat::decode(&v2);
        assert_eq!(migrated_v2.snapshot[0], 29_999_991.123_456);
        assert_eq!(migrated_v2.snapshot[2], -29_999_991.987_654);
        assert_eq!(migrated_v2.encode()[..5], MAGIC);
        assert_eq!(migrated_v2.sleep_state, 0);
    }

    #[test]
    fn original_collapsed_kingdom_structure_nbt_preserves_guard_variant_and_sleep_flag() {
        let raw = Value::Compound(HashMap::from([
            ("id".to_owned(), Value::String(ID.into())),
            ("texture".to_owned(), Value::Int(2)),
            ("is_Sleep".to_owned(), Value::Byte(1)),
        ]));
        let bytes = fastnbt::to_bytes(&raw).expect("named-root fixture");
        assert_eq!(template_fields(&bytes), Some((Some(2), Some(true))));
        let bad = Value::Compound(HashMap::from([
            (
                "id".to_owned(),
                Value::String("legendary_monsters:haunted_knight".into()),
            ),
            ("texture".to_owned(), Value::Int(2)),
        ]));
        assert_eq!(template_fields(&fastnbt::to_bytes(&bad).unwrap()), None);
        assert_eq!(template_fields(b"bad-nbt"), None);
    }

    #[test]
    fn pinned_state_four_wakes_at_ten_blocks_for_exactly_fifteen_ticks() {
        assert_eq!(WAKE_RANGE, 10.0);
        let mut actor = Combat {
            sleep_state: SLEEPING,
            ..Combat::default().init(42)
        };
        actor.start(STRAIGHT_MODE);
        assert_eq!(actor.mode, 0, "sleeping mob must not start combat");
        assert!(actor.begin_waking());
        assert_eq!(actor.sleep_state, AWAKENING);
        for tick in 1..=WAKE_DURATION {
            // Crash/reload between ticks must not reset the wake animation or
            // start an attack while state 5 is still running.
            if tick == 7 {
                actor = Combat::decode(&actor.encode());
                assert_eq!(actor.wake_frame, 6);
                assert_eq!(actor.sleep_state, AWAKENING);
            }
            assert_eq!(actor.advance_waking(), tick == WAKE_DURATION);
            if tick != WAKE_DURATION {
                assert_eq!(actor.sleep_state, AWAKENING);
            }
        }
        assert_eq!(actor.sleep_state, 0);
        assert_eq!(actor.wake_frame, 0);
        assert!(!actor.begin_waking());
        actor.start(STRAIGHT_MODE);
        assert_eq!(actor.mode, STRAIGHT_MODE);
    }

    #[test]
    fn source_look_control_freezes_at_exact_goal_parameters() {
        assert!(should_track_target(STRAIGHT_MODE, 14));
        assert!(!should_track_target(STRAIGHT_MODE, 15));
        assert!(should_track_target(COMBO_MODE, 54));
        assert!(!should_track_target(COMBO_MODE, 55));
        assert!(!should_track_target(0, 0));
    }

    #[test]
    fn sweep_and_variant_death_rewards_match_original_bounds() {
        assert!(in_combo_sweep([0.0; 3], [0.0, 1.0, 2.5], 0.3, 0.3));
        assert!(in_combo_sweep([0.0; 3], [0.0, -2.0, 2.0], 0.3, 0.3));
        assert!(!in_combo_sweep([0.0; 3], [0.0, -3.1, 2.5], 0.3, 0.3));
        assert!(!in_combo_sweep([0.0; 3], [0.0, 1.0, -2.5], 0.3, 0.3));
        assert!(in_combo_sweep([0.0; 3], [2.8, 0.0, 0.0], -90.0, 0.3));
        assert!(!in_combo_sweep([0.0; 3], [3.1, 0.0, 0.0], 0.3, 0.3));
        let body = EntityBody {
            min: [-0.5, 0.0, -0.5],
            max: [0.5, 3.0, 0.5],
            input: [0.0; 3],
        };
        let (min, max) = straight_attack_bounds(body, 0.0);
        assert_eq!(min, [0.0, -3.0, 0.0]);
        assert!((max[2] - 3.25).abs() < 1e-9);
        let in_front = EntityBody {
            min: [0.0, 0.0, 2.0],
            max: [0.5, 2.0, 2.5],
            input: [0.0; 3],
        };
        let behind = EntityBody {
            min: [0.0, 0.0, -1.5],
            max: [0.5, 2.0, -1.0],
            input: [0.0; 3],
        };
        let lateral = EntityBody {
            min: [0.1, 0.0, 2.0],
            max: [0.6, 2.0, 2.5],
            input: [0.0; 3],
        };
        assert!(aabb_intersects(min, max, in_front));
        assert!(!aabb_intersects(min, max, behind));
        assert!(!aabb_intersects(min, max, lateral));
        for seed in 0..200 {
            let (iron, a) = variant_bonus(0, seed);
            let (gold, b) = variant_bonus(1, seed);
            let (diamond, c) = variant_bonus(2, seed);
            assert_eq!(iron, "minecraft:iron_ingot");
            assert_eq!(gold, "minecraft:gold_ingot");
            assert_eq!(diamond, "minecraft:diamond");
            assert!((2..=5).contains(&a));
            assert!(b <= 7);
            assert!(c <= 3);
        }
        for immune in ["minecraft:arrow", "minecraft:trident", "minecraft:fall"] {
            assert!(!damage_allowed(immune));
        }
        assert!(damage_allowed("minecraft:generic"));
    }

    #[test]
    fn original_independent_attack_goal_probabilities_are_not_fifty_fifty() {
        let mut straight = 0;
        let mut combo = 0;
        let mut idle = 0;
        for seed in 0..3500 {
            match choose_attack(seed) {
                Some(STRAIGHT_MODE) => straight += 1,
                Some(COMBO_MODE) => combo += 1,
                None => idle += 1,
                _ => unreachable!(),
            }
        }
        // Source nominal: 45.7% straight; (1 - 0.457) * 0.457 = 24.8% combo;
        // 29.5% no immediate attack. Avoid frozen exact RNG-seed expectations.
        assert!((1450..=1750).contains(&straight), "straight={straight}");
        assert!((700..=1000).contains(&combo), "combo={combo}");
        assert!((850..=1200).contains(&idle), "idle={idle}");
    }
}
