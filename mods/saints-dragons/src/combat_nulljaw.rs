//! Nulljaw bite, shulker hunting and coordinated aerial attack runs (0.9.88).

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_BODY_YAW,
        SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::goal_phase,
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, abilities, flight, hunger, taming};

pub const TARGETING: u64 = 160;
pub const COMBAT: u64 = 161;
const KIND: &str = "saintsdragons:nulljaw";
const WIDTH: f64 = 1.2;
const FOLLOW: f64 = 48.0;
const FLIGHT: f64 = 0.42;
const BITE_STARTUP: u64 = 5;
const BITE_DURATION: u64 = 17;
const BITE_COOLDOWN: u64 = 12;
const GLOBAL_RECOVERY: u64 = 10;

type Point = [f64; 3];
type Uuid = [u8; 16];
type GroupKey = (Uuid, Uuid);

#[derive(Default)]
struct Brain {
    last_hurt: Option<i32>,
    next_scan: u64,
    group: Option<(GroupKey, Uuid)>,
    formation_leader: Option<Uuid>,
    bite: Option<Bite>,
    ready: u64,
    teleport_ready: u64,
    global_ready: u64,
    eat_until: u64,
    projectile: Option<i32>,
    next_projectile_scan: u64,
    projectile_track: ProjectileTrack,
    movement: MovementTrack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoveMode {
    Formation(GroupKey, Phase),
    Projectile(i32),
}

#[derive(Default)]
struct MovementTrack {
    mode: Option<MoveMode>,
    waypoint: Option<Point>,
    refresh_at: u64,
}

impl MovementTrack {
    fn select(
        &mut self,
        now: u64,
        mode: MoveMode,
        candidate: Point,
        visible_projectile: bool,
        path_finished: bool,
    ) -> Point {
        let (interval, threshold) = match mode {
            MoveMode::Formation(_, phase) => (
                match phase {
                    Phase::Orbit => 8,
                    Phase::Stage | Phase::Egress => 5,
                    Phase::Dive => 2,
                },
                16.0,
            ),
            MoveMode::Projectile(_) => (5, 9.0),
        };
        if self.mode != Some(mode)
            || visible_projectile
            || path_finished
            || now >= self.refresh_at
            || self
                .waypoint
                .is_none_or(|last| distance2(last, candidate) >= threshold)
        {
            self.mode = Some(mode);
            self.waypoint = Some(candidate);
            self.refresh_at = now + if visible_projectile { 0 } else { interval };
        }
        self.waypoint.unwrap_or(candidate)
    }
}

#[derive(Default)]
struct ProjectileTrack {
    id: Option<i32>,
    last_position: Option<Point>,
    velocity: Point,
}

impl ProjectileTrack {
    fn sample(&mut self, id: i32, position: Point, reported: Point) -> Point {
        if self.id != Some(id) {
            self.id = Some(id);
            self.last_position = None;
            self.velocity = reported;
        }
        let observed = self
            .last_position
            .map_or(reported, |last| flight::offset(position, last));
        self.last_position = Some(position);
        let sample = flight::add(scale(reported, 0.7), scale(observed, 0.3));
        self.velocity = if flight::length_squared(self.velocity) < 1.0e-6 {
            sample
        } else {
            flight::add(scale(self.velocity, 0.65), scale(sample, 0.35))
        };
        self.velocity
    }
}

#[derive(Clone, Copy)]
struct Bite {
    start: u64,
    applied: bool,
}

impl Brain {
    fn clear_projectile(&mut self) {
        self.projectile = None;
        self.projectile_track = ProjectileTrack::default();
    }

    fn binder_blocked(&self, now: u64) -> bool {
        self.bite.is_some() || self.teleport_ready.saturating_sub(now) > TELEPORT_COOLDOWN
    }

    fn begin_bite(&mut self, now: u64) -> bool {
        if self.bite.is_some() || now < self.ready || now < self.global_ready {
            return false;
        }
        self.bite = Some(Bite {
            start: now,
            applied: false,
        });
        true
    }

    fn can_teleport(&self, now: u64) -> bool {
        self.bite.is_none() && now >= self.teleport_ready && now >= self.global_ready
    }

    /// An accepted instant ACTIVE section completes on the next ability tick;
    /// the combat handler installs its cooldowns on the following tick.
    fn begin_teleport(&mut self, now: u64, distance: Option<f64>) -> Option<f64> {
        if !self.can_teleport(now) {
            return None;
        }
        let distance = distance?;
        self.teleport_ready = now + 2 + TELEPORT_COOLDOWN;
        self.global_ready = now + 2 + GLOBAL_RECOVERY;
        Some(distance)
    }

    /// DragonAbility ticks independently of tactical combat. Finish the full
    /// track even after a target change, and apply the active hit just once.
    fn advance_bite(&mut self, now: u64) -> bool {
        let Some(bite) = self.bite.as_mut() else {
            return false;
        };
        let age = now.saturating_sub(bite.start);
        if age >= BITE_DURATION {
            self.ready = bite.start + BITE_DURATION + 1 + BITE_COOLDOWN;
            self.global_ready = bite.start + BITE_DURATION + 1 + GLOBAL_RECOVERY;
            self.bite = None;
            return false;
        }
        if (BITE_STARTUP..BITE_STARTUP + 2).contains(&age) && !bite.applied {
            bite.applied = true;
            return true;
        }
        false
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BiteVictims {
    Direct(i32),
    Sweep,
    None,
}

/// NulljawBiteAbility.findTargets reads the passenger and target at the active
/// section rather than retaining the target from startup.
fn bite_victims(mounted: bool, target: Option<i32>) -> BiteVictims {
    if mounted {
        BiteVictims::Sweep
    } else {
        target.map_or(BiteVictims::None, BiteVictims::Direct)
    }
}

/// The direct AI strike additionally uses DragonEntity.canTarget; the mounted
/// sweep only requires a living, attackable, non-allied entity.
fn bite_target_allowed(direct: bool, attackable: bool, allied: bool, mode: Option<i32>) -> bool {
    attackable && !allied && (!direct || !matches!(mode, Some(1 | 3)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Orbit,
    Stage,
    Dive,
    Egress,
}

/// NulljawTacticalCombatBehaviour.java:157-160,309-315 passes these
/// multipliers to AsyncFlightMovementExecutor.java:52,137, which reads
/// the live flying speed (Nulljaw.java:1281-1283).
fn pack_combat_speed(phase: Phase, flight_speed: f64) -> f64 {
    flight_speed
        * match phase {
            Phase::Orbit => 0.9,
            Phase::Stage => 1.1,
            Phase::Dive => 1.4,
            Phase::Egress => 1.3,
        }
}

struct Run {
    phase: Phase,
    start: u64,
    direction: Point,
    bite: Option<u64>,
    exit: Option<Point>,
}

#[derive(Default)]
struct Group {
    members: Vec<Uuid>,
    runs: HashMap<Uuid, Run>,
    next_membership_refresh: u64,
    next_attack: u64,
    next_slot: usize,
    wave: usize,
    seen: u64,
}

#[derive(Default)]
struct State {
    brains: HashMap<i32, Brain>,
    groups: HashMap<GroupKey, Group>,
}

// Transient combat state, as in the Java coordinator and Cindervane combat.
static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = state.as_ref() else {
        return serde_json::Value::Null;
    };
    let Some(brain) = state.brains.get(&mob.id()) else {
        return serde_json::Value::Null;
    };
    let now = moddedmc_api::tick_count();
    let run = brain
        .group
        .and_then(|(key, uuid)| state.groups.get(&key)?.runs.get(&uuid));
    serde_json::json!({
        "ability":brain.bite.map(|_|"bite"),"age":brain.bite.map(|bite| now.saturating_sub(bite.start)),
        "cooldowns":{"bite":brain.ready.saturating_sub(now),"teleport":brain.teleport_ready.saturating_sub(now)},
        "decision":brain.next_scan.saturating_sub(now),"projectile":brain.projectile,
        "phase":run.map(|r| format!("{:?}",r.phase))
    })
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default())
}

fn brain<T>(id: i32, f: impl FnOnce(&mut Brain) -> T) -> T {
    state(|s| f(s.brains.entry(id).or_default()))
}

fn scale(v: Point, n: f64) -> Point {
    v.map(|x| x * n)
}
fn distance2(a: Point, b: Point) -> f64 {
    flight::length_squared(flight::offset(a, b))
}
fn follow_range_squared(attribute: Option<f64>) -> f64 {
    attribute.unwrap_or(FOLLOW).max(16.0).powi(2)
}
fn radial(angle: f64) -> Point {
    [angle.cos(), 0.0, angle.sin()]
}

const CLOAK_DATA: &str = "saintsdragons:nulljaw_cloak";
const INVISIBILITY: &str = "minecraft:invisibility";
const CLOAK_DURATION: i32 = 6000;
const TELEPORT_COOLDOWN: u64 = 40;

fn cloak_duration(configured: f64) -> i32 {
    configured.round().clamp(1.0, 72000.0) as i32
}

#[derive(Deserialize, Serialize)]
struct Cloak {
    remaining: i32,
    rider: fastnbt::IntArray,
}

impl Cloak {
    fn new(uuid: [u8; 16], duration: i32) -> Self {
        Self {
            remaining: duration,
            rider: fastnbt::IntArray::new(
                uuid.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| i32::from_be_bytes(*bytes))
                    .collect(),
            ),
        }
    }

    fn load(mob: Entity<'_>) -> Option<Self> {
        let cloak: Self = fastnbt::from_bytes(&mob.data(CLOAK_DATA)?).ok()?;
        (cloak.remaining > 0 && cloak.rider.len() == 4).then_some(cloak)
    }

    fn uuid(&self) -> [u8; 16] {
        let mut uuid = [0; 16];
        for (bytes, value) in uuid
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.rider.iter())
        {
            bytes.copy_from_slice(&value.to_be_bytes());
        }
        uuid
    }
}

/// Nulljaw.deactivateCloak: remove the effect from both participants, even
/// when the recorded rider has already dismounted.
fn deactivate_cloak(world: World<'_>, mob: Entity<'_>, cloak: &Cloak) {
    mob.remove_effect(INVISIBILITY);
    if let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get())
        && let Some(id) = mobs.by_uuid(world, &cloak.uuid())
    {
        entities.with_entity(world, id, |rider| {
            if rider.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0) {
                rider.remove_effect(INVISIBILITY);
            }
        });
    }
    mob.set_data(CLOAK_DATA, &[]);
}

/// Nulljaw.tickCloak: validate the recorded controlling owner and count loaded ticks.
pub fn cloaked(mob: Entity<'_>) -> bool {
    Cloak::load(mob).is_some()
}

pub fn cloak_tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(mut cloak), Some(mobs), Some(entities)) =
        (Cloak::load(mob), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    let uuid = cloak.uuid();
    let rider = mobs.passengers(mob).first().copied().filter(|&id| {
        entities.with_entity(world, id, |e| {
            e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0) && mobs.uuid(e) == Some(uuid)
        }) == Some(true)
    });
    cloak.remaining -= 1;
    if let Some(rider) = rider
        && cloak.remaining > 0
        && taming::owner(mob) == Some(uuid)
    {
        // Nulljaw.tickCloak restores a removed effect immediately; its icon
        // remains visible while its particles are suppressed.
        if let Some(effects) = EFFECTS.get() {
            if effects.has_effect(mob, INVISIBILITY) == Some(false) {
                effects.add_effect_with_flags(
                    mob,
                    INVISIBILITY,
                    cloak.remaining,
                    0,
                    false,
                    false,
                    true,
                );
            }
            entities.with_entity(world, rider, |e| {
                if effects.has_effect(e, INVISIBILITY) == Some(false) {
                    effects.add_effect_with_flags(
                        e,
                        INVISIBILITY,
                        cloak.remaining,
                        0,
                        false,
                        false,
                        true,
                    );
                }
            });
        }
        if let Ok(nbt) = fastnbt::to_bytes(&cloak) {
            mob.set_data(CLOAK_DATA, &nbt);
        }
    } else {
        deactivate_cloak(world, mob, &cloak);
    }
}

fn controlling_rider(mob: Entity<'_>, player: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && player.vehicle() == Some(mob.id())
        && MOBS.get().is_some_and(|m| {
            m.passengers(mob).first() == Some(&player.id())
                && if taming::is_tamed(mob) {
                    taming::is_owner(mob, player)
                } else {
                    matches!(m.game_mode(player), Some(1 | 3))
                }
        })
}

/// Nulljaw.toggleCloak: secondary press toggles configured invisibility.
fn toggle_cloak(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
    let duration = cloak_duration(crate::dragon_config::extra(
        "nulljaw",
        "invisibility_duration_ticks",
        f64::from(CLOAK_DURATION),
    ));
    if let Some(cloak) = Cloak::load(mob) {
        deactivate_cloak(world, mob, &cloak);
    } else if let Some(uuid) = MOBS.get().and_then(|m| m.uuid(player))
        && let Ok(nbt) = fastnbt::to_bytes(&Cloak::new(uuid, duration))
        && mob.set_data(CLOAK_DATA, &nbt)
        && let Some(effects) = EFFECTS.get()
    {
        effects.add_effect_with_flags(mob, INVISIBILITY, duration, 0, false, false, true);
        effects.add_effect_with_flags(player, INVISIBILITY, duration, 0, false, false, true);
    }
}

fn direction(yaw: f32, pitch: f32) -> Point {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

/// The last uninterrupted safe half-block sample, at least one block away.
fn teleport_distance(mut clear: impl FnMut(f64) -> bool) -> Option<f64> {
    let mut last = None;
    for i in 1..=32 {
        let d = f64::from(i) * 0.5;
        if !clear(d) {
            break;
        }
        if d >= 1.0 {
            last = Some(d);
        }
    }
    last
}

/// Nulljaw.java:989-1027,1048,1066: flight uses the full mounted shell;
/// forward teleport alone deflates it by 1e-4 before checking clearance.
fn shell_bounds(at: Point, width: f64, height: f64, teleport: bool) -> (Point, Point) {
    let inset = if teleport { 1.0e-4 } else { 0.0 };
    let half = width * 0.5 - inset;
    (
        flight::add(at, [-half, -1.65 + inset, -half]),
        flight::add(at, [half, height - inset, half]),
    )
}

pub(crate) fn clear_shell(mob: Entity<'_>, at: Point, teleport: bool) -> bool {
    let Some(body) = mob.body() else { return false };
    let (min, max) = shell_bounds(
        at,
        body.max[0] - body.min[0],
        body.max[1] - body.min[1],
        teleport,
    );
    mob.collision_box_clear(at, min, max) == Some(true)
}

/// NulljawForwardTeleportAbility: a valid destination starts the instant ability,
/// even if its final clearance check subsequently fails.
fn forward_teleport(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
    let now = tick_count();
    if !brain(mob.id(), |b| b.can_teleport(now)) {
        return;
    }
    let (Some(view), Some(rider)) = (mob.view(), player.view()) else {
        return;
    };
    let look = direction(rider.yaw, rider.pitch);
    let length_squared = flight::length_squared(look);
    if !length_squared.is_finite() || length_squared < 1.0e-6 {
        return;
    }
    let look = scale(look, length_squared.sqrt().recip());
    let distance =
        teleport_distance(|d| clear_shell(mob, flight::add(view.position, scale(look, d)), true));
    let Some(distance) = brain(mob.id(), |b| b.begin_teleport(now, distance)) else {
        return;
    };
    let destination = flight::add(view.position, scale(look, distance));
    if !clear_shell(mob, destination, true) {
        return;
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    crate::flight_route::forget(mob.id());
    mob.teleport_with_passengers(destination, 128, |silent| {
        crate::visuals::teleport_body(world, mob, destination);
        if let Some(effects) = EFFECTS.get() {
            effects.emit_game_event(world, "minecraft:teleport", view.position, Some(mob.id()));
            if !silent {
                for at in [view.position, destination] {
                    effects.play_sound(
                        world,
                        at,
                        "minecraft:entity.enderman.teleport",
                        SOUND_NEUTRAL,
                        1.0,
                        1.0,
                    );
                }
            }
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
enum RiderAbility {
    Teleport,
    Cloak,
    Bite,
}

fn rider_ability(action: &str, owner: bool) -> Option<RiderAbility> {
    match action {
        "saintsdragons:ability_primary" => Some(RiderAbility::Teleport),
        "saintsdragons:ability_secondary" if owner => Some(RiderAbility::Cloak),
        "moddedmc:mounted_attack" => Some(RiderAbility::Bite),
        _ => None,
    }
}

pub fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    if phase != moddedmc_api::player_actions::ACTION_PRESSED || !controlling_rider(mob, player) {
        return;
    }
    match rider_ability(action, taming::is_owner(mob, player)) {
        Some(RiderAbility::Teleport) => forward_teleport(world, mob, player),
        Some(RiderAbility::Cloak) => {
            toggle_cloak(world, mob, player);
        }
        Some(RiderAbility::Bite) => {
            start_bite(world, mob, tick_count());
        }
        None => {}
    }
}

/// Ability progression is independent of movement goals, including after
/// mounting, dismounting or losing an autonomous target during startup.
pub fn ability_tick(world: World<'_>, mob: Entity<'_>) {
    cloak_tick(world, mob);
    if mob.flags() & ENTITY_ALIVE != 0 && brain(mob.id(), |b| b.bite.is_some()) {
        bite_tick(world, mob, tick_count());
    }
}

pub fn death(world: World<'_>, mob: Entity<'_>) {
    if MOBS.get().and_then(|m| m.kind(mob)) != Some(KIND) {
        return;
    }
    if let Some(cloak) = Cloak::load(mob) {
        deactivate_cloak(world, mob, &cloak);
    }
    state(|s| {
        leave(s, mob.id());
        s.brains.remove(&mob.id());
    });
    crate::flight_route::forget(mob.id());
}

fn eligible(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && mob.vehicle().is_none()
        && taming::order_name(mob) != "stay"
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
}

// Nulljaw.java:804-823,872-883: retaliation admission is independent of
// autonomous movement (including the stay order and mounted state).
fn retaliation_allowed(juvenile: bool, valid_attacker: bool) -> bool {
    !juvenile && valid_attacker
}

pub(crate) fn can_bind(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0 && !brain(mob.id(), |b| b.binder_blocked(tick_count()))
}

fn enemy(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    abilities::enemy(world, mob, other)
        && target_admitted(
            false,
            other.is_attackable(),
            abilities::impact_ally(world, mob, other),
        )
}

fn target_admitted(retaliation: bool, attackable: Option<bool>, allied: bool) -> bool {
    !allied && (retaliation || attackable != Some(false))
}

fn retaliation_enemy(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    abilities::enemy(world, mob, other)
        && target_admitted(
            true,
            other.is_attackable(),
            abilities::impact_ally(world, mob, other),
        )
        && MOBS.get().is_some_and(|m| {
            m.kind(other) != Some(KIND)
                && !(taming::owner(mob).is_some() && taming::owner(mob) == taming::owner(other))
        })
}

fn near(world: World<'_>, at: Point, radius: f64, except: i32) -> Vec<i32> {
    ENTITIES.get().map_or_else(Vec::new, |e| {
        e.entities_in(
            world,
            at.map(|v| v - radius),
            at.map(|v| v + radius),
            except,
        )
    })
}

/// Conservative loaded-block ray test (the host has no entity sensing raycast).
fn visible(world: World<'_>, from: Point, to: Point) -> bool {
    let delta = flight::offset(to, from);
    let steps = (flight::length_squared(delta).sqrt() * 4.0).ceil() as usize;
    (1..steps).all(|i| {
        world
            .collision_shape(flight::cell(flight::add(
                from,
                scale(delta, i as f64 / steps as f64),
            )))
            .is_some_and(|shape| shape.is_empty())
    })
}

fn leave(s: &mut State, id: i32) {
    if let Some((key, uuid)) = s.brains.entry(id).or_default().group.take()
        && let Some(group) = s.groups.get_mut(&key)
    {
        group.members.retain(|&member| member != uuid);
        if group.runs.remove(&uuid).is_some() && group.runs.is_empty() {
            group.next_attack = tick_count() + 32 + group.members.len().max(1) as u64 * 5;
        }
        if group.members.is_empty() {
            s.groups.remove(&key);
        }
    }
}

fn assign(s: &mut State, id: i32, uuid: Uuid, key: GroupKey, now: u64) {
    if s.brains.entry(id).or_default().group != Some((key, uuid)) {
        leave(s, id);
        s.brains.entry(id).or_default().group = Some((key, uuid));
    }
    s.groups.entry(key).or_insert_with(|| Group {
        next_attack: now + 20,
        ..Group::default()
    });
}

/// Java refreshes the formation around the target, not by observing which
/// members have happened to run their combat goal recently.
fn formation_members(
    world: World<'_>,
    mob: Entity<'_>,
    target: i32,
    target_body: moddedmc_api::entities::EntityBody,
    leader: Uuid,
    own_uuid: Uuid,
) -> Vec<Uuid> {
    let mut candidates = vec![own_uuid];
    let (Some(entities), Some(mobs), Some(ai)) = (ENTITIES.get(), MOBS.get(), MOB_AI.get()) else {
        return candidates;
    };
    let radius = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(FOLLOW)
        .max(28.0);
    for id in entities.entities_in(
        world,
        target_body.min.map(|v| v - radius),
        target_body.max.map(|v| v + radius),
        mob.id(),
    ) {
        if state(|s| s.brains.get(&id).and_then(|b| b.formation_leader)) != Some(leader) {
            continue;
        }
        if let Some(Some(uuid)) = entities.with_entity(world, id, |e| {
            (mobs.kind(e) == Some(KIND)
                && e.flags() & ENTITY_ALIVE != 0
                && !crate::eggs::is_juvenile(e)
                && mobs.passengers(e).is_empty()
                && ai.target(e) == Some(target))
            .then(|| mobs.uuid(e))
            .flatten()
        }) {
            candidates.push(uuid);
        }
    }
    candidates
}

/// Nulljaw.alertNearbyNulljaws: a wild dragon alerts squads of at most four;
/// a tamed dragon retaliates alone.
fn retaliate(world: World<'_>, mob: Entity<'_>, attacker: i32, at: Point) {
    let (Some(entities), Some(mobs), Some(ai)) = (ENTITIES.get(), MOBS.get(), MOB_AI.get()) else {
        return;
    };
    if !retaliation_allowed(
        crate::eggs::is_juvenile(mob),
        entities
            .with_entity(world, attacker, |e| retaliation_enemy(world, mob, e))
            .unwrap_or(false),
    ) {
        return;
    }
    let mut responders = vec![(mobs.uuid(mob).unwrap_or_default(), mob.id())];
    if !taming::is_tamed(mob) {
        let (min, max) = mob.body().map_or_else(
            || (at.map(|v| v - 28.0), at.map(|v| v + 28.0)),
            |body| (body.min.map(|v| v - 28.0), body.max.map(|v| v + 28.0)),
        );
        for id in entities.entities_in(world, min, max, mob.id()) {
            if let Some(Some(uuid)) = entities.with_entity(world, id, |e| {
                (mobs.kind(e) == Some(KIND)
                    && e.flags() & ENTITY_ALIVE != 0
                    && !crate::eggs::is_juvenile(e)
                    && !taming::is_tamed(e)
                    && entities
                        .with_entity(world, attacker, |a| retaliation_enemy(world, e, a))
                        .unwrap_or(false))
                .then(|| mobs.uuid(e))
                .flatten()
            }) {
                responders.push((uuid, id));
            }
        }
    }
    responders.sort_unstable();
    for squad in responders.chunks(4) {
        let leader = crate::nulljaw_pack::combat_leader(world, squad);
        let Some((leader_uuid, _)) = squad.iter().find(|(_, id)| *id == leader) else {
            continue;
        };
        for &(_, id) in squad {
            entities.with_entity(world, id, |e| {
                crate::senses::set_combat_target(ai, world, e, Some(attacker))
            });
            brain(id, |b| b.formation_leader = Some(*leader_uuid));
        }
    }
}

/// Nulljaw.hurt alerts the pack synchronously after an accepted living attacker hit.
pub fn damage_accepted(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let Some((attacker, _)) = ai.damage_source() else {
        return;
    };
    if attacker < 0
        || entities.with_entity(world, attacker, |e| {
            e.view()
                .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_LIVING != 0)
        }) != Some(true)
    {
        return;
    }
    if let Some((_, timestamp)) = ai.last_hurt_by(mob) {
        brain(mob.id(), |b| b.last_hurt = Some(timestamp));
    }
    retaliate(world, mob, attacker, view.position);
}

/// NulljawTargetingBehaviour: assigned targets, retaliation and visible shulkers.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return false;
    };
    if !eligible(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        return false;
    }
    if let Some((attacker, timestamp)) = ai.last_hurt_by(mob)
        && brain(mob.id(), |b| {
            b.last_hurt.replace(timestamp) != Some(timestamp)
        })
    {
        retaliate(world, mob, attacker, view.position);
    }
    if let Some(id) = ai.target(mob) {
        let range = follow_range_squared(mob.attribute_value("minecraft:follow_range"));
        if entities
            .with_entity(world, id, |e| {
                enemy(world, mob, e)
                    && e.view()
                        .is_some_and(|v| distance2(v.position, view.position) <= range)
            })
            .unwrap_or(false)
        {
            return false;
        }
        crate::senses::set_combat_target(ai, world, mob, None);
        state(|s| leave(s, mob.id()));
    }
    let now = tick_count();
    if !brain(mob.id(), |b| {
        if now < b.next_scan {
            return false;
        }
        b.next_scan = now + 11;
        true
    }) {
        return false;
    }
    let nearest = near(world, view.position, 16.0, mob.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |e| {
                    let v = e.view()?;
                    let d = distance2(v.position, view.position);
                    (e.type_id().trim_start_matches("minecraft:") == "shulker"
                        && enemy(world, mob, e)
                        && d <= 256.0
                        && crate::senses::recognizes(mob, e))
                    .then_some((id, d))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = nearest {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
    }
    false
}

impl Group {
    fn refresh_members(&mut self, mut candidates: Vec<Uuid>, now: u64) {
        candidates.sort_unstable();
        candidates.dedup();
        let was_empty = self.members.is_empty();
        self.members = candidates.into_iter().take(4).collect();
        self.runs.retain(|id, _| self.members.contains(id));
        self.next_membership_refresh = now + 10;
        if was_empty && self.members.len() == 1 {
            self.next_attack = now;
        }
    }

    fn directive(
        &mut self,
        id: Uuid,
        now: u64,
        at: Point,
        center: Point,
        angle: f64,
    ) -> (Phase, Point, bool) {
        self.seen = now;
        let member_count = self.members.len();
        let member_slot = self.members.iter().position(|&m| m == id);
        let count = member_slot.map_or(1, |_| member_count);
        let slot = member_slot.unwrap_or(0);
        let slot_angle =
            |n: usize, size: usize| angle + n as f64 * std::f64::consts::TAU / size as f64;
        if member_count > 0 && self.runs.is_empty() && now >= self.next_attack {
            let primary = self.next_slot % member_count;
            self.next_slot += 1;
            let mut launch = |n: usize, delay: u64| {
                if let Some(&member) = self.members.get(n) {
                    self.runs.insert(
                        member,
                        Run {
                            phase: Phase::Stage,
                            start: now + delay,
                            direction: radial(slot_angle(n, member_count)),
                            bite: None,
                            exit: None,
                        },
                    );
                }
            };
            launch(primary, 0);
            if member_count >= 3 && self.wave.is_multiple_of(2) {
                launch((primary + member_count / 2) % member_count, 6);
            }
            self.wave += 1;
        }
        if let Some(run) = self.runs.get_mut(&id)
            && now >= run.start
        {
            if run.phase == Phase::Stage {
                let stage = flight::add(
                    flight::add(center, scale(run.direction, 10.0)),
                    [0.0, 3.5 + (slot % 2) as f64 * 2.0, 0.0],
                );
                if distance2(at, stage) <= 9.0 || now - run.start >= 55 {
                    run.phase = Phase::Dive;
                    run.start = now;
                } else {
                    return (Phase::Stage, stage, false);
                }
            }
            if run.phase == Phase::Dive {
                if run.bite.is_some_and(|t| now - t >= 7)
                    || (run.bite.is_none() && now - run.start >= 35)
                {
                    run.phase = Phase::Egress;
                    run.start = now;
                    run.exit = Some(flight::add(
                        flight::add(center, scale(run.direction, -11.0)),
                        [0.0, 3.0, 0.0],
                    ));
                } else {
                    return (Phase::Dive, center, run.bite.is_none());
                }
            }
            if let Some(exit) = run.exit
                && distance2(at, exit) > 12.25
                && now - run.start < 55
            {
                return (Phase::Egress, exit, false);
            }
            self.runs.remove(&id);
            if self.runs.is_empty() {
                self.next_attack = now + 32 + member_count.max(1) as u64 * 5;
            }
        }
        let height =
            [2.5, 5.0, 3.75, 6.0][slot % 4] + (now as f64 * 0.08 + slot as f64 * 1.7).sin() * 0.45;
        let point = flight::add(
            flight::add(
                center,
                scale(
                    radial(slot_angle(slot, count)),
                    8.5 + (slot % 2) as f64 * 1.25,
                ),
            ),
            [0.0, height, 0.0],
        );
        (Phase::Orbit, point, false)
    }
}

/// NulljawTacticalCombatBehaviour intercept-time quadratic.
fn intercept_time(relative: Point, velocity: Point, speed: f64) -> f64 {
    let a = flight::length_squared(velocity) - speed * speed;
    let b = 2.0
        * relative
            .iter()
            .zip(velocity)
            .map(|(x, y)| x * y)
            .sum::<f64>();
    let c = flight::length_squared(relative);
    let fallback = c.sqrt() / speed;
    if a.abs() < 1.0e-6 {
        return if b.abs() > 1.0e-6 && -c / b > 0.0 {
            -c / b
        } else {
            fallback
        };
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return fallback;
    }
    [
        (-b - disc.sqrt()) / (2.0 * a),
        (-b + disc.sqrt()) / (2.0 * a),
    ]
    .into_iter()
    .filter(|t| *t > 0.0)
    .min_by(f64::total_cmp)
    .unwrap_or(fallback)
}

fn projectile(world: World<'_>, mob: Entity<'_>, at: Point, now: u64) -> Option<i32> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    let owner = taming::owner(mob).and_then(|uuid| mobs.by_uuid(world, &uuid));
    let Some((owner, owner_at, owner_body)) = owner.and_then(|id| {
        entities
            .with_entity(world, id, |e| {
                let position = e.view()?.position;
                (e.flags() & ENTITY_ALIVE != 0 && distance2(at, position) <= 48.0 * 48.0)
                    .then_some((id, position, e.body()?))
            })
            .flatten()
    }) else {
        brain(mob.id(), |b| b.clear_projectile());
        return None;
    };
    let previous = brain(mob.id(), |b| b.projectile);
    let valid = |id| {
        entities
            .with_entity(world, id, |e| {
                e.type_id().trim_start_matches("minecraft:") == "shulker_bullet"
                    && e.flags() & ENTITY_ALIVE != 0
                    && crate::combat::projectile_owner_in_world(world, e).is_some_and(|shooter| {
                        entities.with_entity(world, shooter, |s| {
                            s.type_id().trim_start_matches("minecraft:") == "shulker"
                        }) == Some(true)
                    })
                    && e.view()
                        .is_some_and(|v| distance2(v.position, owner_at) <= 1600.0)
            })
            .unwrap_or(false)
    };
    if let Some(id) = previous.filter(|&id| valid(id)) {
        return Some(id);
    }
    if !brain(mob.id(), |b| {
        b.clear_projectile();
        if now < b.next_projectile_scan {
            return false;
        }
        b.next_projectile_scan = now + 5;
        true
    }) {
        return None;
    }
    let owner_center = scale(flight::add(owner_body.min, owner_body.max), 0.5);
    let selected = entities
        .entities_matching(
            world,
            owner_body.min.map(|v| v - 32.0),
            owner_body.max.map(|v| v + 32.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            if !valid(id) {
                return None;
            }
            entities
                .with_entity(world, id, |e| {
                    let v = e.view()?;
                    let targeted =
                        crate::combat::projectile_owner_in_world(world, e).is_some_and(|shooter| {
                            entities.with_entity(world, shooter, |s| {
                                MOB_AI.get().and_then(|ai| ai.target(s)) == Some(owner)
                            }) == Some(true)
                        });
                    let delta = flight::offset(owner_center, v.position);
                    (targeted || approaching_owner(delta, v.motion))
                        .then_some((id, distance2(owner_at, v.position)))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id);
    brain(mob.id(), |b| b.projectile = selected);
    selected
}

fn approaching_owner(delta: Point, motion: Point) -> bool {
    flight::length_squared(delta) <= 64.0
        && delta.iter().zip(motion).map(|(x, y)| x * y).sum::<f64>() > 0.0
}

// NulljawTacticalCombatBehaviour.java:83-88: inflate the dragon's box and
// require an intersection with the bullet, excluding face-only contact.
fn projectile_in_eat_reach(own_min: Point, own_max: Point, min: Point, max: Point) -> bool {
    (0..3).all(|i| own_min[i] - 1.25 < max[i] && own_max[i] + 1.25 > min[i])
}

fn sound(world: World<'_>, mob: Entity<'_>, original: &str, fallback: &str) {
    let sound = if cfg!(feature = "original-assets") {
        original
    } else {
        fallback
    };
    crate::audio::moving(world, mob, sound, 1.0, 1.0);
}

fn combat_waypoint(
    mob: Entity<'_>,
    mode: MoveMode,
    candidate: Point,
    now: u64,
    sight: bool,
    at: Point,
) -> Point {
    let (previous, waypoint) = brain(mob.id(), |b| (b.movement.mode, b.movement.waypoint));
    let same_run = match (previous, mode) {
        (Some(MoveMode::Formation(old, _)), MoveMode::Formation(new, _)) => old == new,
        (Some(MoveMode::Projectile(old)), MoveMode::Projectile(new)) => old == new,
        _ => false,
    };
    if !same_run {
        crate::flight_route::forget(mob.id());
    }
    let finished = waypoint.is_some_and(|point| {
        distance2(at, point) <= 1.0 || crate::flight_route::exhausted(mob.id(), point)
    });
    brain(mob.id(), |b| {
        b.movement.select(now, mode, candidate, sight, finished)
    })
}

/// Follow the shared asynchronous flight route for strict-air combat intents.
fn fly(world: World<'_>, mob: Entity<'_>, at: Point, waypoint: Point, speed: f64, tracking: bool) {
    let Some(body) = mob.body() else { return };
    let direct = flight::offset(waypoint, at);
    let waypoint = if tracking && crate::flight_route::motion_clear(world, mob, body, at, direct) {
        crate::flight_route::forget(mob.id());
        waypoint
    } else {
        crate::flight_route::waypoint(world, mob, at, waypoint, false)
    };
    let delta = flight::offset(waypoint, at);
    let length = flight::length_squared(delta).sqrt();
    let mut motion = if speed > 0.0 {
        scale(delta, speed / length.max(speed))
    } else {
        [0.0; 3]
    };
    if !crate::flight_route::motion_clear(world, mob, body, at, motion) {
        crate::flight_route::blocked(mob.id());
        motion = [0.0; 3];
    }
    let yaw = if delta[0].hypot(delta[2]) > 0.01 {
        delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0
    } else {
        mob.view().map_or(0.0, |v| v.yaw)
    };
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
    mob.reset_fall_distance();
}

fn start_bite(world: World<'_>, mob: Entity<'_>, now: u64) -> bool {
    let started = brain(mob.id(), |b| b.begin_bite(now));
    if started {
        sound(
            world,
            mob,
            "saintsdragons:nulljaw_bite",
            "minecraft:entity.spider.hurt",
        );
    }
    started
}

/// DragonMeleeGeometry.findBodySweepTargets: horizontal body facing, not rider pitch.
fn bite_bounds(at: Point, yaw: f32, width: f64, height: f64) -> (Point, Point, Point) {
    let dir = direction(yaw, 0.0);
    let start = flight::add(
        flight::add(at, [0.0, height * 0.52, 0.0]),
        scale(dir, width * 0.35 + 1.75),
    );
    let end = flight::add(start, scale(dir, 2.75));
    (
        start,
        std::array::from_fn(|i| start[i].min(end[i]) - 3.3),
        std::array::from_fn(|i| start[i].max(end[i]) + 3.3),
    )
}

fn sweep_distance_squared(origin: Point, min: Point, max: Point) -> f64 {
    let closest = std::array::from_fn(|i| origin[i].clamp(min[i], max[i]));
    distance2(origin, closest)
}

fn bite_tick(world: World<'_>, mob: Entity<'_>, now: u64) {
    if brain(mob.id(), |b| b.advance_bite(now)) {
        let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view())
        else {
            return;
        };
        let damage =
            crate::dragon_config::damage("nulljaw", "bite", 8.0) * hunger::melee_multiplier(mob);
        let Some(own_body) = mob.body() else { return };
        let width = own_body.max[0] - own_body.min[0];
        let height = own_body.max[1] - own_body.min[1];
        let (ids, sweep_origin) = match bite_victims(
            MOBS.get()
                .and_then(|m| m.passengers(mob).first().copied())
                .is_some_and(|id| {
                    entities.with_entity(world, id, |e| {
                        e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                    }) == Some(true)
                }),
            ai.target(mob),
        ) {
            BiteVictims::Direct(id) => (vec![id], None),
            BiteVictims::Sweep => {
                let (origin, min, max) = bite_bounds(view.position, view.body_yaw, width, height);
                (
                    entities.entities_in(world, min, max, mob.id()),
                    Some(origin),
                )
            }
            BiteVictims::None => return,
        };
        let direct = sweep_origin.is_none();
        let mut targets: Vec<_> = ids
            .into_iter()
            .filter_map(|target| {
                entities
                    .with_entity(world, target, |e| {
                        let (v, body) = (e.view()?, e.body()?);
                        (e.id() != mob.id()
                            && v.kind & ENTITY_LIVING != 0
                            && e.flags() & ENTITY_ALIVE != 0
                            && bite_target_allowed(
                                direct,
                                e.is_attackable() == Some(true),
                                abilities::impact_ally(world, mob, e),
                                MOBS.get().and_then(|m| m.game_mode(e)),
                            )
                            && (!direct
                                || distance2(v.position, view.position)
                                    <= reach(2.75, width, body.max[0] - body.min[0]).powi(2)))
                        .then(|| {
                            (
                                target,
                                sweep_origin.map_or(0.0, |origin| {
                                    sweep_distance_squared(origin, body.min, body.max)
                                }),
                            )
                        })
                    })
                    .flatten()
            })
            .collect();
        targets.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (target, _) in targets {
            if ai.attack(world, mob, target, damage) {
                entities.with_entity(world, target, |e| {
                    if let Some(v) = e.view() {
                        let push = scale(direction(view.yaw, view.pitch), 0.2);
                        e.change(&EntityChange {
                            mask: SET_MOTION,
                            motion: flight::add(v.motion, [push[0], 0.05, push[2]]),
                            ..EntityChange::default()
                        });
                    }
                });
            }
        }
    }
}

fn reach(extra: f64, own_width: f64, target_width: f64) -> f64 {
    extra + (own_width + target_width) * 0.5
}

pub fn clip(mob: Entity<'_>) -> Option<&'static str> {
    brain(mob.id(), |b| {
        if b.bite.is_some() {
            Some("bite")
        } else if tick_count() < b.eat_until {
            Some("eat")
        } else {
            None
        }
    })
}

pub fn combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    let now = tick_count();
    let can = eligible(mob);
    if !can {
        brain(mob.id(), |b| b.clear_projectile());
    }
    let bullet = if can
        && matches!(
            phase,
            goal_phase::CAN_START | goal_phase::CONTINUE | goal_phase::TICK
        ) {
        projectile(world, mob, view.position, now)
    } else {
        None
    };
    let range = follow_range_squared(mob.attribute_value("minecraft:follow_range"));
    let target = ai.target(mob).and_then(|id| {
        entities
            .with_entity(world, id, |e| {
                let (v, body, uuid) = (e.view()?, e.body()?, mobs.uuid(e)?);
                (enemy(world, mob, e) && distance2(v.position, view.position) <= range)
                    .then_some((id, v, body, uuid))
            })
            .flatten()
    });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            can && (bullet.is_some() || target.is_some())
        }
        goal_phase::START => {
            ai.stop(mob);
            crate::flight_route::forget(mob.id());
            brain(mob.id(), |b| b.movement = MovementTrack::default());
            mobs.set_no_gravity(mob, true);
            false
        }
        goal_phase::STOP => {
            state(|s| leave(s, mob.id()));
            crate::flight_route::forget(mob.id());
            brain(mob.id(), |b| {
                b.projectile_track = ProjectileTrack::default();
                b.movement = MovementTrack::default();
            });
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            if let Some(id) = bullet {
                state(|s| leave(s, mob.id()));
                if let Some(Some((v, body))) =
                    entities.with_entity(world, id, |e| Some((e.view()?, e.body()?)))
                {
                    let center = scale(flight::add(body.min, body.max), 0.5);
                    ai.look_at(mob, center);
                    if let Some(own) = mob.body()
                        && projectile_in_eat_reach(own.min, own.max, body.min, body.max)
                    {
                        ai.stop(mob);
                        crate::flight_route::forget(mob.id());
                        entities.with_entity(world, id, |e| e.discard());
                        brain(mob.id(), |b| {
                            b.clear_projectile();
                            b.movement = MovementTrack::default();
                            b.eat_until = now + 22;
                        });
                        crate::audio::nulljaw_eat(world, mob);
                    } else {
                        let velocity = brain(mob.id(), |b| {
                            b.projectile_track.sample(id, center, v.motion)
                        });
                        let own_center = mob.body().map_or(view.position, |own| {
                            scale(flight::add(own.min, own.max), 0.5)
                        });
                        let speed = mob
                            .attribute_value("minecraft:flying_speed")
                            .unwrap_or(FLIGHT)
                            * 1.35;
                        let time = intercept_time(
                            flight::offset(center, own_center),
                            velocity,
                            speed.max(0.1),
                        )
                        .clamp(1.5, 10.0);
                        let sight = visible(world, own_center, center);
                        let waypoint = combat_waypoint(
                            mob,
                            MoveMode::Projectile(id),
                            flight::add(center, scale(velocity, time)),
                            now,
                            sight,
                            view.position,
                        );
                        fly(world, mob, view.position, waypoint, speed, sight);
                    }
                }
                return false;
            }
            let Some((id, v, body, target_uuid)) = target else {
                return false;
            };
            let Some(own_uuid) = mobs.uuid(mob) else {
                return false;
            };
            brain(mob.id(), |b| {
                b.projectile_track = ProjectileTrack::default()
            });
            let center = flight::add(
                scale(flight::add(body.min, body.max), 0.5),
                scale(v.motion, 2.0),
            );
            let reverse = target_uuid[15] & 1 != 0;
            let leader = brain(mob.id(), |b| *b.formation_leader.get_or_insert(own_uuid));
            let key = (leader, target_uuid);
            let refresh = state(|s| {
                s.groups
                    .retain(|_, g| now.saturating_sub(g.seen) <= 200 || g.seen == 0);
                assign(s, mob.id(), own_uuid, key, now);
                let group = s.groups.get(&key).expect("assigned group");
                now >= group.next_membership_refresh || !group.members.contains(&own_uuid)
            });
            let candidates =
                refresh.then(|| formation_members(world, mob, id, body, leader, own_uuid));
            let (mode, waypoint, may_bite) = state(|s| {
                let group = s.groups.get_mut(&key).expect("assigned group");
                if let Some(candidates) = candidates {
                    group.refresh_members(candidates, now);
                }
                let angle = now as f64 * 0.035 * if reverse { -1.0 } else { 1.0 };
                group.directive(own_uuid, now, view.position, center, angle)
            });
            let own_width = mob.body().map_or(WIDTH, |b| b.max[0] - b.min[0]);
            if may_bite
                && distance2(view.position, v.position)
                    <= reach(1.5, own_width, body.max[0] - body.min[0]).powi(2)
                && visible(world, flight::add(view.position, [0.0, 0.6, 0.0]), center)
                && start_bite(world, mob, now)
            {
                state(|s| {
                    if let Some(run) = s
                        .groups
                        .get_mut(&key)
                        .and_then(|g| g.runs.get_mut(&own_uuid))
                    {
                        run.bite = Some(now);
                    }
                });
            }
            let flight_speed = mob
                .attribute_value("minecraft:flying_speed")
                .unwrap_or(FLIGHT);
            let waypoint = combat_waypoint(
                mob,
                MoveMode::Formation(key, mode),
                waypoint,
                now,
                false,
                view.position,
            );
            fly(
                world,
                mob,
                view.position,
                waypoint,
                pack_combat_speed(mode, flight_speed),
                false,
            );
            ai.look_at(mob, center);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allied_defenders_are_never_targeted_and_retaliation_has_separate_admission() {
        assert!(!target_admitted(false, Some(true), true));
        assert!(!target_admitted(true, Some(true), true));
        assert!(!target_admitted(false, Some(false), false));
        assert!(target_admitted(true, Some(false), false));
        assert!(target_admitted(false, Some(true), false));
    }

    #[test]
    fn tactical_waypoint_refresh_distinguishes_formation_and_interception() {
        let mut movement = MovementTrack::default();
        let key = ([1; 16], [2; 16]);
        let orbit = MoveMode::Formation(key, Phase::Orbit);
        let a = [0.0; 3];
        let b = [1.0, 0.0, 0.0];
        assert_eq!(movement.select(100, orbit, a, false, false), a);
        assert_eq!(movement.select(107, orbit, b, false, false), a);
        assert_eq!(movement.select(108, orbit, b, false, false), b);
        let dive = MoveMode::Formation(key, Phase::Dive);
        assert_eq!(movement.select(109, dive, a, false, false), a);
        assert_eq!(movement.select(110, dive, b, false, false), a);
        assert_eq!(movement.select(111, dive, b, false, false), b);
        let bullet = MoveMode::Projectile(7);
        assert_eq!(movement.select(112, bullet, a, false, false), a);
        assert_eq!(movement.select(113, bullet, b, false, false), a);
        assert_eq!(movement.select(114, bullet, b, true, false), b);
        assert_eq!(movement.select(115, bullet, a, false, true), a);
        let far = [3.0, 0.0, 0.0];
        assert_eq!(movement.select(116, bullet, far, false, false), far);
    }

    #[test]
    fn binder_rejects_active_bite_but_not_its_cooldown() {
        let mut b = Brain::default();
        assert!(!b.binder_blocked(100));
        assert!(b.begin_bite(100));
        assert!(b.binder_blocked(116));
        b.advance_bite(117);
        assert!(!b.binder_blocked(117));
        // A teleport with an active section is distinct from its cooldown.
        assert_eq!(b.begin_teleport(200, Some(4.5)), Some(4.5));
        assert!(b.binder_blocked(200));
        assert!(!b.binder_blocked(202));
    }

    #[test]
    fn bite_uses_ability_target_rules_instead_of_pack_ai_exclusions() {
        for direct in [false, true] {
            assert!(bite_target_allowed(direct, true, false, None));
            assert!(!bite_target_allowed(direct, false, false, None));
            assert!(!bite_target_allowed(direct, true, true, None));
        }
        assert!(!bite_target_allowed(true, true, false, Some(1)));
        assert!(!bite_target_allowed(true, true, false, Some(3)));
        assert!(bite_target_allowed(false, true, false, Some(1)));
    }
    #[test]
    fn bite_target_is_selected_at_active_section_and_cooldown_survives_transition() {
        let mut brain = Brain::default();
        assert_eq!(bite_victims(false, Some(1)), BiteVictims::Direct(1));
        assert!(brain.begin_bite(100));
        assert!(!brain.advance_bite(104));
        assert!(!brain.begin_bite(104));
        // Retarget before the hit: select the new current target, never the
        // entity that was current when the startup animation began.
        assert!(brain.advance_bite(105));
        assert_eq!(bite_victims(false, Some(2)), BiteVictims::Direct(2));
        assert_eq!(bite_victims(false, None), BiteVictims::None);
        assert_eq!(bite_victims(true, Some(2)), BiteVictims::Sweep);
        assert_eq!(bite_victims(true, None), BiteVictims::Sweep);
        assert!(!brain.advance_bite(105));
        assert!(!brain.advance_bite(106));
        assert!(!brain.advance_bite(116));
        assert!(brain.bite.is_some());
        assert!(!brain.advance_bite(117));
        assert!(brain.bite.is_none());
        assert!(!brain.begin_bite(128));
        assert!(!brain.begin_bite(129));
        assert!(brain.begin_bite(130));
        assert!(brain.advance_bite(136));
        assert!(!brain.advance_bite(136));
    }

    #[test]
    fn retaliation_alert_requires_adult_and_valid_attacker() {
        assert!(retaliation_allowed(false, true));
        assert!(!retaliation_allowed(true, true));
        assert!(!retaliation_allowed(false, false));
        assert!(!retaliation_allowed(true, false));
    }

    #[test]
    fn accepted_teleport_consumes_cooldown_and_shared_recovery() {
        let mut brain = Brain::default();
        assert!(brain.begin_teleport(100, None).is_none());
        assert!(brain.can_teleport(100));
        assert!(brain.begin_teleport(100, Some(4.5)).is_some());
        // Even a failed final collision check cannot refund an accepted cast.
        assert!(!brain.can_teleport(141));
        assert!(brain.can_teleport(142));
        assert!(!brain.begin_bite(111));
        assert!(brain.begin_bite(112));
        assert!(!brain.can_teleport(120));
        assert!(!brain.advance_bite(129));
        assert!(!brain.can_teleport(139));
        assert!(brain.can_teleport(142));
    }

    #[test]
    fn target_retention_observes_live_follow_attribute_with_released_minimum() {
        assert_eq!(follow_range_squared(None), 48.0 * 48.0);
        assert_eq!(follow_range_squared(Some(8.0)), 16.0 * 16.0);
        assert_eq!(follow_range_squared(Some(32.0)), 32.0 * 32.0);
        assert_eq!(follow_range_squared(Some(96.0)), 96.0 * 96.0);
    }

    #[test]
    fn last_chance_requires_close_approaching_bullet() {
        assert!(approaching_owner([8.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!approaching_owner([8.1, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!approaching_owner([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]));
    }

    #[test]
    fn projectile_capture_requires_overlap_on_all_axes() {
        let own_min = [0.0; 3];
        let own_max = [1.0; 3];
        for axis in 0..3 {
            let mut min = [0.0; 3];
            let mut max = [1.0; 3];
            min[axis] = 2.25;
            max[axis] = 2.5;
            assert!(!projectile_in_eat_reach(own_min, own_max, min, max));
            min[axis] = 2.24;
            assert!(projectile_in_eat_reach(own_min, own_max, min, max));
            min[axis] = -1.5;
            max[axis] = -1.25;
            assert!(!projectile_in_eat_reach(own_min, own_max, min, max));
            max[axis] = -1.24;
            assert!(projectile_in_eat_reach(own_min, own_max, min, max));
        }
    }

    #[test]
    fn authorized_wild_rider_can_bite_and_teleport_but_not_cloak() {
        assert_eq!(
            rider_ability("moddedmc:mounted_attack", false),
            Some(RiderAbility::Bite)
        );
        assert_eq!(
            rider_ability("saintsdragons:ability_primary", false),
            Some(RiderAbility::Teleport)
        );
        assert_eq!(
            rider_ability("saintsdragons:ability_secondary", false),
            None
        );
        assert_eq!(
            rider_ability("saintsdragons:ability_secondary", true),
            Some(RiderAbility::Cloak)
        );
    }

    #[test]
    fn cloak_uuid_matches_vanilla_int_array() {
        let cloak = Cloak {
            remaining: 6000,
            rider: fastnbt::IntArray::new(vec![0x01020304, 0x05060708, -1, 0]),
        };
        let loaded: Cloak = fastnbt::from_bytes(&fastnbt::to_bytes(&cloak).unwrap()).unwrap();
        assert_eq!(loaded.remaining, 6000);
        assert_eq!(Cloak::new(loaded.uuid(), 6000).rider, loaded.rider);
        assert_eq!(
            loaded.uuid(),
            [1, 2, 3, 4, 5, 6, 7, 8, 255, 255, 255, 255, 0, 0, 0, 0]
        );
    }
    #[test]
    fn cloak_duration_matches_config_rounding_and_bounds() {
        assert_eq!(cloak_duration(6000.0), 6000);
        assert_eq!(cloak_duration(22.5), 23);
        assert_eq!(cloak_duration(-5.0), 1);
        assert_eq!(cloak_duration(72001.0), 72000);
        let cloak = Cloak::new([0; 16], cloak_duration(1234.6));
        let decoded: Cloak = fastnbt::from_bytes(&fastnbt::to_bytes(&cloak).unwrap()).unwrap();
        assert_eq!(decoded.remaining, 1235);
    }
    #[test]
    fn teleport_stops_at_first_obstruction_and_requires_one_block() {
        assert_eq!(teleport_distance(|_| true), Some(16.0));
        assert_eq!(teleport_distance(|d| d < 5.0), Some(4.5));
        assert_eq!(teleport_distance(|d| d < 1.0), None);
        assert_eq!(teleport_distance(|d| d != 0.5), None);
    }

    #[test]
    fn teleport_shell_uses_current_dragon_dimensions() {
        let (min, max) = shell_bounds([10.0, 20.0, 30.0], 2.4, 2.3, true);
        for (actual, expected) in min.into_iter().zip([8.8001, 18.3501, 28.8001]) {
            assert!((actual - expected).abs() < 1e-8);
        }
        for (actual, expected) in max.into_iter().zip([11.1999, 22.2999, 31.1999]) {
            assert!((actual - expected).abs() < 1e-8);
        }
    }

    #[test]
    fn mounted_flight_shell_keeps_full_collision_dimensions() {
        let (min, max) = shell_bounds([10.0, 20.0, 30.0], 2.4, 2.3, false);
        for (actual, expected) in min.into_iter().zip([8.8, 18.35, 28.8]) {
            assert!((actual - expected).abs() < 1e-8);
        }
        for (actual, expected) in max.into_iter().zip([11.2, 22.3, 31.2]) {
            assert!((actual - expected).abs() < 1e-8);
        }
    }

    #[test]
    fn rider_bite_sweep_uses_body_forward_offset() {
        let (_, min, max) = bite_bounds([0.0; 3], 0.0, 1.2, 1.15);
        assert!((min[2] + 1.13).abs() < 1e-8);
        assert!((max[2] - 8.22).abs() < 1e-8);
        assert_eq!(min[0], -3.3);
        assert_eq!(max[0], 3.3);
        let (_, scaled_min, scaled_max) = bite_bounds([0.0; 3], 0.0, 2.4, 2.3);
        assert!((scaled_min[2] - min[2] - 0.42).abs() < 1e-8);
        assert!((scaled_max[1] - max[1] - 1.15 * 0.52).abs() < 1e-8);
    }
    #[test]
    fn bite_sweep_ranks_nearest_box_surface_not_center() {
        let (origin, _, _) = bite_bounds([0.0; 3], 0.0, 1.2, 1.15);
        let large = sweep_distance_squared(origin, [-1.0, 0.0, 2.0], [1.0, 4.0, 8.0]);
        let small = sweep_distance_squared(origin, [-0.2, 0.0, 3.0], [0.2, 1.0, 3.4]);
        assert!(large.abs() < 1e-8);
        assert!((small - 0.83_f64.powi(2)).abs() < 1e-8);
        assert!(large < small);
    }
    #[test]
    fn bite_and_intercept_geometry() {
        assert_eq!(reach(2.75, 1.2, 1.2), 3.95);
        assert_eq!(reach(1.5, 1.2, 1.2), 2.7);
        assert_eq!(reach(1.5, 2.4, 1.2), 3.3);
        assert!((intercept_time([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 1.0) - 5.0).abs() < 1e-8);
        assert_eq!(intercept_time([10.0, 0.0, 0.0], [0.0; 3], 2.0), 5.0);
    }
    #[test]
    fn projectile_tracking_blends_velocity_and_resets_for_new_bullet() {
        let mut track = ProjectileTrack::default();
        assert_eq!(track.sample(1, [0.0; 3], [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        let next = track.sample(1, [2.0, 0.0, 0.0], [0.0; 3]);
        assert!((next[0] - 0.86).abs() < 1e-8);
        assert_eq!(
            track.sample(2, [100.0; 3], [0.0, 1.0, 0.0]),
            [0.0, 1.0, 0.0]
        );
    }
    #[test]
    fn pack_combat_respects_configured_flight_speed_in_each_phase() {
        for (phase, expected) in [
            (Phase::Orbit, 0.72),
            (Phase::Stage, 0.88),
            (Phase::Dive, 1.12),
            (Phase::Egress, 1.04),
        ] {
            assert!((pack_combat_speed(phase, 0.8) - expected).abs() < 1e-8);
        }
    }
    #[test]
    fn pack_membership_refresh_sorts_caps_and_removes_departed_runs() {
        let mut group = Group {
            next_attack: 120,
            ..Group::default()
        };
        group.refresh_members(vec![[4; 16], [2; 16], [1; 16], [5; 16], [3; 16]], 100);
        assert_eq!(group.members, [[1; 16], [2; 16], [3; 16], [4; 16]]);
        assert_eq!(group.next_membership_refresh, 110);
        assert_eq!(
            group.directive([1; 16], 119, [0.0; 3], [0.0; 3], 0.0).0,
            Phase::Orbit
        );
        group.directive([1; 16], 120, [0.0; 3], [0.0; 3], 0.0);
        assert!(group.runs.contains_key(&[1; 16]));
        group.refresh_members(vec![[2; 16]], 130);
        assert!(!group.runs.contains_key(&[1; 16]));
        let mut solo = Group {
            next_attack: 150,
            ..Group::default()
        };
        solo.refresh_members(vec![[1; 16]], 130);
        assert_eq!(solo.next_attack, 130);
    }

    #[test]
    fn pincer_is_staggered_and_committed_bite_exits() {
        let mut group = Group {
            members: vec![[1; 16], [2; 16], [3; 16], [4; 16]],
            ..Group::default()
        };
        let center = [0.0; 3];
        assert_eq!(
            group
                .directive([1; 16], 10, [10.0, 3.5, 0.0], center, 0.0)
                .0,
            Phase::Dive
        );
        assert_eq!(
            group
                .directive([3; 16], 15, [-10.0, 3.5, 0.0], center, 0.0)
                .0,
            Phase::Orbit
        );
        assert_eq!(
            group
                .directive([3; 16], 16, [-10.0, 3.5, 0.0], center, 0.0)
                .0,
            Phase::Dive
        );
        group.runs.get_mut(&[1; 16]).unwrap().bite = Some(11);
        assert_eq!(
            group.directive([1; 16], 18, center, center, 0.0).0,
            Phase::Egress
        );
    }
}
