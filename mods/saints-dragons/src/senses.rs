//! Transient hearing, scent, target memory and falling-owner rescue.
use crate::{ENTITIES, MOB_AI, MOBS, abilities, ai, flight, hunger, hunt, roost, taming};
use moddedmc_api::{
    abi::{GAME_EVENT_SOURCE_SILENT, GAME_EVENT_SOURCE_SNEAKING, GAME_EVENT_SOURCE_SPECTATOR},
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_PLAYER, Entity, EntityBody, EntityChange, SET_MOTION, SET_ON_GROUND,
    },
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

pub const INVESTIGATE: u64 = 210;
pub const RESCUE: u64 = 211;

#[derive(Clone, Copy)]
struct Track {
    source: Option<[u8; 16]>,
    at: [f64; 3],
    kind: Option<Sound>,
    observed: u64,
    expires: u64,
    confidence: f64,
    hostile: bool,
    assess_until: u64,
}

// DragonTargetTrack is independent of the investigation destination. A fresh
// sound can extend identity memory without restarting the ongoing search.
const TARGET_TRACK_TICKS: u64 = 240;
const LAST_SEEN_TICKS: u64 = 120;
const RECENT_SIGHT_TICKS: u64 = 8;

#[derive(Clone, Copy)]
struct TargetTrack {
    evidence: Track,
    search_until: Option<u64>,
    disengaged: bool,
}

impl TargetTrack {
    fn new(mut evidence: Track) -> Self {
        evidence.expires = evidence.observed + TARGET_TRACK_TICKS;
        Self {
            search_until: Some(evidence.expires),
            evidence,
            disengaged: false,
        }
    }

    fn active(self, now: u64) -> bool {
        now < self.evidence.expires
    }

    fn searchable(self, now: u64) -> bool {
        self.active(now) && !self.disengaged && self.search_until.is_some_and(|end| now < end)
    }

    fn mark_visible(&mut self, at: [f64; 3], now: u64) {
        self.evidence.at = at;
        self.evidence.observed = now;
        self.evidence.expires = now + TARGET_TRACK_TICKS;
        self.evidence.kind = None;
        self.evidence.confidence = 1.0;
        self.search_until = None;
        self.disengaged = false;
    }

    fn mark_lost(&mut self, now: u64) {
        if self.search_until.is_none() {
            let end = now + TARGET_TRACK_TICKS;
            self.search_until = Some(end);
            self.evidence.expires = self.evidence.expires.max(end);
        }
    }

    fn observe(&mut self, evidence: Track) {
        if self.evidence.source != evidence.source || evidence.observed <= self.evidence.observed {
            return;
        }
        self.evidence.at = evidence.at;
        self.evidence.observed = evidence.observed;
        self.evidence.confidence = (self.evidence.confidence * 0.65).max(evidence.confidence);
        if self.evidence.kind.is_some() {
            self.evidence.kind = evidence.kind;
        }
        self.evidence.expires = self
            .evidence
            .expires
            .max(evidence.observed + TARGET_TRACK_TICKS);
        if self.disengaged {
            self.search_until = Some(evidence.observed + TARGET_TRACK_TICKS);
            self.disengaged = false;
        }
    }
}

#[derive(Clone, Copy)]
struct Attention {
    source: Option<[u8; 16]>,
    at: [f64; 3],
    expires: u64,
    score: f64,
}

#[derive(Clone, Copy)]
struct Investigation {
    observed: u64,
    origin: [f64; 3],
    direction: f64,
    aerial: bool,
    arrived: Option<u64>,
}

#[derive(Clone, Copy, Default)]
struct Contact {
    checked: u64,
    seen: u64,
    at: [f64; 3],
    awareness: f64,
    clear: bool,
    recognized: bool,
}

#[derive(Clone, Copy)]
struct ProjectileDebug {
    previous: [f64; 3],
    observed: [f64; 3],
    predicted: [f64; 3],
    origin: [f64; 3],
    confidence: f64,
    tick: u64,
}

impl ProjectileDebug {
    fn snapshot(self) -> serde_json::Value {
        serde_json::json!({
            "previous":self.previous,"observed":self.observed,"predicted":self.predicted,
            "origin":self.origin,"confidence":self.confidence,
            "uncertainty":4.0 + (1.0 - self.confidence) * 10.0
        })
    }
}

#[derive(Clone, Copy)]
struct Vision {
    range: f64,
    near: f64,
    broad: bool,
}

impl Vision {
    fn for_species(name: &str) -> Self {
        let (range, near, broad) = match name {
            "cindervane" => (56.0, 10.0, true),
            "raevyx" => (84.0, 12.0, true),
            "ignivorus" => (128.0, 18.0, true),
            "volitans" => (64.0, 12.0, true),
            "varasuchus" | "atroxiia" => (48.0, 8.0, false),
            "sylvestria" => (48.0, 6.0, false),
            "stegonaut" => (24.0, 6.0, false),
            "nulljaw" => (16.0, 4.0, false),
            _ => (32.0, 6.0, false),
        };
        Self { range, near, broad }
    }

    fn contains(
        self,
        origin: [f64; 3],
        forward: [f64; 3],
        point: [f64; 3],
        retained: bool,
    ) -> bool {
        let delta = flight::offset(point, origin);
        let distance = flight::length_squared(delta).sqrt();
        if distance > self.range {
            return false;
        }
        if distance < 1e-6 {
            return true;
        }
        let end = self.near / (self.near + self.range);
        let blend = ((self.near / (self.near + distance) - end) / (1.0 - end)).clamp(0.0, 1.0);
        let (far_h, near_v, far_v) = if self.broad {
            (50.0, 85.0, 55.0)
        } else {
            (45.0, 80.0, 45.0)
        };
        let margin = if retained { 12.0 } else { 0.0 };
        let h = (far_h + (110.0 - far_h) * blend + margin).min(150.0);
        let v = (far_v + (near_v - far_v) * blend + margin).min(89.0);
        let horizontal = forward[0].hypot(forward[2]);
        let right = if horizontal < 1e-3 {
            [1.0, 0.0, 0.0]
        } else {
            [forward[2] / horizontal, 0.0, -forward[0] / horizontal]
        };
        let up = [
            forward[1] * right[2],
            forward[2] * right[0] - forward[0] * right[2],
            -forward[1] * right[0],
        ];
        let (x, y, z) = (dot(delta, right), dot(delta, up), dot(delta, forward));
        x.atan2(z).to_degrees().abs() <= h && y.atan2(x.hypot(z)).to_degrees().abs() <= v
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

pub(crate) fn sylvestria_creative_visible(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
) -> bool {
    let (Some(origin), Some(direction), Some(point)) = (eye(mob), forward(mob), eye(player)) else {
        return false;
    };
    Vision::for_species("sylvestria").contains(origin, direction, point, false)
        && ray_clear(world, mob, origin, point)
}

fn forward(mob: Entity<'_>) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let (sy, cy) = f64::from(v.head_yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(v.pitch).to_radians().sin_cos();
    Some([-sy * cp, -sp, cy * cp])
}

#[derive(Default)]
struct ProjectilePressure {
    started: Option<u64>,
    last: Option<u64>,
    impacts: u32,
    recent: std::collections::VecDeque<([u8; 16], u64)>,
}

impl ProjectilePressure {
    // DragonAwarenessMemory.java:113-148: deduplication survives a pressure-window reset.
    fn record(&mut self, id: Option<[u8; 16]>, now: u64) -> bool {
        if let Some(id) = id {
            self.recent.retain(|(_, at)| now.saturating_sub(*at) <= 60);
            if self.recent.iter().any(|(other, _)| *other == id) {
                return false;
            }
            self.recent.push_back((id, now));
            if self.recent.len() > 8 {
                self.recent.pop_front();
            }
        } else if self.last.is_some_and(|at| now.saturating_sub(at) <= 3) {
            return false;
        }
        if self.started.is_none_or(|at| now.saturating_sub(at) > 60) {
            self.started = Some(now);
            self.impacts = 0;
        }
        self.last = Some(now);
        self.impacts = self.impacts.saturating_add(1);
        self.impacts >= 2
    }
}

#[derive(Clone, Copy)]
struct GroundTarget {
    id: i32,
    priority: u8,
    committed_until: u64,
}

// DragonPursuitSafety.LOST_TARGET_LIMIT_TICKS, not a positional observation.
// A defense event can precede the first clear DragonVision sample.
const LOST_TARGET_LIMIT_TICKS: u64 = 20 * 12;

#[derive(Clone, Copy)]
struct UnseenDefense {
    source: [u8; 16],
    priority: u8,
    expires: u64,
}

#[derive(Default)]
struct Memory {
    cursor: u64,
    seen: u64,
    heard: Option<(u64, u64, f64)>,
    heard_target: Option<([u8; 16], u64, u64, f64)>,
    last_sight: Option<([u8; 16], u64)>,
    target_track: Option<TargetTrack>,
    mounted_target: Option<([u8; 16], i32)>,
    track: Option<Track>,
    investigation: Option<Investigation>,
    searched: Vec<([f64; 3], u64, u64)>,
    disturbance: f64,
    last_disturbance: Option<u64>,
    scent_next: u64,
    owner_hurt: Option<OwnerEvent>,
    owner_attack: Option<OwnerEvent>,
    ground_target: Option<GroundTarget>,
    unseen_defense: Option<UnseenDefense>,
    rescue: Option<[u8; 16]>,
    intercept: Option<([f64; 3], u64)>,
    familiarity: HashMap<[u8; 16], (u64, u8, u64)>,
    anonymous_attention: HashMap<Sound, u64>,
    attention: Option<Attention>,
    projectile_observation: Option<(Option<[u8; 16]>, [f64; 3], u64)>,
    projectile_debug: Option<ProjectileDebug>,
    stego_projectile: Option<([u8; 16], u64, [f64; 3], f64)>,
    accepted_hit: Option<AcceptedHit>,
    cindervane: crate::combat::encounters::Encounters,
    contacts: HashMap<[u8; 16], Contact>,
    scan_offset: usize,
    projectiles: HashMap<[u8; 16], u64>,
    pressure: HashMap<[u8; 16], ProjectilePressure>,
    projectile_threat: Option<([u8; 16], u64)>,
}

impl Memory {
    fn can_intercept(&self, owner: [u8; 16], mounted: bool) -> bool {
        !mounted && self.rescue == Some(owner)
    }

    fn take_mount_flight(&mut self) -> bool {
        let investigating = self.investigation.take().is_some_and(|s| s.aerial);
        self.clear_rescue() || investigating
    }

    fn clear_rescue(&mut self) -> bool {
        self.intercept = None;
        self.rescue.take().is_some()
    }

    fn decay_disturbance(&mut self, resting: bool) {
        self.disturbance = (self.disturbance - if resting { 0.05 } else { 0.20 }).max(0.0);
    }

    fn disturb(&mut self, now: u64, amount: f64) -> bool {
        if amount <= 0.0
            || self
                .last_disturbance
                .is_some_and(|at| now.saturating_sub(at) < 10)
        {
            return false;
        }
        self.last_disturbance = Some(now);
        self.disturbance = (self.disturbance + amount).min(100.0);
        self.disturbance >= 40.0
    }

    fn pending_defense(&mut self, now: u64, fresh: Option<UnseenDefense>) -> Option<UnseenDefense> {
        self.unseen_defense = self.unseen_defense.filter(|old| now < old.expires);
        if let Some(new) = fresh
            && self
                .unseen_defense
                .is_none_or(|old| new.priority <= old.priority)
        {
            self.unseen_defense = Some(new);
        }
        self.unseen_defense
    }

    fn clear_combat(&mut self) {
        self.cindervane = Default::default();
        self.clear_pursuit();
    }

    fn clear_pursuit(&mut self) {
        self.mounted_target = None;
        self.ground_target = None;
        self.unseen_defense = None;
        self.last_sight = None;
        self.target_track = None;
        self.heard_target = None;
        self.track = None;
        self.investigation = None;
        self.projectile_threat = None;
        self.contacts.clear();
    }

    fn observe_target(&mut self, evidence: Track, visible: bool) {
        if let Some(old) = self.target_track
            && old.evidence.source != evidence.source
        {
            self.forget_target(old.evidence.source);
        }
        let track = self
            .target_track
            .get_or_insert_with(|| TargetTrack::new(evidence));
        if visible {
            track.mark_visible(evidence.at, evidence.observed);
            self.last_sight = evidence.source.map(|uuid| (uuid, evidence.observed));
            self.track = None;
            self.investigation = None;
        } else {
            track.observe(evidence);
        }
    }

    fn forget_target(&mut self, source: Option<[u8; 16]>) {
        self.target_track = None;
        self.last_sight = None;
        self.heard_target = None;
        if self.track.is_some_and(|t| t.source == source) {
            self.track = None;
            self.investigation = None;
        }
    }

    fn lose_target(&mut self, now: u64) {
        if let Some(track) = self.target_track.as_mut() {
            track.mark_lost(now);
            if track.search_until.is_some_and(|end| now >= end) {
                track.disengaged = true;
            }
        }
    }

    fn finish_search(&mut self, evidence: Track) {
        if let Some(target) = self.target_track.as_mut()
            && target.evidence.source == evidence.source
            && target.evidence.observed <= evidence.observed
        {
            target.disengaged = true;
        }
        self.track = None;
    }

    /// DragonInvestigation.remember: preserve coalesced destinations and give
    /// stronger observations a 20-tick grace period.
    fn remember_track(&mut self, candidate: Track) {
        if let Some(old) = self
            .track
            .as_mut()
            .filter(|t| t.expires > candidate.observed)
        {
            let age = candidate.observed.saturating_sub(old.observed);
            if candidate.observed < old.observed {
                return;
            }
            if old.kind == Some(Sound::Projectile)
                && candidate.kind == old.kind
                && projectile_coalesces(
                    old.source,
                    old.at,
                    old.observed,
                    candidate.source,
                    candidate.at,
                    candidate.observed,
                )
            {
                old.expires = candidate.expires;
                return;
            }
            let old_priority = old.kind.map_or(7, Sound::investigation_priority);
            let priority = candidate.kind.map_or(7, Sound::investigation_priority);
            let projectile_redirect = old.kind.is_none()
                && candidate.kind == Some(Sound::Projectile)
                && candidate.confidence >= 0.65;
            let replace = projectile_redirect
                || if age == 0 {
                    priority > old_priority
                        || (priority == old_priority && candidate.confidence > old.confidence)
                } else {
                    !(old_priority > priority && age < 20)
                        && (priority > old_priority
                            || candidate.confidence >= old.confidence
                            || age >= 20)
                };
            if !replace {
                return;
            }
        }
        self.track = Some(candidate);
    }

    fn projectile_pressure(&mut self, source: [u8; 16], id: Option<[u8; 16]>, now: u64) {
        self.pressure
            .retain(|_, record| record.last.is_some_and(|at| now.saturating_sub(at) <= 60));
        if self.pressure.len() >= 24
            && !self.pressure.contains_key(&source)
            && let Some(oldest) = self
                .pressure
                .iter()
                .min_by_key(|(_, record)| record.last)
                .map(|(key, _)| *key)
        {
            self.pressure.remove(&oldest);
        }
        if self.pressure.entry(source).or_default().record(id, now) {
            if self
                .projectile_threat
                .is_none_or(|(uuid, until)| uuid == source || now >= until)
            {
                self.projectile_threat = Some((source, now + 200));
            }
            self.familiarity(Some(source), now, false, true);
        }
    }

    fn familiarity(
        &mut self,
        source: Option<[u8; 16]>,
        now: u64,
        passive: bool,
        threatening: bool,
    ) -> f64 {
        self.familiarity
            .retain(|_, (seen, _, _)| now.saturating_sub(*seen) < 2400);
        let Some(uuid) = source else { return 1.0 };
        if !self.familiarity.contains_key(&uuid)
            && self.familiarity.len() >= 24
            && let Some(old) = self
                .familiarity
                .iter()
                .min_by_key(|(_, (seen, _, _))| *seen)
                .map(|(id, _)| *id)
        {
            self.familiarity.remove(&old);
        }
        let (seen, count, next) = self.familiarity.entry(uuid).or_insert((now, 0, 0));
        if now.saturating_sub(*seen) >= 600 {
            *count = count.saturating_sub(3);
        }
        *seen = now;
        if threatening {
            *count = 0;
            *next = 0;
        } else if passive {
            *count = count.saturating_add(1).min(12);
        }
        if !passive {
            return 1.0;
        }
        match *count {
            0..=1 => 1.0,
            2 => 0.65,
            3 => 0.35,
            _ => 0.12,
        }
    }

    fn remember_attention(
        &mut self,
        sound: Sound,
        source: Option<[u8; 16]>,
        at: [f64; 3],
        confidence: f64,
        threatening: bool,
        now: u64,
    ) {
        let (minimum, duration, priority) = sound.attention_profile();
        let passive = sound.passive() && !threatening;
        if passive {
            if let Some(uuid) = source {
                if let Some((_, count, next)) = self.familiarity.get_mut(&uuid) {
                    if now < *next {
                        return;
                    }
                    *next = now
                        + match *count {
                            0..=1 => 100,
                            2 => 200,
                            _ => 600,
                        };
                }
            } else {
                let next = self.anonymous_attention.entry(sound).or_default();
                if now < *next {
                    return;
                }
                *next = now + 80;
            }
        }
        if confidence < minimum {
            return;
        }
        let score = priority + confidence * 0.35 + if threatening { 0.25 } else { 0.0 };
        if let Some(old) = self.attention.filter(|a| now < a.expires) {
            let same = source.is_some() && source == old.source;
            if (same && sound.passive()) || (!same && score < old.score + 0.12) {
                return;
            }
        }
        self.attention = Some(Attention {
            source,
            at,
            expires: now + duration,
            score,
        });
    }
}

static MEMORIES: Mutex<Option<HashMap<i32, Memory>>> = Mutex::new(None);

fn debug_contacts(m: &Memory, now: u64) -> Vec<serde_json::Value> {
    m.contacts
        .values()
        .filter(|c| c.awareness > 0.0)
        .map(|c| {
            serde_json::json!({
                "position":c.at,"awareness":c.awareness,"recognized":c.recognized,
                "reason":if c.clear { "visible" } else { "not_visible" },
                "age":now.saturating_sub(c.seen)
            })
        })
        .collect()
}

pub fn debug_snapshot(id: i32) -> serde_json::Value {
    let lock = MEMORIES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(m) = lock.as_ref().and_then(|all| all.get(&id)) else {
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "track": m.track.map(|t| serde_json::json!({"position":t.at,"confidence":t.confidence,"hostile":t.hostile})),
        "attention": m.attention.map(|a| a.at),
        "disturbance": m.disturbance,
        "projectile": m.projectile_observation.map(|(_, p, _)| p),
        "projectileEvidence": m.projectile_debug.filter(|p| tick_count().saturating_sub(p.tick) <= 80).map(ProjectileDebug::snapshot),
        "intercept": m.intercept.map(|(p,_)| p),
        "markers": debug_contacts(m, tick_count()),
    })
}

fn memory<T>(id: i32, f: impl FnOnce(&mut Memory) -> T) -> T {
    let mut lock = MEMORIES.lock().unwrap_or_else(PoisonError::into_inner);
    f(lock.get_or_insert_default().entry(id).or_default())
}

/// DragonTargetingHelper.combatTarget: keep the outermost living mount even
/// through nonliving vehicles, without redirecting ordinary mob targets.
fn outermost_living_mount(
    player: i32,
    mut vehicle: Option<i32>,
    mut lookup: impl FnMut(i32) -> Option<(bool, Option<i32>)>,
) -> i32 {
    let mut target = player;
    if vehicle.is_none() {
        return target;
    }
    let mut visited = vec![player];
    while let Some(id) = vehicle {
        if visited.contains(&id) {
            break;
        }
        visited.push(id);
        let Some((living, parent)) = lookup(id) else {
            break;
        };
        if living {
            target = id;
        }
        vehicle = parent;
    }
    target
}

fn resolve_player_target(world: World<'_>, mob: Entity<'_>, player: i32) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let vehicle = entities.with_entity(world, player, |source| {
        (source.as_player().is_some() && abilities::enemy(world, mob, source))
            .then(|| source.vehicle())
    })??;
    let target = outermost_living_mount(player, vehicle, |id| {
        entities.with_entity(world, id, |mount| {
            (
                mount.flags() & ENTITY_ALIVE != 0
                    && mount
                        .view()
                        .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_LIVING != 0),
                mount.vehicle(),
            )
        })
    });
    entities
        .with_entity(world, target, |e| abilities::enemy(world, mob, e))?
        .then_some(target)
}

/// Store player identity independently of the native target, so mounting and
/// dismounting update the same combat binding instead of selecting a new foe.
pub(crate) fn set_combat_target(
    ai: &moddedmc_api::mob_ai::MobAi,
    world: World<'_>,
    mob: Entity<'_>,
    target: Option<i32>,
) -> bool {
    let remembered = memory(mob.id(), |m| m.mounted_target);
    let source = target.and_then(|id| {
        let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
        if let Some((uuid, binding)) = remembered
            && id == binding
            && ai.target(mob) == Some(binding)
        {
            return Some(uuid);
        }
        entities.with_entity(world, id, |e| {
            e.as_player().is_some().then(|| mobs.uuid(e)).flatten()
        })?
    });
    let actual = if let Some(uuid) = source {
        MOBS.get()
            .and_then(|m| m.by_uuid(world, &uuid))
            .and_then(|id| resolve_player_target(world, mob, id))
    } else {
        target
    };
    let changed = ai.set_target(world, mob, actual);
    if changed {
        memory(mob.id(), |m| {
            m.mounted_target = source.zip(actual);
            if let Some(ground) = m.ground_target.as_mut()
                && Some(ground.id) == target
                && let Some(actual) = actual
            {
                ground.id = actual;
            }
        });
    }
    changed && (target.is_none() || actual.is_some())
}

// DragonPerception.refreshTargetVisibility always notes the visible target.
// The player behind that binding needs separate recognition. Resolve it before
// taking the memory lock since vision reads the same memory.
fn combat_contacts(
    target: i32,
    uuid: [u8; 16],
    mounted: Option<([u8; 16], i32)>,
    recognizes: impl FnOnce([u8; 16]) -> bool,
) -> impl Iterator<Item = [u8; 16]> {
    let rider = mounted.and_then(|(source, binding)| {
        (binding == target && source != uuid && recognizes(source)).then_some(source)
    });
    std::iter::once(uuid).chain(rider)
}

fn refresh_mounted_target(world: World<'_>, mob: Entity<'_>) {
    let Some(ai) = MOB_AI.get() else { return };
    let current = ai.target(mob);
    let remembered = memory(mob.id(), |m| m.mounted_target);
    if let Some((uuid, binding)) = remembered
        && current == Some(binding)
    {
        let resolved = MOBS
            .get()
            .and_then(|m| m.by_uuid(world, &uuid))
            .and_then(|id| resolve_player_target(world, mob, id));
        if resolved != current && ai.set_target(world, mob, resolved) {
            memory(mob.id(), |m| {
                m.mounted_target = resolved.map(|id| (uuid, id));
                if let Some(ground) = m.ground_target.as_mut()
                    && ground.id == binding
                    && let Some(id) = resolved
                {
                    ground.id = id;
                }
            });
        }
    } else {
        memory(mob.id(), |m| m.mounted_target = None);
        if let Some(id) = current
            && ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, id, |e| e.as_player().is_some()))
                == Some(true)
        {
            set_combat_target(ai, world, mob, current);
        }
    }
}

pub fn forget(id: i32) {
    if let Some(all) = MEMORIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
}

/// RideableDragonBase.resetForRiderTransition stops autonomous pursuit but
/// preserves encounters, including damage still within the scoring window.
pub(crate) fn reset_for_rider_transition(id: i32) {
    memory(id, Memory::clear_pursuit);
}

/// Ownership changes also forget encounters. Keep ambient familiarity and
/// consumed owner event timestamps, so old hits are not replayed.
pub(crate) fn clear_combat_memory(id: i32) {
    memory(id, Memory::clear_combat);
}

/// DragonVision.observeProjectileImpact: the impact itself is evidence even
/// if the shooter was not recognized or the projectile has no owner.
pub fn remember_incoming_projectile(world: World<'_>, mob: Entity<'_>, kind: &str) {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return;
    };
    let Some(Some((uuid, source, previous, position, velocity))) =
        entities.with_entity(world, direct, |projectile| {
            let state = projectile.perception_state();
            if !state.map_or_else(
                || projectile.is_projectile().unwrap_or(false),
                |s| s.projectile,
            ) {
                return None;
            }
            let view = projectile.view()?;
            let source = projectile_source(world, mob, projectile)?;
            if kind == crate::wild::VARASUCHUS {
                let attacker = if causing >= 0 {
                    Some(causing)
                } else {
                    crate::combat::projectile_owner_in_world(world, projectile)
                };
                if let Some(attacker) = attacker {
                    crate::combat_varasuchus::record_projectile_hit(mob, attacker);
                }
            }
            let previous = previous_projectile_position(
                view.position,
                view.motion,
                projectile_history(projectile, state),
            );
            let velocity = projectile_impact_velocity(view.position, previous, view.motion);
            Some((
                mobs.uuid(projectile)?,
                source,
                previous,
                view.position,
                velocity,
            ))
        })
    else {
        return;
    };
    remember_projectile(mob, uuid, source, previous, position, velocity);
}

/// None means an allied/invalid projectile; Some(None) means no recognized owner.
fn projectile_source(
    world: World<'_>,
    mob: Entity<'_>,
    projectile: Entity<'_>,
) -> Option<Option<[u8; 16]>> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    let Some(owner) = crate::combat::projectile_owner_in_world(world, projectile) else {
        return Some(None);
    };
    entities
        .with_entity(world, owner, |e| {
            let living = e
                .view()
                .is_some_and(|view| view.kind & moddedmc_api::entities::ENTITY_LIVING != 0);
            if owner == mob.id()
                || projectile_root_vehicle(mob.id(), |id| {
                    entities.with_entity(world, id, |e| e.vehicle()).flatten()
                }) == projectile_root_vehicle(owner, |id| {
                    entities.with_entity(world, id, |e| e.vehicle()).flatten()
                })
                || abilities::impact_ally(world, mob, e)
                || (living && !abilities::enemy(world, mob, e))
            {
                return None;
            }
            let kind = mobs.kind(mob).unwrap_or_default();
            let species = kind.trim_start_matches("saintsdragons:");
            if matches!(species, "stegonaut" | "raevyx") {
                if crate::eggs::is_juvenile(mob)
                    || (species == "stegonaut" && mobs.kind(e) == Some(kind))
                {
                    return None;
                }
                if e.as_player().is_some()
                    && !taming::is_tamed(mob)
                    && !crate::dragon_config::aggressive_wild(species)
                    && !mobs
                        .last_hurt_by_mob(mob)
                        .is_some_and(|(id, _)| id == owner)
                    && MOB_AI.get().and_then(|ai| ai.target(mob)) != Some(owner)
                    && !(species == "raevyx"
                        && memory(mob.id(), |m| m.mounted_target)
                            .is_some_and(|(uuid, _)| mobs.uuid(e) == Some(uuid)))
                {
                    return None;
                }
            }
            Some(
                (living && recognizes(mob, e))
                    .then(|| mobs.uuid(e))
                    .flatten(),
            )
        })
        .unwrap_or(Some(None))
}

// Java's isPassengerOfSameVehicle compares the root of the entire riding chain.
fn projectile_root_vehicle(mut id: i32, mut vehicle: impl FnMut(i32) -> Option<i32>) -> i32 {
    for _ in 0..32 {
        match vehicle(id) {
            Some(parent) if parent != id => id = parent,
            _ => break,
        }
    }
    id
}

fn projectile_history(
    projectile: Entity<'_>,
    state: Option<moddedmc_api::abi::EntityPerceptionState>,
) -> Option<(i32, [f64; 3])> {
    state
        .map(|state| (state.age, state.previous))
        .or_else(|| projectile.age().zip(projectile.previous_position()))
}

fn previous_projectile_position(
    position: [f64; 3],
    motion: [f64; 3],
    history: Option<(i32, [f64; 3])>,
) -> [f64; 3] {
    let Some((age, previous)) = history else {
        return position;
    };
    if age <= 1
        || !previous.into_iter().all(f64::is_finite)
        || flight::length_squared(flight::offset(position, previous))
            > (4.0 * flight::length_squared(motion)).max(4.0)
    {
        position
    } else {
        previous
    }
}

fn remember_projectile(
    mob: Entity<'_>,
    direct: [u8; 16],
    source: Option<[u8; 16]>,
    previous: [f64; 3],
    position: [f64; 3],
    velocity: [f64; 3],
) {
    let speed = flight::length_squared(velocity).sqrt();
    if !speed.is_finite() || speed < 0.01 {
        return;
    }
    let now = tick_count();
    let direction = velocity.map(|v| -v / speed);
    memory(mob.id(), |m| {
        m.projectiles
            .retain(|_, seen| now.saturating_sub(*seen) <= 80);
        if m.projectiles.contains_key(&direct) {
            return;
        }
        if m.projectiles.len() >= 32
            && let Some(oldest) = m
                .projectiles
                .iter()
                .min_by_key(|(_, seen)| *seen)
                .map(|(id, _)| *id)
        {
            m.projectiles.remove(&oldest);
        }
        m.projectiles.insert(direct, now);
        let mut confidence = 0.65_f64;
        let mut bearing = direction;
        if let Some((_, seen, previous, old_confidence)) = m.stego_projectile
            && now.saturating_sub(seen) < 60
            && (0..3).map(|i| previous[i] * direction[i]).sum::<f64>() > 0.85
        {
            bearing = std::array::from_fn(|i| 0.4 * previous[i] + 0.6 * direction[i]);
            let length = flight::length_squared(bearing).sqrt();
            bearing = bearing.map(|v| v / length);
            confidence = (old_confidence + 0.1).min(0.85);
        }
        m.stego_projectile = Some((direct, now, bearing, confidence));
        let origin = std::array::from_fn(|i| {
            position[i] + (vision_profile(mob).range * 0.5).min(24.0) * bearing[i]
        });
        m.projectile_debug = Some(ProjectileDebug {
            previous,
            observed: position,
            predicted: std::array::from_fn(|i| position[i] + velocity[i] * 4.0),
            origin,
            confidence,
            tick: now,
        });
        if let Some(uuid) = source {
            m.projectile_pressure(uuid, Some(direct), now);
        }
        if !m
            .projectile_observation
            .is_some_and(|(old_source, old_origin, seen)| {
                projectile_coalesces(old_source, old_origin, seen, source, origin, now)
            })
        {
            m.projectile_observation = Some((source, origin, now));
        }
        m.remember_attention(Sound::Projectile, source, origin, confidence, true, now);
        m.remember_track(Track {
            source,
            at: origin,
            kind: Some(Sound::Projectile),
            observed: now,
            expires: now + investigation_ttl(mob, origin),
            confidence,
            hostile: true,
            assess_until: now,
        });
    });
}

fn projectile_impact_velocity(
    position: [f64; 3],
    previous: [f64; 3],
    velocity: [f64; 3],
) -> [f64; 3] {
    let speed_sq = flight::length_squared(velocity);
    if speed_sq >= 1.0e-4 {
        return velocity;
    }
    flight::offset(position, previous)
}

fn projectile_coalesces(
    old_source: Option<[u8; 16]>,
    old_origin: [f64; 3],
    seen: u64,
    source: Option<[u8; 16]>,
    origin: [f64; 3],
    now: u64,
) -> bool {
    let age = now.saturating_sub(seen);
    if old_source != source {
        return false;
    }
    if source.is_some() {
        age <= 60
    } else {
        age <= 10 && distance(old_origin, origin) <= 4.0
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    flight::length_squared(flight::offset(a, b)).sqrt()
}

fn arrival_distance(mob: Entity<'_>) -> f64 {
    mob.body()
        .map_or(2.0, |b| ((b.max[0] - b.min[0]) * 0.75).max(2.0))
}

fn investigation_ttl(mob: Entity<'_>, destination: [f64; 3]) -> u64 {
    let travel = mob.view().map_or(0.0, |v| {
        (distance(v.position, destination) - arrival_distance(mob)).max(0.0)
    });
    ((travel * 8.0).ceil() + 100.0).clamp(160.0, 400.0) as u64
}

fn eye(entity: Entity<'_>) -> Option<[f64; 3]> {
    let mut at = entity.view()?.position;
    at[1] += entity.eye_height()?;
    Some(at)
}

fn ray_clear(world: World<'_>, mob: Entity<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| {
            crate::debug::record_ray(world, mob.id(), from, to, block);
            block.is_none()
        })
}

fn vision_eligible(mob: Entity<'_>, target: Entity<'_>) -> bool {
    target.id() != mob.id()
        && target.flags() & ENTITY_ALIVE != 0
        && target
            .perception_state()
            .is_some_and(|state| !state.invisible)
        && target.view().is_some_and(|v| {
            v.kind & moddedmc_api::entities::ENTITY_LIVING != 0 || v.kind & ENTITY_PLAYER != 0
        })
        && !matches!(MOBS.get().and_then(|m| m.game_mode(target)), Some(1 | 3))
        && !mob.has_indirect_passenger(target.id())
        && mob.vehicle() != Some(target.id())
        && !(mob.vehicle().is_some() && mob.vehicle() == target.vehicle())
}

fn vision_profile(mob: Entity<'_>) -> Vision {
    Vision::for_species(
        MOBS.get()
            .and_then(|m| m.kind(mob))
            .unwrap_or("")
            .trim_start_matches("saintsdragons:"),
    )
}

fn visual_contact(mob: Entity<'_>, target: Entity<'_>) -> Option<Contact> {
    if !vision_eligible(mob, target) {
        return None;
    }
    let uuid = MOBS.get()?.uuid(target)?;
    let c = memory(mob.id(), |m| m.contacts.get(&uuid).copied())?;
    let retained = c.recognized || MOB_AI.get()?.target(mob) == Some(target.id());
    (c.clear
        && tick_count().saturating_sub(c.checked) <= 4
        && vision_profile(mob).contains(eye(mob)?, forward(mob)?, c.at, retained))
    .then_some(c)
}

pub(crate) fn visible(_world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    visual_contact(mob, target).is_some()
}

/// Idle looking must not overwrite a perception-driven look target.
pub(crate) fn has_attention(id: i32) -> bool {
    let now = tick_count();
    memory(id, |m| {
        m.attention.is_some_and(|a| now < a.expires)
            || m.track.is_some_and(|t| now < t.assess_until)
            || m.contacts
                .values()
                .any(|c| c.clear && !c.recognized && c.awareness >= 0.2)
    })
}

pub(crate) fn recognizes(mob: Entity<'_>, target: Entity<'_>) -> bool {
    visual_contact(mob, target).is_some_and(|c| c.recognized)
}

fn sample_contact(
    world: World<'_>,
    mob: Entity<'_>,
    target: Entity<'_>,
    now: u64,
    profile: Vision,
) {
    if !vision_eligible(mob, target) {
        return;
    }
    let (Some(uuid), Some(origin), Some(direction), Some(body)) = (
        MOBS.get().and_then(|m| m.uuid(target)),
        eye(mob),
        forward(mob),
        target.body(),
    ) else {
        return;
    };
    let (old, familiar) = memory(mob.id(), |m| {
        (
            m.contacts.get(&uuid).copied(),
            m.target_track
                .is_some_and(|t| t.evidence.source == Some(uuid) && t.active(now))
                || m.track
                    .is_some_and(|t| t.source == Some(uuid) && t.expires > now),
        )
    });
    if old.is_some_and(|c| c.checked == now) {
        return;
    }
    let mut contact = old.unwrap_or_default();
    let elapsed = if contact.clear {
        now.saturating_sub(contact.checked).min(4)
    } else {
        1
    };
    contact.checked = now;
    let retained = contact.recognized
        || MOB_AI
            .get()
            .is_some_and(|ai| ai.target(mob) == Some(target.id()));
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let low = [
        center[0],
        body.min[1] + (body.max[1] - body.min[1]) * 0.2,
        center[2],
    ];
    let seen = [eye(target).unwrap_or(center), center, low]
        .into_iter()
        .find(|&point| {
            profile.contains(origin, direction, point, retained)
                && ray_clear(world, mob, origin, point)
        });
    contact.clear = seen.is_some();
    if let Some(at) = seen {
        contact.at = at;
        contact.seen = now;
        let delta = flight::offset(at, origin);
        let d = flight::length_squared(delta).sqrt();
        let centrality = (dot(direction, delta) / d.max(1e-6)).max(0.15);
        let gain = if familiar || retained {
            0.35
        } else {
            (0.025 + 0.10 * (1.0 - d / profile.range).max(0.0)) * centrality
        };
        contact.awareness = (contact.awareness + gain * elapsed as f64).min(1.0);
        contact.recognized |= contact.awareness >= 1.0;
    }
    memory(mob.id(), |m| {
        if old.is_none()
            && m.contacts.len() >= 32
            && let Some(key) = m
                .contacts
                .iter()
                .min_by_key(|(_, c)| c.checked)
                .map(|(key, _)| *key)
        {
            m.contacts.remove(&key);
        }
        m.contacts.insert(uuid, contact);
    });
}

/// DragonVision.tick: sample the current target and eight rotating contacts every four ticks.
fn vision_tick(world: World<'_>, mob: Entity<'_>, name: &str, now: u64, sleeping: bool) {
    memory(mob.id(), |m| {
        m.projectiles
            .retain(|_, seen| now.saturating_sub(*seen) <= 80);
        if m.projectile_threat.is_some_and(|(_, until)| now >= until) {
            m.projectile_threat = None;
        }
        if sleeping {
            m.contacts.clear();
            m.stego_projectile = None;
            return;
        }
        m.contacts.retain(|_, c| {
            if now.saturating_sub(c.checked) > 4 {
                c.clear = false;
            }
            if !c.clear {
                c.awareness = (c.awareness - 0.025).max(0.0);
            }
            if c.awareness <= 0.15 {
                c.recognized = false;
            }
            now.saturating_sub(c.checked) <= 80 || now.saturating_sub(c.seen) <= 80
        });
    });
    if sleeping {
        return;
    }
    let (Some(entities), Some(ai), Some(body), Some(origin), Some(view)) = (
        ENTITIES.get(),
        MOB_AI.get(),
        mob.body(),
        eye(mob),
        mob.view(),
    ) else {
        return;
    };
    let profile = Vision::for_species(name);
    if let Some(id) = ai.target(mob) {
        entities.with_entity(world, id, |target| {
            sample_contact(world, mob, target, now, profile)
        });
    }
    sample_projectiles(world, mob, profile, now);
    if !(now + mob.id() as u64).is_multiple_of(4) {
        return;
    }
    let mut candidates: Vec<_> = entities
        .entities_matching(
            world,
            body.min.map(|v| v - profile.range),
            body.max.map(|v| v + profile.range),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !vision_eligible(mob, target) {
                        return None;
                    }
                    let b = target.body()?;
                    let center = std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5);
                    let target_view = target.view()?;
                    vision_candidate(
                        id,
                        target_view.kind & ENTITY_PLAYER != 0,
                        origin,
                        center,
                        view.position,
                        target_view.position,
                        profile.range,
                    )
                })
                .flatten()
        })
        .collect();
    sort_vision_candidates(&mut candidates);
    let priority = candidates.len().min(2);
    let rest = candidates.len() - priority;
    let count = rest.min(8 - priority);
    let offset = memory(mob.id(), |m| {
        let old = m.scan_offset;
        if rest > 0 {
            m.scan_offset = (old + count) % rest;
        }
        old
    });
    for index in (0..priority).chain((0..count).map(|i| priority + (offset + i) % rest)) {
        entities.with_entity(world, candidates[index].0, |target| {
            sample_contact(world, mob, target, now, profile)
        });
    }
}

// DragonVision.tick filters by eye-to-box distance but ranks by entity position.
fn vision_candidate(
    id: i32,
    player: bool,
    eye: [f64; 3],
    center: [f64; 3],
    dragon_position: [f64; 3],
    target_position: [f64; 3],
    range: f64,
) -> Option<(i32, bool, f64)> {
    (flight::length_squared(flight::offset(center, eye)) <= range * range).then_some((
        id,
        !player,
        flight::length_squared(flight::offset(target_position, dragon_position)),
    ))
}

fn sort_vision_candidates(candidates: &mut [(i32, bool, f64)]) {
    // Stable sort preserves the query's order for exact distance ties.
    candidates.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
}

fn sample_projectiles(world: World<'_>, mob: Entity<'_>, profile: Vision, now: u64) {
    let (Some(entities), Some(mobs), Some(body), Some(view), Some(origin), Some(direction)) = (
        ENTITIES.get(),
        MOBS.get(),
        mob.body(),
        mob.view(),
        eye(mob),
        forward(mob),
    ) else {
        return;
    };
    let mut candidates: Vec<_> = entities
        .entities_matching(
            world,
            body.min.map(|v| v - 32.0),
            body.max.map(|v| v + 32.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |p| {
                    let state = p.perception_state();
                    if !state.map_or_else(|| p.is_projectile().unwrap_or(false), |s| s.projectile)
                        || p.flags() & ENTITY_ALIVE == 0
                    {
                        return None;
                    }
                    let uuid = mobs.uuid(p)?;
                    if memory(mob.id(), |m| m.projectiles.contains_key(&uuid)) {
                        return None;
                    }
                    let source = projectile_source(world, mob, p)?;
                    let pv = p.view()?;
                    (flight::length_squared(pv.motion) > 0.04).then(|| {
                        (
                            uuid,
                            source,
                            pv,
                            distance(view.position, pv.position),
                            projectile_history(p, state),
                        )
                    })
                })
                .flatten()
        })
        .collect();
    candidates.sort_by(|a, b| a.3.total_cmp(&b.3));
    let mut checked = 0;
    for (uuid, source, p, _, history) in candidates {
        let previous = previous_projectile_position(p.position, p.motion, history);
        let relative = flight::offset(p.motion, view.motion);
        if !projectile_threatens(body.min, body.max, previous, p.position, relative) {
            continue;
        }
        if checked >= 4 {
            break;
        }
        checked += 1;
        let observed = [
            p.position,
            std::array::from_fn(|i| (p.position[i] + previous[i]) * 0.5),
            previous,
        ]
        .into_iter()
        .find(|&point| {
            profile.contains(origin, direction, point, false)
                && ray_clear(world, mob, origin, point)
        });
        if let Some(at) = observed {
            remember_projectile(mob, uuid, source, previous, at, p.motion);
        }
    }
    let _ = now;
}

/// DragonVision uses AABB.contains and AABB.clip, which only hits entering
/// faces strictly inside the segment (a segment starting inside does not clip).
fn projectile_enters_box(min: [f64; 3], max: [f64; 3], from: [f64; 3], delta: [f64; 3]) -> bool {
    const EPSILON: f64 = 1.0e-7;
    (0..3).any(|axis| {
        let face = if delta[axis] > EPSILON {
            min[axis]
        } else if delta[axis] < -EPSILON {
            max[axis]
        } else {
            return false;
        };
        let t = (face - from[axis]) / delta[axis];
        t > 0.0
            && t < 1.0
            && (0..3).filter(|&i| i != axis).all(|i| {
                let value = from[i] + t * delta[i];
                value > min[i] - EPSILON && value < max[i] + EPSILON
            })
    })
}

fn projectile_threatens(
    min: [f64; 3],
    max: [f64; 3],
    previous: [f64; 3],
    position: [f64; 3],
    relative: [f64; 3],
) -> bool {
    let center = std::array::from_fn(|i| (min[i] + max[i]) * 0.5);
    let min = min.map(|v| v - 2.0);
    let max = max.map(|v| v + 2.0);
    (0..3).all(|i| min[i] <= position[i] && position[i] < max[i])
        || projectile_enters_box(min, max, previous, flight::offset(position, previous))
        || (dot(flight::offset(center, position), relative) > 0.0
            && projectile_enters_box(min, max, position, relative.map(|x| x * 12.0)))
}

fn aggressive(name: &str, mob: Entity<'_>) -> bool {
    !taming::is_tamed(mob)
        && !crate::eggs::is_juvenile(mob)
        && crate::dragon_config::aggressive_wild(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sound {
    Explosion,
    Combat,
    Projectile,
    Roar,
    Impact,
    Step,
    Block,
    Teleport,
    Splash,
    Scent,
}

impl Sound {
    fn memory_ticks(self) -> u64 {
        match self {
            Self::Explosion => 120,
            Self::Roar => 108,
            Self::Combat => 100,
            Self::Impact | Self::Splash => 60,
            Self::Step => 52,
            _ => 80,
        }
    }

    fn investigation_priority(self) -> u8 {
        match self {
            Self::Explosion => 6,
            Self::Combat | Self::Projectile => 5,
            Self::Roar | Self::Teleport => 4,
            Self::Block => 3,
            Self::Splash | Self::Impact => 2,
            Self::Scent | Self::Step => 1,
        }
    }

    fn passive(self) -> bool {
        matches!(self, Self::Step | Self::Splash | Self::Impact | Self::Scent)
    }

    fn attention_profile(self) -> (f64, u64, f64) {
        match self {
            Self::Scent => (0.20, 18, 0.25),
            Self::Step => (0.18, 10, 0.20),
            Self::Splash => (0.15, 14, 0.30),
            Self::Impact => (0.12, 16, 0.40),
            Self::Block => (0.08, 20, 0.50),
            Self::Teleport => (0.08, 24, 0.65),
            Self::Projectile => (0.08, 28, 0.85),
            Self::Combat => (0.08, 32, 0.80),
            Self::Roar => (0.08, 34, 0.75),
            Self::Explosion => (0.08, 40, 1.00),
        }
    }

    fn read(kind: &str) -> Option<(Self, f64, bool)> {
        Some(match kind.trim_start_matches("minecraft:") {
            "explode" | "lightning_strike" => (Self::Explosion, 1.0, true),
            "entity_roar" | "shriek" => (Self::Roar, 0.95, true),
            "entity_damage" | "entity_die" => (Self::Combat, 0.85, true),
            "hit_ground" => (Self::Impact, 0.7, false),
            "projectile_land" | "projectile_shoot" => (Self::Projectile, 0.75, true),
            "block_destroy" | "block_place" => (Self::Block, 0.65, true),
            "block_open" | "block_close" => (Self::Block, 0.65, false),
            "teleport" => (Self::Teleport, 0.7, true),
            "splash" | "swim" => (Self::Splash, 0.5, false),
            "step" | "flap" | "elytra_glide" => (Self::Step, 0.3, false),
            _ => return None,
        })
    }

    fn dangerous(self) -> bool {
        matches!(
            self,
            Self::Explosion | Self::Combat | Self::Projectile | Self::Roar
        )
    }

    fn disturbance(self, c: f64, wet: bool) -> f64 {
        match self {
            Self::Impact => 7.0 + c * 18.0,
            Self::Step if c >= 0.18 => 0.75 + c * 2.5,
            Self::Step => 0.0,
            Self::Splash if wet => 4.0 + c * 14.0,
            Self::Splash => 2.0 + c * 7.0,
            Self::Block => 3.0 + c * 9.0,
            Self::Teleport => 5.0 + c * 12.0,
            Self::Explosion | Self::Combat | Self::Projectile | Self::Roar => 4.0 + c * 10.0,
            Self::Scent => 0.0,
        }
    }
}

fn confidence(loudness: f64, range: f64, distance: f64, sneaking: bool, obstructed: bool) -> f64 {
    // DragonHearingListener.java:75-93 computes range in doubles but
    // rounds the confidence and each attenuation to Java floats.
    let loudness = f64::from(loudness as f32);
    let effective = range * (0.35 + loudness * 0.65);
    let mut confidence = (loudness * (1.0 - distance / effective)).max(0.0) as f32;
    if sneaking {
        confidence *= 0.35;
    }
    if obstructed {
        confidence *= 0.45;
    }
    f64::from(confidence)
}

// DragonHearingListener.java:162-181 follows at most three owner links.
fn hearing_source(
    mut source: (i32, [u8; 16]),
    mut owner: impl FnMut(i32) -> Option<(i32, [u8; 16])>,
) -> (i32, [u8; 16]) {
    for _ in 0..3 {
        match owner(source.0) {
            Some(next) if next.0 != source.0 => source = next,
            _ => break,
        }
    }
    source
}

// DragonInvestigation.java:139-158 distinguishes visibility from recognition
// and allows a visible recent attacker or projectile to trigger a search.
fn audible_investigation(
    sound: Sound,
    investigate: bool,
    confidence: f64,
    visible: bool,
    recent_attacker: bool,
    has_source: bool,
) -> bool {
    investigate
        && confidence >= 0.15
        && (!visible || recent_attacker || sound == Sound::Projectile)
        && (sound != Sound::Block || has_source)
}

fn random_fraction() -> f64 {
    ai::random(10_000) as f64 / 10_000.0
}

fn uncertain(mut at: [f64; 3], radius: f64) -> [f64; 3] {
    let angle = random_fraction() * std::f64::consts::TAU;
    let radial = random_fraction().sqrt() * radius;
    at[0] += angle.cos() * radial;
    at[2] += angle.sin() * radial;
    at[1] += (random_fraction() - 0.5) * radius * 0.25;
    at
}

fn estimate_scent(at: [f64; 3], uncertainty: f64, draws: [f64; 3]) -> [f64; 3] {
    [
        at[0] + (draws[0] * 2.0 - 1.0) * uncertainty,
        at[1] + (draws[1] - 0.5) * (uncertainty * 0.35).min(1.5),
        at[2] + (draws[2] * 2.0 - 1.0) * uncertainty,
    ]
}

fn scent_assessment_ticks(name: &str) -> Option<u64> {
    match name {
        "atroxiia" | "varasuchus" => Some(70),
        "ignivorus" => Some(120),
        "raevyx" => Some(129),
        "volitans" => Some(90),
        _ => None,
    }
}

// DragonHearingListener.java:213-221 leaves sufficiently precise sounds
// at their actual position without consuming random numbers.
fn heard_position(at: [f64; 3], confidence: f64) -> [f64; 3] {
    let radius = (1.0 - confidence) * 5.0;
    if radius < 0.15 {
        at
    } else {
        uncertain(at, radius)
    }
}

pub(crate) fn free(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && !crate::stun::volitans_stunned(mob)
        && !crate::stun::ignivorus_stunned(mob)
        && !crate::stun::atroxiia_stunned(mob)
        && !crate::stun::raevyx_stunned(mob)
        && mob.vehicle().is_none()
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
        && taming::order_name(mob) != "stay"
        && roost::sleep_clip(mob.id()).is_none()
}

fn can_investigate(mob: Entity<'_>) -> bool {
    free(mob)
        && (!taming::is_tamed(mob) || taming::order_name(mob) == "wander")
        && !hunt::active(mob.id())
        && !memory(mob.id(), |m| m.rescue.is_some())
}

fn target_candidate(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    valid: &impl Fn(i32) -> bool,
) -> bool {
    valid(id)
        && ENTITIES.get().is_some_and(|entities| {
            entities
                .with_entity(world, id, |target| abilities::enemy(world, mob, target))
                .unwrap_or(false)
        })
}

type OwnerEvent = ([u8; 16], i64, i32);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OwnerDefense {
    pub target: i32,
    pub hurt: bool,
    pub age: u64,
}

fn poll_cindervane_owner(
    last: &mut [Option<OwnerEvent>; 2],
    owner: [u8; 16],
    now: i64,
    owner_distance: f64,
    range: f64,
    events: [Option<(i32, i64)>; 2],
    target_distance: impl Fn(i32) -> Option<f64>,
) -> Option<OwnerDefense> {
    if last.iter().flatten().any(|event| event.0 != owner) {
        *last = [None; 2];
    }
    if owner_distance > range {
        return None;
    }
    for (index, event) in events.into_iter().enumerate() {
        let Some((target, stamp)) = event else {
            continue;
        };
        // Mobs combat history uses overworld game time, unlike MobAi's entity-age stamps.
        let age = now.saturating_sub(stamp);
        if !(0..=100).contains(&age) || last[index].is_some_and(|prior| prior.1 == stamp) {
            continue;
        }
        if target_distance(target).is_some_and(|d| d <= range) {
            last[index] = Some((owner, stamp, target));
            return Some(OwnerDefense {
                target,
                hurt: index == 0,
                age: age as u64,
            });
        }
    }
    None
}

/// DragonTargetingBehaviour.pollOwnerDefense, after Cindervane's acquisition checks.
pub(crate) fn cindervane_owner_defense(
    world: World<'_>,
    mob: Entity<'_>,
    position: [f64; 3],
    default_range: f64,
) -> Option<OwnerDefense> {
    let owner = taming::owner(mob)?;
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let id = mobs.by_uuid(world, &owner)?;
    let (at, events) = entities.with_entity(world, id, |e| {
        Some((
            e.view()?.position,
            [mobs.last_hurt_by_mob(e), mobs.last_hurt_mob(e)],
        ))
    })??;
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(default_range)
        .max(32.0);
    // Resolve entities outside the memory lock. Keep the rider as the source
    // while checking retention against the actual combat target.
    let previous = memory(mob.id(), |m| [m.owner_hurt, m.owner_attack]);
    let mut last = previous;
    let choice = poll_cindervane_owner(
        &mut last,
        owner,
        world.game_time()?,
        distance(position, at),
        range,
        events,
        |source| {
            let player = entities.with_entity(world, source, |e| e.as_player().is_some())?;
            let target = if player {
                resolve_player_target(world, mob, source)?
            } else {
                source
            };
            entities.with_entity(world, target, |e| {
                if !abilities::enemy(world, mob, e) {
                    return None;
                }
                Some(distance(position, e.view()?.position))
            })?
        },
    );
    if last != previous {
        memory(mob.id(), |m| {
            [m.owner_hurt, m.owner_attack] = last;
        });
    }
    choice
}

/// Separate hurt and attack timestamps, matching owner-defense priority in Java.
pub fn owner_target(
    world: World<'_>,
    mob: Entity<'_>,
    hurt: bool,
    valid: impl Fn(i32) -> bool,
) -> Option<i32> {
    if !free(mob) {
        return None;
    }
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let owner = taming::owner(mob)?;
    let id = mobs.by_uuid(world, &owner)?;
    let (target, stamp) = entities.with_entity(world, id, |e| {
        if hurt {
            mobs.last_hurt_by_mob(e)
        } else {
            mobs.last_hurt_mob(e)
        }
    })??;
    if !target_candidate(world, mob, target, &valid) {
        return None;
    }
    memory(mob.id(), |m| {
        let slot = if hurt {
            &mut m.owner_hurt
        } else {
            &mut m.owner_attack
        };
        let event = (owner, stamp, target);
        if *slot == Some(event) {
            None
        } else {
            *slot = Some(event);
            Some(target)
        }
    })
}

pub fn owner_attack(world: World<'_>, mob: Entity<'_>, valid: impl Fn(i32) -> bool) -> Option<i32> {
    owner_target(world, mob, false, valid)
}

pub(crate) fn clear_unseen_defense(id: i32) {
    memory(id, |m| m.unseen_defense = None);
}

/// A Java ATTACK_TARGET can exist without a LAST_SEEN_TARGET. The native
/// binding also drives movement, so keep only the UUID until first sight.
/// Never create a search destination or update a route from an unseen attacker.
pub(crate) fn defend_on_sight(
    world: World<'_>,
    mob: Entity<'_>,
    fresh: Option<(i32, u8)>,
    in_range: impl Fn(i32, u8) -> bool,
    busy: bool,
) -> bool {
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    if ai.target(mob).is_some() {
        clear_unseen_defense(mob.id());
        return fresh.is_some_and(|(id, priority)| {
            choose_ground_target(world, mob, id, priority, true, busy)
        });
    }
    let now = tick_count();
    let fresh = fresh.and_then(|(id, priority)| {
        let source = entities.with_entity(world, id, |e| mobs.uuid(e))??;
        Some(UnseenDefense {
            source,
            priority,
            expires: now + LOST_TARGET_LIMIT_TICKS,
        })
    });
    let Some(threat) = memory(mob.id(), |m| m.pending_defense(now, fresh)) else {
        return false;
    };
    let Some(id) = mobs
        .by_uuid(world, &threat.source)
        .filter(|id| in_range(*id, threat.priority))
    else {
        clear_unseen_defense(mob.id());
        return false;
    };
    if entities.with_entity(world, id, |target| visible(world, mob, target)) != Some(true) {
        return true;
    }
    clear_unseen_defense(mob.id());
    choose_ground_target(world, mob, id, threat.priority, true, busy)
}

#[derive(Default)]
pub(crate) struct Retaliation {
    last_hurt: Option<i32>,
}

impl Retaliation {
    // Avoid resolving a stale or already consumed attacker every tick.
    pub(crate) fn pending_age(&self, stamp: i32, tick: i32) -> Option<u64> {
        let age = tick.checked_sub(stamp)?;
        if !(0..=100).contains(&age) || self.last_hurt == Some(stamp) {
            return None;
        }
        Some(age as u64)
    }

    pub(crate) fn poll(&mut self, stamp: i32, tick: i32) -> Option<u64> {
        let age = self.pending_age(stamp, tick)?;
        self.last_hurt = Some(stamp);
        Some(age)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AcceptedHit {
    Melee((i32, i32)),
    Projectile((i32, i32)),
}

/// DragonEntity.hurt records the encounter only after damage succeeds. A
/// rejected projectile may change the bearing, never the accepted hurt.
pub(crate) fn record_accepted_hit(id: i32, hurt: (i32, i32), projectile: bool) {
    memory(id, |m| {
        m.accepted_hit = Some(if projectile {
            AcceptedHit::Projectile(hurt)
        } else {
            AcceptedHit::Melee(hurt)
        });
    });
}

pub(crate) fn record_cindervane_damage(
    id: i32,
    attacker: [u8; 16],
    now: i64,
    damage: f32,
    severity: f32,
) {
    memory(id, |m| m.cindervane.record(attacker, now, damage, severity));
}

/// DragonTargetingBehaviour.canFightRecentAttacker checks the original attacker,
/// including the player whose mount is bound as the native combat target.
pub(crate) fn strongest_cindervane_attacker(
    world: World<'_>,
    mob: Entity<'_>,
    fresh: Option<i32>,
    last: Option<((i32, i32), i32)>,
    allow_remembered: bool,
) -> Option<i32> {
    let (entities, mobs, ai) = (ENTITIES.get()?, MOBS.get()?, MOB_AI.get()?);
    let current = ai.target(mob);
    let now = world.game_time()?;
    let (scores, mounted) = memory(mob.id(), |m| {
        let scores = m.cindervane.scan(now, fresh.is_some(), current.is_some())?;
        Some((scores, m.mounted_target))
    })?;
    let opponent = current.and_then(|id| {
        mounted
            .filter(|&(_, binding)| binding == id)
            .map(|(uuid, _)| uuid)
            .or_else(|| entities.with_entity(world, id, |e| mobs.uuid(e)).flatten())
    });
    let origin = mob.view()?.position;
    scores.select(
        opponent,
        fresh,
        allow_remembered,
        |uuid, incumbent, fresh| {
            let id = mobs.by_uuid(world, &uuid)?;
            let (player, range) = entities.with_entity(world, id, |target| {
                let range = distance(origin, target.view()?.position);
                if !abilities::enemy(world, mob, target) || range > crate::combat::FOLLOW_RANGE {
                    return None;
                }
                let perceived = fresh == Some(id)
                    || visual_contact(mob, target).is_some_and(|c| incumbent || c.recognized)
                    || last.is_some_and(|(hurt, tick)| {
                        volitans_melee_contact(mob.id(), id, hurt, tick, || {
                            mob.body().zip(target.body())
                        }) && (tick.saturating_sub(hurt.1) <= 1 || ai.can_see(mob, target))
                    });
                perceived.then(|| (target.as_player().is_some(), range))
            })??;
            if player {
                resolve_player_target(world, mob, id)?;
            }
            Some((id, range))
        },
    )
}

// DragonPerception.feelsAttacker uses the dragon's own age and inflated body.
// Volitans and Cindervane implement MultipartDragon but not DragonPartProvider.
pub(crate) fn volitans_melee_contact(
    id: i32,
    target: i32,
    hurt: (i32, i32),
    tick: i32,
    bounds: impl FnOnce() -> Option<(EntityBody, EntityBody)>,
) -> bool {
    hurt.0 == target
        && hurt.1 >= 0
        && (0..=30).contains(&tick.saturating_sub(hurt.1))
        && memory(id, |m| m.accepted_hit == Some(AcceptedHit::Melee(hurt)))
        && bounds().is_some_and(|(body, other)| {
            catch_intersects(body.min, body.max, other.min, other.max, [3.0; 3])
        })
}

// pollRetaliation checks the original attacker before a binding can grant
// retained sight or redirect a mounted shooter to their vehicle.
fn retaliation_choice(
    id: i32,
    hurt: (i32, i32),
    now: u64,
    sees: impl FnOnce(i32) -> bool,
) -> Option<i32> {
    let tracing = memory(id, |m| {
        m.accepted_hit == Some(AcceptedHit::Projectile(hurt))
            && m.stego_projectile
                .is_some_and(|(_, tick, _, _)| now.saturating_sub(tick) <= 80)
    });
    (!tracing || sees(hurt.0)).then_some(hurt.0)
}

pub(crate) fn retaliation_attacker(
    world: World<'_>,
    mob: Entity<'_>,
    hurt: (i32, i32),
) -> Option<i32> {
    let entities = ENTITIES.get()?;
    retaliation_choice(mob.id(), hurt, tick_count(), |id| {
        entities.with_entity(world, id, |e| visible(world, mob, e)) == Some(true)
    })
}

fn combat_observation(
    world: World<'_>,
    mob: Entity<'_>,
    target: i32,
    now: u64,
    age: u64,
) -> Option<Track> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    let (source, body) = entities.with_entity(world, target, |e| mobs.uuid(e).zip(e.body()))??;
    let at = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    Some(Track::combat(
        source,
        at,
        now,
        age,
        investigation_ttl(mob, at),
    ))
}

/// DragonTargetingBehaviour.locatedChoice records the resolved combat target's
/// location once. Losing sight can clear the live target without losing this lead.
pub(crate) fn remember_retaliation(
    world: World<'_>,
    mob: Entity<'_>,
    previous: Option<i32>,
    age: u64,
) {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    let Some(target) = ai.target(mob) else {
        return;
    };
    let now = tick_count();
    let Some(evidence) = combat_observation(world, mob, target, now, age) else {
        return;
    };
    let seen = entities.with_entity(world, target, |e| visible(world, mob, e)) == Some(true);
    memory(mob.id(), |m| {
        m.observe_combat_hit(evidence, now, seen, previous != Some(target));
    });
}

/// noteDistantHit / followLead resolve the mount for the observation only.
/// Neither the shooter nor the mount becomes a live navigation target.
pub(crate) fn note_distant_hit(world: World<'_>, mob: Entity<'_>, attacker: i32, age: u64) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let target = if entities.with_entity(world, attacker, |e| e.as_player().is_some()) == Some(true)
    {
        let Some(mount) = resolve_player_target(world, mob, attacker) else {
            return;
        };
        mount
    } else {
        attacker
    };
    let Some(lead) = combat_observation(world, mob, target, tick_count(), age) else {
        return;
    };
    memory(mob.id(), |m| {
        m.remember_track(lead);
        // A stronger or more recent investigation may reject this observation.
        if let Some(accepted) = m.track.filter(|t| {
            t.source == lead.source && t.kind == lead.kind && t.observed == lead.observed
        }) {
            m.observe_target(accepted, false);
        }
    });
}

impl Track {
    fn combat(source: [u8; 16], at: [f64; 3], now: u64, age: u64, ttl: u64) -> Self {
        let observed = now.saturating_sub(age);
        Self {
            source: Some(source),
            at,
            kind: Some(Sound::Combat),
            observed,
            expires: observed + ttl,
            confidence: 1.0,
            hostile: true,
            assess_until: now,
        }
    }
}

impl Memory {
    fn observe_combat_hit(&mut self, mut evidence: Track, now: u64, seen: bool, changed: bool) {
        // setTarget clears unrelated investigations before rememberChoiceEvidence.
        if changed {
            self.heard_target = None;
            if self.track.is_none_or(|old| old.source != evidence.source) {
                self.track = None;
                self.investigation = None;
            }
        }
        if seen {
            evidence.observed = now;
        }
        self.observe_target(evidence, seen);
        if !seen {
            self.remember_track(evidence);
        }
    }
}

/// VarasuchusTargetingBehaviour calls DragonTargetingBehaviour.locatedChoice.
/// A fresh hit supplies one combat observation, never a live route to an unseen foe.
pub(crate) fn varasuchus_retaliation_lead(
    world: World<'_>,
    mob: Entity<'_>,
    attacker: i32,
    age: u64,
) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some((source, body)) = entities
        .with_entity(world, attacker, |e| mobs.uuid(e).zip(e.body()))
        .flatten()
    else {
        return;
    };
    let now = tick_count();
    let observed = now.saturating_sub(age);
    let at = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let expires = observed + investigation_ttl(mob, at);
    memory(mob.id(), |m| {
        // A pending owner or baby defense has higher priority.
        if !m
            .unseen_defense
            .is_some_and(|d| d.source == source && d.priority == 3)
        {
            return;
        }
        let evidence = Track {
            source: Some(source),
            at,
            kind: None,
            observed,
            expires,
            confidence: 1.0,
            hostile: true,
            assess_until: now,
        };
        m.observe_target(evidence, false);
        m.remember_track(evidence);
    });
}

pub(crate) fn varasuchus_investigating_hit(id: i32) -> bool {
    let now = tick_count();
    memory(id, |m| {
        m.track
            .is_some_and(|track| track.hostile && now < track.expires)
    })
}

/// The source priority belongs to the retained target, not to the most recent event.
pub(crate) fn ground_target_priority(mob: Entity<'_>) -> u8 {
    let current = MOB_AI.get().and_then(|ai| ai.target(mob));
    memory(mob.id(), |m| {
        if m.ground_target
            .is_some_and(|target| Some(target.id) != current)
        {
            m.ground_target = None;
        }
        m.ground_target.map_or(u8::MAX, |target| target.priority)
    })
}

fn allows_ground_retarget(
    previous: u8,
    proposed: u8,
    immediate: bool,
    busy: bool,
    committed: bool,
    better: bool,
) -> bool {
    proposed <= previous
        && (immediate || (!busy && (proposed < previous || (!committed && better))))
}

/// Common released target lifecycle: retain a stronger source, allow fresh defense events
/// to interrupt immediately, and otherwise require a meaningful improvement after 40 ticks.
pub(crate) fn choose_ground_target(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    priority: u8,
    immediate: bool,
    busy: bool,
) -> bool {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return false;
    };
    let current = ai.target(mob);
    let previous_priority = ground_target_priority(mob);
    let previous = memory(mob.id(), |m| m.ground_target);
    let now = tick_count();
    if let Some(current) = current {
        if current == id && priority >= previous_priority {
            return true;
        }
        if current != id {
            let distance = |target_id| {
                entities
                    .with_entity(world, target_id, |target| {
                        let position = target.view()?.position;
                        let delta = crate::flight::offset(position, view.position);
                        Some((
                            delta.iter().map(|n| n * n).sum::<f64>().sqrt(),
                            recognizes(mob, target),
                            visible(world, mob, target),
                        ))
                    })
                    .flatten()
            };
            let better = if immediate || priority != previous_priority {
                false
            } else {
                distance(current).zip(distance(id)).is_some_and(
                    |((old, _, old_visible), (new, recognized, _))| {
                        recognized && (!old_visible || (new <= old * 0.75 && old - new >= 4.0))
                    },
                )
            };
            if !allows_ground_retarget(
                previous_priority,
                priority,
                immediate,
                busy,
                previous.is_some_and(|target| now < target.committed_until),
                better,
            ) {
                return false;
            }
        }
    }
    if !crate::senses::set_combat_target(ai, world, mob, Some(id)) {
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    let committed_until = if current == Some(id) {
        previous.map_or(now + 40, |target| target.committed_until)
    } else {
        now + 40
    };
    memory(mob.id(), |m| {
        m.cindervane.acquired();
        m.ground_target = Some(GroundTarget {
            id,
            priority,
            committed_until,
        })
    });
    true
}

/// Recognized wild player targets are polled by the species, never selected through walls.
pub(crate) fn recognized_player(
    world: World<'_>,
    mob: Entity<'_>,
    valid: impl Fn(i32) -> bool,
) -> Option<i32> {
    let (entities, view) = (ENTITIES.get()?, mob.view()?);
    entities
        .players(world)
        .into_iter()
        .filter(|id| valid(*id))
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !recognizes(mob, target) {
                        return None;
                    }
                    let delta = crate::flight::offset(target.view()?.position, view.position);
                    Some((delta.iter().map(|n| n * n).sum::<f64>(), id))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// Select a recognized active raid member, independently of the dragon's raid membership.
pub(crate) fn recognized_raider(
    world: World<'_>,
    mob: Entity<'_>,
    valid: impl Fn(i32) -> bool,
) -> Option<i32> {
    let (entities, mobs, view) = (ENTITIES.get()?, MOBS.get()?, mob.view()?);
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(32.0);
    entities
        .entities_matching(
            world,
            view.position.map(|v| v - range),
            view.position.map(|v| v + range),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if mobs.raid_member(world, target) != Some(true)
                        || !abilities::enemy(world, mob, target)
                        || !recognizes(mob, target)
                    {
                        return None;
                    }
                    let d = distance(view.position, target.view()?.position);
                    (d <= range).then_some((d, id))
                })
                .flatten()
        })
        .filter(|(_, id)| valid(*id))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

fn resting_for_disturbance(clip: Option<&str>) -> bool {
    matches!(clip, Some("sit_down" | "fall_asleep" | "sleep"))
}

pub fn tick(world: World<'_>, mob: Entity<'_>, name: &str) {
    if !hunger::DRAGONS.contains(&name) || mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    refresh_mounted_target(world, mob);
    let (Some(entities), Some(mobs), Some(ai_api), Some(view), Some(ear)) = (
        ENTITIES.get(),
        MOBS.get(),
        MOB_AI.get(),
        mob.view(),
        eye(mob),
    ) else {
        return;
    };
    let now = tick_count();
    let (cursor, mounted) = memory(mob.id(), |m| {
        m.seen = now;
        // DragonVision expires projectile identities even on ticks without new evidence.
        m.projectiles
            .retain(|_, seen| now.saturating_sub(*seen) <= 80);
        if m.heard.is_some_and(|(_, until, _)| until <= now) {
            m.heard = None;
        }
        if m.heard_target.is_some_and(|(_, _, until, _)| until <= now) {
            m.heard_target = None;
        }
        if m.last_sight
            .is_some_and(|(_, at)| now.saturating_sub(at) >= LAST_SEEN_TICKS)
        {
            m.last_sight = None;
        }
        if let Some(t) = m.target_track
            && !t.active(now)
        {
            m.forget_target(t.evidence.source);
        }
        (m.cursor, m.mounted_target)
    });
    if now.is_multiple_of(200)
        && let Some(all) = MEMORIES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, m| now.saturating_sub(m.seen) < 400);
    }
    let range = (mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(32.0)
        * 0.9)
        .round()
        .clamp(24.0, 48.0);
    let clip = roost::sleep_clip(mob.id());
    let sleeping = clip.is_some();
    vision_tick(world, mob, name, now, sleeping);
    if name == "sylvestria" {
        return;
    }
    memory(mob.id(), |m| {
        m.decay_disturbance(resting_for_disturbance(clip))
    });
    if let Some((next, events)) = entities.game_events(world, mob, range, cursor) {
        memory(mob.id(), |m| m.cursor = next);
        for event in events {
            let Some((sound, loudness, investigate)) = Sound::read(&event.kind) else {
                continue;
            };
            let age = world
                .game_time()
                .map_or(0, |time| time.saturating_sub(event.tick).max(0) as u64);
            if age >= sound.memory_ticks() {
                continue;
            }
            let observed = now.saturating_sub(age);
            let expires = observed + sound.memory_ticks();
            if event.flags & (GAME_EVENT_SOURCE_SILENT | GAME_EVENT_SOURCE_SPECTATOR) != 0
                || event.source.is_some_and(|(id, _)| {
                    id == mob.id() || mob.has_indirect_passenger(id) || mob.vehicle() == Some(id)
                })
            {
                continue;
            }
            let source = event.source.map(|source| {
                hearing_source(source, |id| {
                    entities
                        .with_entity(world, id, |e| {
                            if e.view().is_some_and(|v| {
                                v.kind & (moddedmc_api::entities::ENTITY_LIVING | ENTITY_PLAYER)
                                    != 0
                            }) {
                                return None;
                            }
                            let owner = crate::combat::projectile_owner_in_world(world, e)?;
                            entities
                                .with_entity(world, owner, |e| Some((e.id(), mobs.uuid(e)?)))
                                .flatten()
                        })
                        .flatten()
                })
            });
            if source.is_some_and(|(id, _)| {
                id == mob.id() || mob.has_indirect_passenger(id) || mob.vehicle() == Some(id)
            }) {
                continue;
            }
            let (player, ignored, recognized, seen) = source
                .and_then(|(id, _)| {
                    entities.with_entity(world, id, |e| {
                        let contact = visual_contact(mob, e);
                        (
                            e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0),
                            mobs.game_mode(e) == Some(3),
                            contact.is_some_and(|c| c.recognized),
                            contact.is_some(),
                        )
                    })
                })
                .unwrap_or((false, false, false, false));
            if ignored {
                continue;
            }
            let d = distance(ear, event.position);
            let blocked = d > 0.75
                && world
                    .raycast(
                        ear,
                        flight::add(
                            ear,
                            flight::offset(event.position, ear).map(|v| v * (d - 0.75) / d),
                        ),
                        Some(mob.id()),
                    )
                    .is_none_or(|(block, _)| block.is_some());
            let c = confidence(
                loudness,
                range,
                d,
                sound == Sound::Step && event.flags & GAME_EVENT_SOURCE_SNEAKING != 0,
                blocked,
            );
            if c < f64::from(0.08_f32) {
                continue;
            }
            let ambient_accepted = memory(mob.id(), |m| {
                if m.heard.is_some_and(|(at, until, old)| {
                    observed < at
                        || (observed < until && observed.saturating_sub(at) < 10 && old > c)
                }) {
                    return false;
                }
                m.heard = Some((observed, expires, c));
                true
            });
            let wet = mob.water_contact().is_some_and(|(wet, _, _)| wet);
            let alert = if !player {
                sound.dangerous() && c >= 0.12
            } else if !aggressive(name, mob) {
                sound.dangerous() && c >= 0.18
            } else {
                d <= 24.0
                    && c >= match sound {
                        Sound::Splash if wet => 0.09,
                        Sound::Step | Sound::Splash => 0.16,
                        Sound::Block | Sound::Teleport => 0.14,
                        _ => 0.10,
                    }
            };
            let source_uuid = source
                .filter(|_| sound != Sound::Projectile || recognized)
                .map(|(_, uuid)| uuid);
            let projectile_impact = event.kind.trim_start_matches("minecraft:")
                == "projectile_land"
                && mob.body().is_some_and(|body| {
                    let horizontal = (body.max[0] - body.min[0]).max(6.0);
                    let extent = [horizontal, 4.0, horizontal];
                    (0..3).all(|i| {
                        event.position[i] >= body.min[i] - extent[i]
                            && event.position[i] <= body.max[i] + extent[i]
                    })
                });
            let remembered_origin = projectile_impact
                && event.source.is_some_and(|(id, uuid)| {
                    if memory(mob.id(), |m| m.projectiles.contains_key(&uuid)) {
                        return true;
                    }
                    entities
                        .with_entity(world, id, |p| {
                            let (state, Some(view), Some(source)) = (
                                p.perception_state(),
                                p.view(),
                                projectile_source(world, mob, p),
                            ) else {
                                return false;
                            };
                            if !state.map_or_else(
                                || p.is_projectile().unwrap_or(false),
                                |s| s.projectile,
                            ) || sleeping
                                || !forward(mob).is_some_and(|direction| {
                                    vision_profile(mob).contains(
                                        ear,
                                        direction,
                                        view.position,
                                        false,
                                    )
                                })
                                || !world
                                    .raycast(ear, view.position, Some(mob.id()))
                                    .is_some_and(|(block, _)| block.is_none())
                            {
                                return false;
                            }
                            let previous = previous_projectile_position(
                                view.position,
                                view.motion,
                                projectile_history(p, state),
                            );
                            let velocity =
                                projectile_impact_velocity(view.position, previous, view.motion);
                            if flight::length_squared(velocity) < 0.0001 {
                                return false;
                            }
                            remember_projectile(
                                mob,
                                uuid,
                                source,
                                previous,
                                view.position,
                                velocity,
                            );
                            true
                        })
                        .unwrap_or(false)
                });
            if projectile_impact && let Some(source) = source_uuid {
                let projectile = event
                    .source
                    .filter(|(_, uuid)| *uuid != source)
                    .map(|(_, uuid)| uuid);
                memory(mob.id(), |m| m.projectile_pressure(source, projectile, now));
            }
            let recent_attacker = source.is_some_and(|(id, _)| {
                mobs.last_hurt_by_mob(mob)
                    .is_some_and(|(attacker, _)| attacker == id)
            });
            let threatening = source.is_some_and(|(id, uuid)| {
                ai_api.target(mob) == Some(id)
                    || recent_attacker
                    || memory(mob.id(), |m| {
                        m.projectile_threat
                            .is_some_and(|(source, until)| source == uuid && now < until)
                    })
            });
            let multiplier = if ambient_accepted {
                memory(mob.id(), |m| {
                    m.familiarity(
                        source_uuid,
                        observed,
                        matches!(sound, Sound::Step | Sound::Splash | Sound::Impact),
                        threatening,
                    )
                })
            } else {
                1.0
            };
            // DragonSleepComponent ignores the owner and creative/spectator players.
            // Keep those observations available to the other sensory behaviours.
            let ignore_sleep = source.is_some_and(|(id, uuid)| {
                taming::owner(mob) == Some(uuid)
                    || entities.with_entity(world, id, |e| matches!(mobs.game_mode(e), Some(1 | 3)))
                        == Some(true)
            });
            let disturbed = ambient_accepted
                && !ignore_sleep
                && resting_for_disturbance(roost::sleep_clip(mob.id()))
                && !alert
                && memory(mob.id(), |m| {
                    m.disturb(now, sound.disturbance(c, wet) * multiplier)
                });
            if (ambient_accepted && alert && !ignore_sleep) || disturbed {
                roost::wake(mob, false, 400);
            }
            let at = heard_position(event.position, c);
            let hostile = source.is_some_and(|(id, _)| ai_api.target(mob) == Some(id))
                || (player && aggressive(name, mob));
            memory(mob.id(), |m| {
                if ambient_accepted {
                    m.remember_attention(sound, source_uuid, at, c, threatening, observed);
                }
                if remembered_origin {
                    return;
                }
                let target_source = source
                    .filter(|(id, uuid)| {
                        ai_api.target(mob) == Some(*id)
                            || (ai_api.target(mob).is_none()
                                && m.target_track.is_some_and(|t| {
                                    t.active(now) && t.evidence.source == Some(*uuid)
                                }))
                    })
                    .and(source_uuid);
                let target_accepted = target_source.is_some_and(|uuid| {
                    if m.heard_target.is_some_and(|(_, time, until, old)| {
                        observed < time
                            || (observed < until && observed.saturating_sub(time) < 10 && old > c)
                    }) {
                        return false;
                    }
                    m.heard_target = Some((uuid, observed, expires, c));
                    true
                });
                if target_accepted {
                    m.observe_target(
                        Track {
                            source: target_source,
                            at,
                            kind: Some(sound),
                            observed,
                            expires,
                            confidence: c,
                            hostile: true,
                            assess_until: now,
                        },
                        false,
                    );
                } else if ai_api.target(mob).is_none()
                    && audible_investigation(
                        sound,
                        investigate,
                        c,
                        seen,
                        recent_attacker,
                        source_uuid.is_some(),
                    )
                {
                    m.remember_track(Track {
                        source: source_uuid,
                        at,
                        kind: Some(sound),
                        observed,
                        expires: observed + investigation_ttl(mob, at),
                        confidence: c,
                        hostile,
                        assess_until: now,
                    });
                }
            });
        }
    }
    if let Some(id) = ai_api.target(mob) {
        let observation = entities
            .with_entity(world, id, |target| {
                let body = target.body()?;
                Some((
                    mobs.uuid(target)?,
                    std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5),
                    visible(world, mob, target),
                    abilities::enemy(world, mob, target),
                ))
            })
            .flatten();
        if let Some((uuid, at, true, true)) = observation {
            let contacts = (name == "cindervane")
                .then(|| world.game_time())
                .flatten()
                .map(|tick| {
                    let opponents = combat_contacts(id, uuid, mounted, |source| {
                        mobs.by_uuid(world, &source).and_then(|rider| {
                            entities.with_entity(world, rider, |e| recognizes(mob, e))
                        }) == Some(true)
                    });
                    (tick, opponents)
                });
            memory(mob.id(), |m| {
                if let Some((tick, opponents)) = contacts {
                    for opponent in opponents {
                        m.cindervane.contact(opponent, tick);
                    }
                }
                m.observe_target(
                    Track {
                        source: Some(uuid),
                        at,
                        kind: None,
                        observed: now,
                        expires: now + TARGET_TRACK_TICKS,
                        confidence: 1.0,
                        hostile: true,
                        assess_until: now,
                    },
                    true,
                );
            });
        } else {
            let keep = memory(mob.id(), |m| {
                if let Some((uuid, _, _, valid)) = observation
                    && (!valid
                        || m.target_track
                            .is_some_and(|t| t.evidence.source != Some(uuid)))
                {
                    m.forget_target(m.target_track.map_or(Some(uuid), |t| t.evidence.source));
                }
                m.lose_target(now);
                observation.is_some_and(|(uuid, _, _, valid)| {
                    valid
                        && m.last_sight.is_some_and(|(seen, tick)| {
                            seen == uuid && now.saturating_sub(tick) < RECENT_SIGHT_TICKS
                        })
                })
            });
            let committed_burrow = name == "volitans"
                && observation.is_some_and(|(_, _, _, valid)| valid)
                && crate::combat_volitans::committed_burrow(mob);
            if !keep && !committed_burrow && !crate::combat::holding(mob, id) {
                // The host target is the live combat binding. The UUID and
                // evidence remain in target_track for non-omniscient pursuit.
                crate::senses::set_combat_target(ai_api, world, mob, None);
            }
        }
    } else {
        memory(mob.id(), |m| m.lose_target(now));
    }
    let retained = memory(mob.id(), |m| m.target_track.filter(|t| t.active(now)));
    if ai_api.target(mob).is_none()
        && free(mob)
        && !rescue_active(mob.id())
        && let Some(target) = retained
    {
        let resolved = target
            .evidence
            .source
            .and_then(|uuid| mobs.by_uuid(world, &uuid));
        if let Some(id) = resolved
            && let Some((valid, recognized, body)) = entities.with_entity(world, id, |e| {
                (
                    abilities::enemy(world, mob, e),
                    recognizes(mob, e),
                    e.body(),
                )
            })
        {
            if !valid {
                memory(mob.id(), |m| m.forget_target(target.evidence.source));
            } else if recognized && let Some(body) = body {
                crate::senses::set_combat_target(ai_api, world, mob, Some(id));
                let at = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
                memory(mob.id(), |m| {
                    m.observe_target(
                        Track {
                            at,
                            observed: now,
                            ..target.evidence
                        },
                        true,
                    );
                });
            }
        }
        if ai_api.target(mob).is_none() && target.searchable(now) {
            let mut evidence = target.evidence;
            evidence.expires = evidence.observed + investigation_ttl(mob, evidence.at);
            if now < evidence.expires {
                memory(mob.id(), |m| {
                    if m.target_track.is_some() {
                        m.remember_track(evidence);
                    }
                });
            }
        }
    }
    memory(mob.id(), |m| {
        if m.track.is_some_and(|t| t.expires <= now) {
            m.track = None;
        }
    });
    if ai_api.target(mob).is_none()
        && free(mob)
        && let Some((uuid, until)) = memory(mob.id(), |m| m.projectile_threat)
        && now < until
        && let Some(id) = mobs.by_uuid(world, &uuid)
        && entities
            .with_entity(world, id, |e| {
                abilities::enemy(world, mob, e) && recognizes(mob, e)
            })
            .unwrap_or(false)
    {
        crate::senses::set_combat_target(ai_api, world, mob, Some(id));
        memory(mob.id(), |m| m.projectile_threat = None);
    }
    if ai_api.target(mob).is_none()
        && free(mob)
        && let Some(track) = memory(mob.id(), |m| m.track)
        && track.hostile
        && let Some(id) = track.source.and_then(|uuid| mobs.by_uuid(world, &uuid))
        && entities
            .with_entity(world, id, |e| {
                abilities::enemy(world, mob, e) && recognizes(mob, e)
            })
            .unwrap_or(false)
    {
        crate::senses::set_combat_target(ai_api, world, mob, Some(id));
    }
    if ai_api.target(mob).is_none()
        && free(mob)
        && let Some(at) = memory(mob.id(), |m| {
            m.attention
                .filter(|a| now < a.expires && m.track.is_none())
                .map(|a| a.at)
                .or_else(|| {
                    m.contacts
                        .values()
                        .filter(|c| c.clear && !c.recognized && c.awareness >= 0.2)
                        .max_by(|a, b| a.awareness.total_cmp(&b.awareness))
                        .map(|c| c.at)
                })
        })
    {
        ai_api.look_at(mob, at);
    }
    if ai_api.target(mob).is_none()
        && free(mob)
        && now.is_multiple_of(10)
        && matches!(name, "cindervane" | "raevyx" | "ignivorus" | "volitans")
        && mobs.active_raid(world, mob) == Some(true)
    {
        let range = mob
            .attribute_value("minecraft:follow_range")
            .unwrap_or(32.0);
        let candidate = entities
            .entities_matching(
                world,
                view.position.map(|v| v - range),
                view.position.map(|v| v + range),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::abi::ENTITY_NON_LIVING
                    | moddedmc_api::abi::ENTITY_IS_PLAYER,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |e| {
                        if mobs.raid_member(world, e) != Some(true)
                            || !abilities::enemy(world, mob, e)
                            || !recognizes(mob, e)
                        {
                            return None;
                        }
                        let d = distance(view.position, e.view()?.position);
                        (d <= range).then_some((id, d))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = candidate {
            crate::senses::set_combat_target(ai_api, world, mob, Some(id));
        }
    }
    let Some(assessment_ticks) = scent_assessment_ticks(name) else {
        return;
    };
    if ai_api.target(mob).is_some()
        || !can_investigate(mob)
        || crate::breed::in_love(mob)
        || crate::combat::active_attack(mob).is_some()
        || !memory(mob.id(), |m| m.track.is_none() && now >= m.scent_next)
    {
        return;
    }
    memory(mob.id(), |m| m.scent_next = now + 20);
    let Some(body) = mob.body() else {
        return;
    };
    let horizontal = (18.0 + (body.max[0] - body.min[0]) * 2.0).clamp(20.0, 30.0);
    let vertical = (6.0 + (body.max[1] - body.min[1]) * 0.75).clamp(8.0, 14.0);
    let extent = [horizontal, vertical, horizontal];
    let hungry = crate::config::gameplay("hungerDecayEnabled") && hunger::level(mob) <= 60;
    let wild_aggression = aggressive(name, mob);
    let candidate = entities
        .entities_matching(
            world,
            std::array::from_fn(|i| body.min[i] - extent[i]),
            std::array::from_fn(|i| body.max[i] + extent[i]),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |e| {
                    let v = e.view()?;
                    let player = v.kind & ENTITY_PLAYER != 0;
                    let prey = hungry && hunt::tagged_prey(name, e);
                    let [dx, _, dz] = flight::offset(v.position, view.position);
                    let d = distance(view.position, v.position);
                    (dx.hypot(dz) <= horizontal
                        && (prey || (player && wild_aggression))
                        && abilities::enemy(world, mob, e)
                        && !ai_api.can_see(mob, e)
                        && mobs.uuid(e).is_some_and(|uuid| {
                            memory(mob.id(), |m| {
                                m.familiarity
                                    .get(&uuid)
                                    .is_none_or(|(_, _, next)| now >= *next)
                            })
                        }))
                    .then(|| (mobs.uuid(e), v.position, d, player))
                    .and_then(|(uuid, at, d, hostile)| Some((uuid?, at, d, hostile)))
                })
                .flatten()
        })
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((uuid, at, d, hostile)) = candidate {
        let fraction = (d / horizontal).clamp(0.0, 1.0);
        let wet = mob.water_contact().map_or_else(
            || crate::swim_route::wet(world, view.position),
            |(body, eyes, _)| body || eyes,
        );
        let assessment = if wet { 0 } else { assessment_ticks };
        let assess_until = now + assessment;
        memory(mob.id(), |m| {
            m.scent_next = now + 240 + ai::random(161);
            let at = estimate_scent(
                at,
                1.5 + fraction * 4.5,
                [(); 3].map(|()| random_fraction()),
            );
            let confidence = 0.85 - fraction * 0.5;
            m.familiarity(Some(uuid), now, true, false);
            m.remember_attention(Sound::Scent, Some(uuid), at, confidence, false, now);
            m.track = Some(Track {
                source: Some(uuid),
                at,
                kind: Some(Sound::Scent),
                observed: now,
                expires: assess_until + investigation_ttl(mob, at),
                confidence,
                hostile,
                assess_until,
            });
        });
    }
}

pub(crate) fn assessment_clip(mob: Entity<'_>, name: &str) -> Option<&'static str> {
    (scent_assessment_ticks(name).is_some()
        && free(mob)
        && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none())
        && memory(mob.id(), |m| {
            m.track.is_some_and(|t| tick_count() < t.assess_until)
        }))
    .then_some("investigating")
}

pub fn investigate(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    let track = memory(mob.id(), |m| m.track);
    let now = tick_count();
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            ai.target(mob).is_none()
                && free(mob)
                && !memory(mob.id(), |m| m.rescue.is_some())
                && track.is_some_and(|t| t.expires > now && (t.hostile || can_investigate(mob)))
        }
        goal_phase::TICK => {
            if let Some(track) = track {
                if now < track.assess_until {
                    ai.look_at(mob, track.at);
                    ai.stop(mob);
                    return false;
                }
                if let Some(id) = track.source.and_then(|uuid| mobs.by_uuid(world, &uuid))
                    && entities
                        .with_entity(world, id, |e| {
                            recognizes(mob, e)
                                && (!track.hostile || abilities::enemy(world, mob, e))
                        })
                        .unwrap_or(false)
                {
                    if track.hostile {
                        crate::senses::set_combat_target(ai, world, mob, Some(id));
                    }
                    memory(mob.id(), |m| m.track = None);
                    return false;
                }
                let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0;
                let aerial = !view.on_ground
                    && !wet
                    && mobs
                        .kind(mob)
                        .is_some_and(|k| rescue_supported(k.trim_start_matches("saintsdragons:")));
                let width = mob.body().map_or(2.0, |b| b.max[0] - b.min[0]);
                let reach = if track.hostile && !aerial && !wet {
                    1.5
                } else {
                    (width * 0.75).max(2.0)
                };
                let state = memory(mob.id(), |m| {
                    m.searched.retain(|(_, _, until)| now < *until);
                    if m.searched.iter().any(|(at, observed, _)| {
                        track.observed <= *observed && distance(*at, track.at) <= reach
                    }) {
                        m.finish_search(track);
                        return None;
                    }
                    let state = m.investigation.get_or_insert(Investigation {
                        observed: track.observed,
                        origin: track.at,
                        direction: (track.at[2] - view.position[2])
                            .atan2(track.at[0] - view.position[0]),
                        aerial,
                        arrived: None,
                    });
                    if state.observed != track.observed && distance(state.origin, track.at) > 1.0 {
                        *state = Investigation {
                            observed: track.observed,
                            origin: track.at,
                            direction: (track.at[2] - view.position[2])
                                .atan2(track.at[0] - view.position[0]),
                            aerial,
                            arrived: None,
                        };
                    }
                    if state.arrived.is_none() && distance(view.position, state.origin) <= reach {
                        state.arrived = Some(now);
                    }
                    Some(*state)
                });
                let Some(state) = state else {
                    return false;
                };
                let mut destination = state.origin;
                let mut speed = if track.hostile { 1.25 } else { 0.85 };
                if let Some(arrived) = state.arrived {
                    let elapsed = now.saturating_sub(arrived);
                    let limit = if state.aerial {
                        120
                    } else if track.hostile && !wet {
                        100
                    } else {
                        60
                    };
                    if elapsed >= limit {
                        memory(mob.id(), |m| {
                            m.finish_search(track);
                            m.searched.push((state.origin, track.observed, now + 600));
                            if m.searched.len() > 4 {
                                m.searched.remove(0);
                            }
                        });
                        return false;
                    }
                    let radius = if state.aerial {
                        (width * 1.5).max(6.0)
                    } else {
                        (width * 1.25).clamp(4.0, 8.0)
                    };
                    if state.aerial || (track.hostile && !wet) {
                        let angle = state.direction
                            + if state.aerial {
                                (elapsed / 40 + 1) as f64 * std::f64::consts::FRAC_PI_2
                            } else {
                                match elapsed / 40 {
                                    0 => 0.0,
                                    1 => std::f64::consts::FRAC_PI_2,
                                    _ => -std::f64::consts::FRAC_PI_2,
                                }
                            };
                        destination = flight::add(
                            state.origin,
                            [
                                angle.cos() * radius,
                                if state.aerial { 2.0 } else { 0.0 },
                                angle.sin() * radius,
                            ],
                        );
                        if state.aerial {
                            speed = 1.5;
                        }
                    } else {
                        let angle = (now % 40) as f64 * std::f64::consts::TAU / 40.0;
                        ai.stop(mob);
                        ai.look_at(
                            mob,
                            flight::add(state.origin, [angle.cos() * 4.0, 1.0, angle.sin() * 4.0]),
                        );
                        return false;
                    }
                }
                ai.look_at(mob, destination);
                if state.aerial && aerial {
                    fly_towards(
                        world,
                        mob,
                        destination,
                        if state.arrived.is_some() {
                            speed
                        } else {
                            3.0_f64.max(speed)
                        },
                    );
                } else if wet && crate::swim_route::chase(world, mob, view, destination, speed) {
                    // Swimming uses the same routed pursuit controller as combat.
                } else if now.is_multiple_of(10) {
                    ai.walk_to(mob, destination, speed);
                }
            }
            false
        }
        goal_phase::STOP => {
            let aerial = memory(mob.id(), |m| {
                m.investigation.take().is_some_and(|s| s.aerial)
            });
            if aerial {
                release_goal_flight(mob);
                if !view.on_ground && !rescue_active(mob.id()) {
                    flight::released(mob);
                }
            }
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

fn fly_towards(world: World<'_>, mob: Entity<'_>, destination: [f64; 3], speed: f64) {
    let (Some(view), Some(body), Some(mobs)) = (mob.view(), mob.body(), MOBS.get()) else {
        return;
    };
    let waypoint = crate::flight_route::waypoint(world, mob, view.position, destination, false);
    let delta = flight::offset(waypoint, view.position);
    let step = (speed
        * mob
            .attribute_value("minecraft:flying_speed")
            .unwrap_or(0.25))
    .clamp(0.2, 1.4);
    let scale = step / flight::length_squared(delta).sqrt().max(step);
    let desired = delta.map(|v| v * scale);
    let motion = std::array::from_fn(|i| view.motion[i] + (desired[i] - view.motion[i]) * 0.2);
    mobs.set_no_gravity(mob, true);
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_ON_GROUND,
        on_ground: false,
        motion: if mob.can_move_by(motion) && flight::clear_body(world, body, motion) {
            motion
        } else {
            crate::flight_route::blocked(mob.id());
            [0.0; 3]
        },
        ..Default::default()
    });
}

// Rider travel handles flight itself. Retire the AI route and its persistent
// gravity override even if water prevents the rider from inheriting flight.
fn release_goal_flight(mob: Entity<'_>) {
    crate::flight_route::forget(mob.id());
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, false);
    }
}

pub(crate) fn take_mount_flight(mob: Entity<'_>) -> bool {
    let aerial = memory(mob.id(), Memory::take_mount_flight);
    if aerial {
        release_goal_flight(mob);
    }
    aerial
}

pub fn rescue_active(id: i32) -> bool {
    memory(id, |m| m.rescue.is_some())
}

fn rescue_profile(name: &str) -> Option<(f64, f64, f64)> {
    Some(match name {
        "raevyx" => (4.5, 1.5, 1.75),
        "cindervane" => (5.0, 1.5, 1.75),
        "ignivorus" => (3.8, 2.5, 3.0),
        "volitans" => (4.2, 2.0, 2.5),
        _ => return None,
    })
}

pub fn rescue_supported(name: &str) -> bool {
    rescue_profile(name).is_some()
}

// canRespond uses canTakeoff, not the combat AI's launch corridor check.
fn rescue_launch_eligible(kind: &str, grounded: bool, aerial: bool, lava: bool) -> bool {
    aerial || grounded || (kind == "saintsdragons:volitans" && lava)
}

fn rescue_eligible(mob: Entity<'_>) -> bool {
    let Some(kind) = MOBS.get().and_then(|m| m.kind(mob)) else {
        return false;
    };
    let (blocked, combat_aerial) = match kind {
        "saintsdragons:raevyx" => crate::combat_raevyx::rescue_state(mob),
        "saintsdragons:ignivorus" => crate::combat_ignivorus::rescue_state(mob),
        "saintsdragons:volitans" => crate::combat_volitans::rescue_state(mob),
        _ => (
            crate::combat::active_attack(mob).is_some() || crate::combat::flexing(mob),
            crate::combat::cindervane_combat_air(mob),
        ),
    };
    let (water, submerged, lava) = mob.water_contact().unwrap_or_default();
    free(mob)
        && rescue_supported(kind.trim_start_matches("saintsdragons:"))
        && taming::rescue_eligible(mob)
        && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER == 0
        && !water
        && !submerged
        && !blocked
        && !crate::rider_flight::landing_locked(mob.id(), tick_count())
        && mob.view().is_some_and(|v| {
            rescue_launch_eligible(
                kind,
                v.on_ground,
                flight::active(mob.id()) || combat_aerial || rescue_active(mob.id()),
                lava,
            )
        })
}

fn dangerous_fall(world: World<'_>, player: Entity<'_>) -> bool {
    let (Some(view), Some(state)) = (player.view(), player.player_fall_state()) else {
        return false;
    };
    if !state.falling
        || state.distance < 1.5
        || state.movement[1] > -0.12
        || player.water_contact().is_some_and(|(wet, _, _)| wet)
    {
        return false;
    }
    let Some(&fluid_geometry) = crate::FLUID_GEOMETRY.get() else {
        return false;
    };
    let from = view.position;
    let [x, y, z] = from;
    let to = [x, y - 96.0, z];
    let Some((block, _)) = world.raycast(from, to, Some(player.id())) else {
        return false;
    };
    let mut landing = match block {
        Some(block) => {
            let Some(shapes) = world.collision_shape(block) else {
                return false;
            };
            let [local_x, local_z] = [x - f64::from(block.x), z - f64::from(block.z)];
            let base = f64::from(block.y);
            let Some(top) = shapes
                .iter()
                .filter(|shape| {
                    (shape.min[0]..=shape.max[0]).contains(&local_x)
                        && (shape.min[2]..=shape.max[2]).contains(&local_z)
                        && base + shape.min[1] <= y
                })
                .map(|shape| (base + shape.max[1]).min(y))
                .max_by(f64::total_cmp)
            else {
                return false;
            };
            let Some(fluid) = world.fluid_id(block) else {
                return false;
            };
            Some((top, rescue_water(&fluid)))
        }
        None => None,
    };
    // A nearer fluid surface wins over the collider. A solid waterlogged
    // hit still counts as water, even when its collider wins the ray.
    let Some((min_y, max_y)) = moddedmc_api::worldgen_lookup::require()
        .ok()
        .and_then(|lookup| lookup.height_bounds(world))
    else {
        return false;
    };
    let bottom = block
        .map_or(to[1].floor() as i32, |block| block.y)
        .max(min_y);
    let column = flight::cell(from);
    for y in (bottom..=column.y.min(max_y - 1)).rev() {
        let pos = moddedmc_api::Pos { y, ..column };
        let Some(fluid) = world.fluid_id(pos) else {
            return false;
        };
        if fluid != "minecraft:empty"
            && let Some(hit) = fluid_geometry.clip(world, pos, from, to)
            && landing.is_none_or(|(surface, _)| hit[1] >= surface)
        {
            landing = Some((hit[1], rescue_water(&fluid)));
            break;
        }
    }
    rescue_drop_allows(y, landing)
}

fn rescue_water(fluid: &str) -> bool {
    matches!(fluid, "minecraft:water" | "minecraft:flowing_water")
}

fn rescue_drop_allows(start_y: f64, landing: Option<(f64, bool)>) -> bool {
    landing.is_none_or(|(surface, water)| !water && start_y - surface >= 20.0)
}

pub fn rescue(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase == goal_phase::STOP {
        stop_rescue(mob);
        return false;
    }
    let (Some(mobs), Some(entities), Some(ai), Some(view)) =
        (MOBS.get(), ENTITIES.get(), MOB_AI.get(), mob.view())
    else {
        return false;
    };
    let Some((speed, horizontal, vertical)) = mobs
        .kind(mob)
        .and_then(|k| rescue_profile(k.trim_start_matches("saintsdragons:")))
    else {
        return false;
    };
    let Some(owner) = taming::owner(mob) else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return false;
    };
    entities
        .with_entity(world, id, |player| {
            let (Some(p), Some(state)) = (player.view(), player.player_fall_state()) else {
                return false;
            };
            let d = distance(view.position, p.position);
            if phase == goal_phase::CAN_START {
                if !rescue_eligible(mob) || d > 256.0 || !dangerous_fall(world, player) {
                    return false;
                }
                let better = entities
                    .entities_matching(
                        world,
                        p.position.map(|v| v - 256.0),
                        p.position.map(|v| v + 256.0),
                        mob.id(),
                        moddedmc_api::entities::ENTITY_HANGING
                            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                            | moddedmc_api::abi::ENTITY_NON_LIVING
                            | moddedmc_api::abi::ENTITY_IS_PLAYER,
                    )
                    .into_iter()
                    .any(|other| {
                        entities
                            .with_entity(world, other, |e| {
                                if taming::owner(e) != Some(owner) || !rescue_eligible(e) {
                                    return false;
                                }
                                e.view().is_some_and(|v| {
                                    let gap = distance(v.position, p.position).powi(2);
                                    let own = d.powi(2);
                                    gap <= 256.0 * 256.0
                                        && (gap + 0.0001 < own
                                            || ((gap - own).abs() <= 0.0001 && e.id() < mob.id()))
                                })
                            })
                            .unwrap_or(false)
                    });
                return !better;
            }
            // A running goal can tick again before the next selector pass.
            // A catch already erased its target and handed movement to the rider.
            if matches!(phase, goal_phase::CONTINUE | goal_phase::TICK) {
                let mounted = player.vehicle().is_some() || !mobs.passengers(mob).is_empty();
                if !memory(mob.id(), |m| m.can_intercept(owner, mounted)) {
                    return false;
                }
            }
            if phase == goal_phase::CONTINUE {
                return player.flags() & ENTITY_ALIVE != 0
                    && !p.on_ground
                    && !player.water_contact().is_some_and(|(wet, _, _)| wet)
                    && player.player_fall_flying() != Some(true)
                    && !matches!(mobs.game_mode(player), Some(1 | 3))
                    && d <= 256.0
                    && taming::order_name(mob) == "wander";
            }
            if phase == goal_phase::START {
                memory(mob.id(), |m| {
                    m.rescue = Some(owner);
                    m.intercept = None;
                });
                roost::wake(mob, true, 400);
                ai.stop(mob);
                flight::forget(mob.id());
                mobs.set_no_gravity(mob, true);
                mob.change(&EntityChange {
                    mask: SET_ON_GROUND,
                    on_ground: false,
                    ..Default::default()
                });
            } else if phase == goal_phase::TICK {
                let (Some(body), Some(rider)) = (mob.body(), player.body()) else {
                    return false;
                };
                let margin = [horizontal, vertical, horizontal];
                let intersects = catch_intersects(body.min, body.max, rider.min, rider.max, margin);
                if intersects && player.start_riding(mob.id(), true) {
                    let flying = take_mount_flight(mob);
                    if mobs.kind(mob) == Some("saintsdragons:ignivorus") {
                        crate::rider_flight::mount_ignivorus(mob.id(), player.id(), flying);
                    }
                    player.reset_fall_distance();
                    player.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: [0.0; 3],
                        ..Default::default()
                    });
                    mob.reset_fall_distance();
                    ai.stop(mob);
                    return false;
                }
                let now = tick_count();
                let intercept = memory(mob.id(), |m| {
                    if let Some((at, until)) = m.intercept
                        && now < until
                    {
                        return at;
                    }
                    let lead = (d / 2.0).clamp(1.5, 12.0);
                    let mut at = std::array::from_fn(|i| p.position[i] + state.movement[i] * lead);
                    at[1] -= 0.04 * lead * lead + (body.max[1] - body.min[1]) * 0.65;
                    if let Some((bottom, _)) = moddedmc_api::worldgen_lookup::require()
                        .ok()
                        .and_then(|lookup| lookup.height_bounds(world))
                    {
                        at[1] = at[1].max(f64::from(bottom) + 1.0);
                    }
                    m.intercept = Some((at, now + 3));
                    at
                });
                ai.look_at(mob, p.position);
                // AUTO becomes an arrival-braking flight request once the rescue sets flying.
                let (motion, _) = crate::combat::air::route_motion(
                    world,
                    mob,
                    view,
                    intercept,
                    speed
                        * mob
                            .attribute_value("minecraft:flying_speed")
                            .unwrap_or(0.25),
                    true,
                    false,
                    0.0,
                    crate::flight_route::AirPurpose::Track,
                );
                mobs.set_no_gravity(mob, true);
                mob.reset_fall_distance();
                mob.change(&EntityChange {
                    mask: SET_MOTION | SET_ON_GROUND,
                    on_ground: false,
                    motion,
                    ..Default::default()
                });
            }
            false
        })
        .unwrap_or(false)
}

// DragonRescueFallingOwnerBehaviour.java:112-148,197-214.
// A catch already handed off movement. Only an unmounted abort resumes AI flight.
fn stop_rescue(mob: Entity<'_>) {
    if !memory(mob.id(), Memory::clear_rescue) {
        return;
    }
    release_goal_flight(mob);
    if let Some(mobs) = MOBS.get()
        && mobs.passengers(mob).is_empty()
    {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        if mob.view().is_some_and(|v| !v.on_ground) {
            flight::released(mob);
        }
    }
}

/// Rescue catches require actual overlap with the inflated dragon box.
fn catch_intersects(
    min: [f64; 3],
    max: [f64; 3],
    rider_min: [f64; 3],
    rider_max: [f64; 3],
    margin: [f64; 3],
) -> bool {
    (0..3).all(|i| min[i] - margin[i] < rider_max[i] && max[i] + margin[i] > rider_min[i])
}

/// Snapshot recent observations without retaining the memory lock across
/// world lookups or the species-specific target checks.
pub(crate) fn sylvestria_observations(id: i32) -> Vec<([u8; 16], [f64; 3])> {
    let now = tick_count();
    memory(id, |m| {
        m.contacts
            .iter()
            .filter(|(_, c)| c.seen != 0 && now.saturating_sub(c.seen) <= 80)
            .map(|(&uuid, c)| (uuid, c.at))
            .collect()
    })
}

pub(crate) fn sylvestria_projectile(id: i32) -> Option<(u64, [f64; 3])> {
    memory(id, |m| m.projectile_debug.map(|p| (p.tick, p.origin)))
}

#[cfg(test)]
mod defense_tests {
    use super::*;

    #[test]
    fn cindervane_owner_events_use_world_time_and_expire_after_tick_100() {
        let now = i64::from(i32::MAX) + 10_000;
        let mut last = [None; 2];
        let owner = [7; 16];
        let mut poll = |hurt, attack| {
            poll_cindervane_owner(&mut last, owner, now, 64.0, 64.0, [hurt, attack], |_| {
                Some(64.0)
            })
        };
        // Neither a future hit nor a stale owner attack may displace retaliation.
        assert_eq!(poll(None, Some((2, now - 101))), None);
        assert_eq!(poll(Some((1, now + 1)), Some((2, now - 101))), None);
        assert_eq!(poll(Some((1, now - 101)), Some((2, now + 1))), None);
        let hurt = Some((1, now - 100));
        let attack = Some((2, now - 100));
        assert_eq!(
            poll(hurt, attack),
            Some(OwnerDefense {
                target: 1,
                hurt: true,
                age: 100,
            })
        );
        // Each channel consumes a timestamp once, even if the target changes.
        assert_eq!(
            poll(Some((3, now - 100)), attack),
            Some(OwnerDefense {
                target: 2,
                hurt: false,
                age: 100,
            })
        );
        assert_eq!(poll(hurt, attack), None);
        assert_eq!(poll(Some((1, now - 101)), Some((2, now))).unwrap().age, 0);
    }

    #[test]
    fn cindervane_checks_both_ranges_before_consuming_owner_events() {
        let mut last = [None; 2];
        let mut poll = |owner, distance, target_distance| {
            poll_cindervane_owner(
                &mut last,
                [owner; 16],
                105,
                distance,
                64.0,
                [Some((1, 100)), Some((2, 103))],
                |id| if id == 1 { target_distance } else { Some(60.0) },
            )
        };
        assert_eq!(poll(7, 64.01, Some(8.0)), None);
        assert_eq!(poll(7, 64.0, Some(64.01)).unwrap().target, 2);
        assert_eq!(poll(7, 64.0, None), None);
        assert_eq!(poll(7, 64.0, Some(64.0)).unwrap().target, 1);
        assert_eq!(poll(7, 64.0, Some(64.0)), None);
        // Switching owners resets both channels, including the unselected one.
        assert_eq!(poll(8, 20.0, Some(8.0)).unwrap().target, 1);
        assert_eq!(poll(7, 20.0, None).unwrap().target, 2);
    }

    #[test]
    fn cindervane_refreshes_the_mount_and_only_its_recognized_rider() {
        let mount = [1; 16];
        let rider = [2; 16];
        for (binding, recognized, keep_rider) in [
            (Some((rider, 9)), true, true),
            (Some((rider, 9)), false, false),
            (Some((rider, 8)), true, false),
            (Some((mount, 9)), true, false),
            (None, true, false),
        ] {
            let mut hits = crate::combat::encounters::Encounters::default();
            hits.record(mount, 10, 1.0, 0.25);
            hits.record(rider, 10, 4.0, 0.25);
            for opponent in combat_contacts(9, mount, binding, |source| {
                assert_eq!(binding, Some((rider, 9)));
                assert_eq!(source, rider);
                recognized
            }) {
                hits.contact(opponent, 110);
            }
            let scores = hits.scan(1_810, true, false).unwrap();
            assert_eq!(scores.strongest(None, |id, _| Some(id)), None);
            let retained = |uuid| scores.remembered(|id| (id == uuid).then_some((id, 5.0)));
            assert_eq!(retained(mount), Some(mount));
            assert_eq!(retained(rider), keep_rider.then_some(rider));
            assert!(hits.scan(1_910, true, false).is_none());
        }
    }

    #[test]
    fn cindervane_rider_contact_changes_recency_without_granting_the_mount_a_hit() {
        let mount = [1; 16];
        let rider = [2; 16];
        let rival = [3; 16];
        for recognized in [false, true] {
            let mut hits = crate::combat::encounters::Encounters::default();
            hits.record(rider, 0, 4.0, 0.25);
            hits.record(rival, 24, 1.0, 0.25);
            for opponent in combat_contacts(9, mount, Some((rider, 9)), |_| recognized) {
                hits.contact(opponent, 166);
            }
            let scores = hits.scan(180, true, false).unwrap();
            assert_eq!(scores.strongest(None, |id, _| Some(id)), None);
            let winner = scores.remembered(|id| {
                assert_ne!(id, mount);
                Some((id, 11.0))
            });
            assert_eq!(winner, Some(if recognized { rider } else { rival }));
        }
    }

    #[test]
    fn cindervane_mount_stops_pursuit_but_preserves_the_encounter() {
        let attacker = [7; 16];
        let mut m = Memory {
            mounted_target: Some((attacker, 9)),
            ground_target: Some(GroundTarget {
                id: 9,
                priority: 4,
                committed_until: 50,
            }),
            last_sight: Some((attacker, 10)),
            ..Default::default()
        };
        m.cindervane.record(attacker, 10, 6.0, 0.5);
        m.cindervane.acquired();
        m.clear_pursuit();
        assert!(m.mounted_target.is_none() && m.ground_target.is_none() && m.last_sight.is_none());
        let scores = m.cindervane.scan(12, false, false).unwrap();
        assert_eq!(scores.strongest(None, |id, _| Some(id)), Some(attacker));
        let scores = m.cindervane.scan(111, false, false).unwrap();
        assert_eq!(scores.remembered(|id| Some((id, 5.0))), Some(attacker));
        m.clear_combat();
        assert!(m.cindervane.scan(112, true, false).is_none());
    }

    #[test]
    fn mount_inherits_only_aerial_investigations_before_combat_memory_clears() {
        for aerial in [false, true] {
            let mut m = Memory {
                investigation: Some(Investigation {
                    observed: 10,
                    origin: [1.0; 3],
                    direction: 0.0,
                    aerial,
                    arrived: None,
                }),
                ..Default::default()
            };
            assert_eq!(m.take_mount_flight(), aerial);
            assert!(m.investigation.is_none());
            m.clear_combat();
            assert!(!m.take_mount_flight());
        }
    }

    #[test]
    fn rescue_handoff_prevents_interception_before_the_next_selector_pass() {
        let owner = [7; 16];
        let mut m = Memory {
            rescue: Some(owner),
            intercept: Some(([1.0; 3], 13)),
            ..Default::default()
        };
        assert!(m.can_intercept(owner, false));
        assert!(!m.can_intercept(owner, true));
        assert!(!m.can_intercept([8; 16], false));
        assert!(m.take_mount_flight());
        assert!(m.intercept.is_none());
        assert!(!m.can_intercept(owner, false));
        assert!(!m.clear_rescue()); // A delayed STOP must leave rider travel alone.
    }

    #[test]
    fn cindervane_keeps_one_combat_lead_for_an_unseen_villager() {
        let mut m = Memory::default();
        let mut retaliation = Retaliation::default();
        let vision = Vision::for_species("cindervane");
        let villager = [6; 16];
        let at = [5.5, -1.0, 0.0];
        let seen = vision.contains([0.0; 3], [-1.0, 0.0, 0.0], at, true);
        assert!(!seen);
        let age = retaliation.poll(20, 21).unwrap();
        m.observe_combat_hit(Track::combat(villager, at, 121, age, 160), 121, seen, true);
        m.lose_target(122);
        assert!(m.last_sight.is_none());
        let lead = m.track.unwrap();
        assert_eq!(lead.source, Some(villager));
        assert_eq!(lead.at, at);
        assert_eq!(lead.observed, 120);
        assert!(lead.hostile);
        assert_eq!(retaliation.poll(20, 22), None);

        // Turning towards the remembered position allows real sight to take over.
        assert!(vision.contains([0.0; 3], [1.0, 0.0, 0.0], at, false));
        m.observe_target(Track::combat(villager, at, 125, 0, 160), true);
        assert_eq!(m.last_sight, Some((villager, 125)));
        assert!(m.track.is_none());
    }

    #[test]
    fn volitans_retaliation_survives_missed_sight_without_granting_sight() {
        let mut m = Memory::default();
        let source = [7; 16];
        // A high attacker ten blocks ahead, with the head pitched down or up.
        let at = [0.0, 24.0, 10.0];
        let in_cone = |pitch: f64| {
            let (sin, cos) = pitch.to_radians().sin_cos();
            Vision::for_species("volitans").contains([0.0; 3], [0.0, -sin, cos], at, true)
        };
        assert!(!in_cone(58.0));
        let hit = Track::combat(source, at, 103, 3, 300);
        m.observe_combat_hit(hit, 103, in_cone(58.0), true);
        for now in 104..=116 {
            m.lose_target(now);
        }
        assert!(m.last_sight.is_none());
        let track = m.target_track.unwrap();
        assert_eq!(track.evidence.source, Some(source));
        assert_eq!(track.evidence.observed, 100);
        assert!(track.searchable(116));
        assert!(!track.searchable(340));
        let lead = m.track.unwrap();
        assert_eq!(lead.kind, Some(Sound::Combat));
        assert!(lead.hostile);
        assert_eq!(lead.at, at);
        assert_eq!(lead.expires, 400);

        assert!(in_cone(-58.0));
        m.observe_combat_hit(
            Track::combat(source, at, 117, 2, 300),
            117,
            in_cone(-58.0),
            false,
        );
        m.lose_target(118);
        assert_eq!(m.last_sight, Some((source, 117)));
        assert!(m.track.is_none());
    }

    #[test]
    fn volitans_burrow_needs_a_matching_recent_melee_hit_in_contact_reach() {
        const MOB: i32 = i32::MIN + 3783;
        let hurt = (7, 20);
        let contact = |target, event, tick, min| {
            volitans_melee_contact(MOB, target, event, tick, || {
                let body = EntityBody {
                    min: [-1.0; 3],
                    max: [1.0; 3],
                    ..Default::default()
                };
                let other = EntityBody {
                    min,
                    max: min.map(|x| x + 1.0),
                    ..Default::default()
                };
                Some((body, other))
            })
        };
        let near = [0.0, 0.0, -4.99];
        assert!(!contact(7, hurt, 20, near));
        record_accepted_hit(MOB, hurt, true);
        assert!(!contact(7, hurt, 20, near));
        record_accepted_hit(MOB, hurt, false);
        assert!(contact(7, hurt, 20, near));
        assert!(contact(7, hurt, 50, near));
        assert!(!contact(7, hurt, 51, near));
        assert!(!contact(7, hurt, 19, near));
        assert!(!contact(8, hurt, 20, near));
        assert!(!contact(7, (7, 21), 21, near));
        assert!(!contact(7, hurt, 20, [0.0, 0.0, -5.0]));
        assert!(!contact(7, hurt, 20, [0.0, 4.0, 0.0]));
        record_accepted_hit(MOB, hurt, true);
        assert!(!contact(7, hurt, 20, near));
        forget(MOB);
    }

    #[test]
    fn volitans_rejected_second_shot_cannot_expose_the_first_shooter() {
        const MOB: i32 = i32::MIN;
        let hurt = (7, 20);
        let bearing = |shot, tick| {
            memory(MOB, |m| {
                m.stego_projectile = Some(([shot; 16], tick, [1.0, 0.0, 0.0], 0.65));
            })
        };
        bearing(1, 100);
        record_accepted_hit(MOB, hurt, true);
        let choice = |event, now| retaliation_choice(MOB, event, now, |_| false);
        assert_eq!(choice(hurt, 100), None);
        bearing(2, 101); // Rejected damage only changes the traced bearing.
        assert_eq!(choice(hurt, 102), None);
        assert_eq!(retaliation_choice(MOB, hurt, 102, |id| id == 7), Some(7));
        assert_eq!(choice((8, 20), 102), Some(8));
        assert_eq!(choice((7, 21), 102), Some(7));
        assert_eq!(choice(hurt, 181), None);
        assert_eq!(choice(hurt, 182), Some(7));
        assert!(memory(MOB, |m| m.target_track.is_none() && m.track.is_none()));
        // An accepted melee hit by the same attacker in the same tick supersedes the shot.
        record_accepted_hit(MOB, hurt, false);
        assert_eq!(choice(hurt, 102), Some(7));
        forget(MOB);
    }

    #[test]
    fn volitans_target_change_displaces_only_an_unrelated_investigation() {
        let hit = Track::combat([7; 16], [10.0; 3], 103, 3, 200);
        for (changed, source, replace) in [
            (true, None, true),
            (true, Some([8; 16]), true),
            (true, hit.source, false),
            (false, Some([8; 16]), false),
        ] {
            let explosion = Track {
                source,
                at: [2.0; 3],
                kind: Some(Sound::Explosion),
                observed: 99, // Higher priority within the 20-tick grace period.
                ..hit
            };
            let mut m = Memory {
                track: Some(explosion),
                investigation: Some(Investigation {
                    observed: explosion.observed,
                    origin: explosion.at,
                    direction: 0.0,
                    aerial: false,
                    arrived: None,
                }),
                heard_target: Some(([8; 16], 99, 219, 1.0)),
                ..Default::default()
            };
            m.observe_combat_hit(hit, 103, false, changed);
            assert_eq!(m.heard_target.is_none(), changed);
            assert_eq!(m.investigation.is_none(), replace);
            assert_eq!(
                m.track.unwrap().at,
                if replace { hit.at } else { explosion.at }
            );
            assert_eq!(m.target_track.unwrap().evidence.source, hit.source);
        }
    }

    #[test]
    fn hidden_defense_expires_without_poll_refresh_and_preserves_owner_priority() {
        let threat = |priority, stamp| UnseenDefense {
            source: [priority; 16],
            priority,
            expires: stamp + LOST_TARGET_LIMIT_TICKS,
        };
        let mut m = Memory::default();
        assert_eq!(
            m.pending_defense(0, Some(threat(2, 0))).unwrap().source,
            [2; 16]
        );
        assert_eq!(
            m.pending_defense(1, Some(threat(0, 1))).unwrap().source,
            [0; 16]
        );
        assert_eq!(
            m.pending_defense(2, Some(threat(1, 2))).unwrap().source,
            [0; 16]
        );
        assert!(m.pending_defense(240, None).is_some());
        assert!(m.pending_defense(241, None).is_none());
        m.pending_defense(242, Some(threat(2, 242)));
        m.clear_combat();
        assert!(m.pending_defense(243, None).is_none());
    }
}
