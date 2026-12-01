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

type Point = [f64; 3];
type Uuid = [u8; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GroupKey {
    dimension: &'static str,
    leader: Uuid,
    target: Uuid,
}

#[derive(Default)]
struct Brain {
    player_target: Option<(i32, i32)>,
    next_scan: u64,
    next_swarm_scan: u64,
    group: Option<GroupKey>,
    formation_leader: Option<Uuid>,
    bite: Option<Bite>,
    ready: u64,
    teleport_ready: u64,
    eat_until: u64,
    projectile: Option<i32>,
    projectile_scan_cooldown: u8,
    projectile_track: ProjectileTrack,
    movement: Option<MovementIntent>,
}

/// Per-intercept tracking, reset when the bullet or tactical mode changes.
#[derive(Default)]
struct ProjectileTrack {
    id: Option<i32>,
    position: Option<Point>,
    velocity: Point,
    lead: f64,
}

impl ProjectileTrack {
    fn predict(
        &mut self,
        id: i32,
        position: Point,
        reported: Point,
        origin: Point,
        speed: f64,
    ) -> Point {
        if self.id != Some(id) {
            self.id = Some(id);
            self.position = None;
            self.velocity = reported;
        }
        let observed = self
            .position
            .map_or(reported, |last| flight::offset(position, last));
        self.position = Some(position);
        let sample = flight::add(scale(reported, 0.7), scale(observed, 0.3));
        self.velocity = if flight::length_squared(self.velocity) < 1.0e-6 {
            sample
        } else {
            flight::add(scale(self.velocity, 0.65), scale(sample, 0.35))
        };
        self.lead = intercept_time(
            flight::offset(position, origin),
            self.velocity,
            speed.max(0.1),
        )
        .clamp(1.5, 10.0);
        flight::add(position, scale(self.velocity, self.lead))
    }
}

#[derive(Clone, Copy)]
struct Bite {
    start: u64,
    applied: bool,
}

impl Brain {
    // NulljawShulkerBulletSensorBehaviour checks remembered threats every
    // CORE tick. The countdown freezes while no eligible owner exists.
    fn projectile_scan_due(&mut self, defended: bool, remembered_valid: bool) -> bool {
        if remembered_valid && defended {
            self.projectile_scan_cooldown = self.projectile_scan_cooldown.saturating_sub(1);
            return false;
        }
        self.projectile = None;
        if !defended {
            return false;
        }
        if self.projectile_scan_cooldown > 0 {
            self.projectile_scan_cooldown -= 1;
            return false;
        }
        self.projectile_scan_cooldown = 4;
        true
    }

    fn begin_bite(&mut self, now: u64) -> bool {
        if self.bite.is_some() || now < self.ready {
            return false;
        }
        self.bite = Some(Bite {
            start: now,
            applied: false,
        });
        true
    }

    /// DragonAbility ticks independently of tactical combat. Finish the full
    /// track even after a target change, and apply the active hit just once.
    fn advance_bite(&mut self, now: u64) -> bool {
        let Some(bite) = self.bite.as_mut() else {
            return false;
        };
        let age = now.saturating_sub(bite.start);
        if age >= BITE_DURATION {
            self.ready = bite.start + BITE_DURATION + BITE_COOLDOWN;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Orbit,
    Stage,
    Dive,
    Egress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MovementMode {
    Combat(i32, Phase),
    Projectile(i32, bool),
}

impl MovementMode {
    fn refresh_ticks(self) -> u64 {
        match self {
            Self::Combat(_, Phase::Orbit) => 8,
            Self::Combat(_, Phase::Stage | Phase::Egress) => 5,
            Self::Combat(_, Phase::Dive) => 2,
            Self::Projectile(_, false) => 5,
            Self::Projectile(_, true) => 0,
        }
    }

    fn retarget_distance_squared(self) -> f64 {
        match self {
            Self::Combat(..) => 16.0,
            Self::Projectile(..) => 9.0,
        }
    }
}

#[derive(Clone, Copy)]
struct MovementIntent {
    mode: MovementMode,
    waypoint: Point,
    refresh_at: u64,
}

/// Refresh the Java tactical intent independently of the asynchronous planner.
/// The returned waypoint remains stable between intent updates.
fn movement_intent(
    last: &mut Option<MovementIntent>,
    mode: MovementMode,
    waypoint: Point,
    now: u64,
    pathing: bool,
) -> (Point, bool) {
    let changed = last.is_none_or(|intent| intent.mode != mode);
    if changed
        || !pathing
        || last.is_some_and(|intent| {
            now >= intent.refresh_at
                || distance2(intent.waypoint, waypoint) >= mode.retarget_distance_squared()
        })
    {
        *last = Some(MovementIntent {
            mode,
            waypoint,
            refresh_at: now + mode.refresh_ticks(),
        });
    }
    (last.map_or(waypoint, |intent| intent.waypoint), changed)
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
    members: Vec<i32>,
    next_membership_refresh: u64,
    runs: HashMap<i32, Run>,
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
    let group = brain.group.and_then(|key| state.groups.get(&key));
    serde_json::json!({
        "ability":brain.bite.map(|_|"bite"),"age":brain.bite.map(|bite| now.saturating_sub(bite.start)),
        "cooldowns":{"bite":brain.ready.saturating_sub(now),"teleport":brain.teleport_ready.saturating_sub(now)},
        "decision":brain.next_scan.saturating_sub(now),"projectile":brain.projectile,
        "projectile_scan_cooldown":brain.projectile_scan_cooldown,
        "projectile_lead":brain.projectile_track.lead,
        "phase":brain.movement.and_then(|m| match m.mode {
            MovementMode::Combat(_, phase) => Some(format!("{phase:?}")),
            _ => None,
        }),
        "move_refresh":brain.movement.map(|m| m.refresh_at.saturating_sub(now)),
        "waypoint":brain.movement.map(|m| m.waypoint),
        "formation_slot":group.map(|g| g.formation(mob.id()).0),
        "formation_size":group.map(|g| g.formation(mob.id()).1),
        "attack_reserved":group.is_some_and(|g| g.runs.contains_key(&mob.id())),
        "projectile_route":brain.movement.map_or("none", |m| match m.mode {
            MovementMode::Projectile(_, true) => "tracking",
            MovementMode::Projectile(_, false) => "pathing",
            _ => "none",
        })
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

fn swarm_range(attribute: Option<f64>) -> f64 {
    attribute.unwrap_or(FOLLOW).max(32.0)
}
fn radial(angle: f64) -> Point {
    [angle.cos(), 0.0, angle.sin()]
}

fn formation_tick(world: World<'_>) -> u64 {
    world
        .game_time()
        .and_then(|time| u64::try_from(time).ok())
        .unwrap_or_else(tick_count)
}

const CLOAK_DATA: &str = "saintsdragons:nulljaw_cloak";
const INVISIBILITY: &str = "minecraft:invisibility";
const CLOAK_DURATION: i32 = 6000;
const TELEPORT_COOLDOWN: u64 = 40;

#[derive(Deserialize, Serialize)]
struct Cloak {
    remaining: i32,
    rider: fastnbt::IntArray,
}

impl Cloak {
    fn new(uuid: [u8; 16]) -> Self {
        Self {
            remaining: CLOAK_DURATION,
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

fn controlling_owner(mob: Entity<'_>, player: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && player.vehicle() == Some(mob.id())
        && taming::is_owner(mob, player)
        && MOBS
            .get()
            .is_some_and(|m| m.passengers(mob).first() == Some(&player.id()))
}

/// Nulljaw.toggleCloak: secondary press toggles five minutes of invisibility.
fn toggle_cloak(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
    if let Some(cloak) = Cloak::load(mob) {
        deactivate_cloak(world, mob, &cloak);
    } else if let Some(uuid) = MOBS.get().and_then(|m| m.uuid(player))
        && let Ok(nbt) = fastnbt::to_bytes(&Cloak::new(uuid))
        && mob.set_data(CLOAK_DATA, &nbt)
        && let Some(effects) = EFFECTS.get()
    {
        effects.add_effect_with_flags(mob, INVISIBILITY, CLOAK_DURATION, 0, false, false, true);
        effects.add_effect_with_flags(player, INVISIBILITY, CLOAK_DURATION, 0, false, false, true);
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

/// Nulljaw.createMountedCollisionShell, using released dimensions and actual block shapes.
fn clear_shell(mob: Entity<'_>, at: Point) -> bool {
    let min = flight::add(at, [-0.5999, -1.6499, -0.5999]);
    let max = flight::add(at, [0.5999, 1.1499, 0.5999]);
    mob.collision_box_clear(at, min, max) == Some(true)
}

/// NulljawForwardTeleportAbility: instant action with a 40-tick cooldown on success.
fn forward_teleport(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
    let now = tick_count();
    if brain(mob.id(), |b| b.bite.is_some() || now < b.teleport_ready) {
        return;
    }
    let (Some(view), Some(rider), Some(dimension), Some(p)) = (
        mob.view(),
        player.view(),
        world.dimension_id(),
        player.as_player(),
    ) else {
        return;
    };
    let look = direction(rider.yaw, rider.pitch);
    let Some(distance) =
        teleport_distance(|d| clear_shell(mob, flight::add(view.position, scale(look, d))))
    else {
        return;
    };
    let delta = scale(look, distance);
    let destination = flight::add(view.position, delta);
    if !clear_shell(mob, destination) {
        return;
    }
    let [x, y, z] = flight::add(rider.position, delta);
    if !p.teleport(dimension, x, y, z, None) {
        return;
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    // shortcut: ordinary carrier position sync and player teleport replace the release's
    // dedicated mounted-teleport tracking packet.
    mob.set_position(destination);
    brain(mob.id(), |b| b.teleport_ready = now + TELEPORT_COOLDOWN);
    if let Some(effects) = EFFECTS.get() {
        // MessageMountedTeleport draws 128 portal particles along the actual traversed path.
        // The host broadcasts the same cue until the dedicated tracking packet is available.
        let (width, height) = mob.body().map_or((WIDTH, 1.15), |body| {
            (body.max[0] - body.min[0], body.max[1] - body.min[1])
        });
        for i in 0..128 {
            let progress = f64::from(i) / 127.0;
            let random = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
            let at = flight::add(
                flight::add(view.position, scale(delta, progress)),
                [
                    (random() - 0.5) * width * 2.0,
                    random() * height,
                    (random() - 0.5) * width * 2.0,
                ],
            );
            effects.particles(
                world,
                "minecraft:portal",
                at,
                [
                    (random() - 0.5) * 0.2,
                    (random() - 0.5) * 0.2,
                    (random() - 0.5) * 0.2,
                ],
                1.0,
                0,
            );
        }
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

pub fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    if phase != moddedmc_api::player_actions::ACTION_PRESSED || !controlling_owner(mob, player) {
        return;
    }
    match action {
        "saintsdragons:ability_primary" => forward_teleport(world, mob, player),
        "saintsdragons:ability_secondary" => toggle_cloak(world, mob, player),
        "moddedmc:mounted_attack" => {
            start_bite(world, mob, tick_count());
        }
        _ => {}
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
    if MOBS.get().and_then(|m| m.kind(mob)) == Some(KIND)
        && let Some(cloak) = Cloak::load(mob)
    {
        deactivate_cloak(world, mob, &cloak);
    }
}

fn eligible(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && mob.vehicle().is_none()
        && taming::order_name(mob) != "stay"
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
}

fn enemy(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    abilities::enemy(world, mob, other)
        && other.is_attackable() == Some(true)
        && MOBS.get().is_some_and(|m| {
            !village_defender(other.type_id(), m.kind(other))
                && !(taming::owner(mob).is_some() && taming::owner(mob) == taming::owner(other))
        })
}

// DragonEntity.isAlly delegates to DragonTargetingHelper.isVillageDefender.
// Ivy extends AbstractVillager in the released Java mod.
fn village_defender(entity_type: &str, kind: Option<&str>) -> bool {
    matches!(
        entity_type.trim_start_matches("minecraft:"),
        "villager" | "wandering_trader" | "iron_golem"
    ) || kind == Some(crate::ivy::KIND)
}

fn retaliation_enemy(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    // Nulljaw.isValidRetaliationTarget is distinct from tactical acquisition:
    // damage alerts do not require the attacker to be attackable.
    valid_target_source(world, mob, other)
        && MOBS.get().is_some_and(|m| m.kind(other) != Some(KIND))
}

fn valid_target_source(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    other.id() != mob.id()
        && other.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        && other.flags() & ENTITY_ALIVE != 0
        && !crate::allies::is_ally(world, mob, other)
        && MOBS.get().is_some_and(|m| {
            !matches!(m.game_mode(other), Some(1 | 3))
                && !village_defender(other.type_id(), m.kind(other))
                && !(taming::owner(mob).is_some() && taming::owner(mob) == taming::owner(other))
        })
}

// DragonTargetingHelper.combatTarget keeps the outermost *living* vehicle,
// even when a nonliving vehicle occurs further up the passenger chain.
fn living_mount(source: i32, mut vehicle: impl FnMut(i32) -> Option<(i32, bool)>) -> i32 {
    let mut anchor = source;
    let mut current = source;
    for _ in 0..16 {
        let Some((parent, living)) = vehicle(current) else {
            break;
        };
        if parent == current || parent == source {
            break;
        }
        if living {
            anchor = parent;
        }
        current = parent;
    }
    anchor
}

fn normalized_target(world: World<'_>, mob: Entity<'_>, source: i32) -> Option<(i32, bool)> {
    let entities = ENTITIES.get()?;
    let player = entities.with_entity(world, source, |e| {
        valid_target_source(world, mob, e)
            .then(|| e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0))
    })??;
    let anchor = if player {
        living_mount(source, |id| {
            let parent = entities.with_entity(world, id, |e| e.vehicle())??;
            let living = entities.with_entity(world, parent, |e| {
                e.flags() & ENTITY_ALIVE != 0
                    && e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
            })?;
            Some((parent, living))
        })
    } else {
        source
    };
    entities
        .with_entity(world, anchor, |e| valid_target_source(world, mob, e))
        .filter(|valid| *valid)?;
    Some((anchor, player))
}

fn set_combat_target(world: World<'_>, mob: Entity<'_>, source: Option<i32>) {
    let Some(ai) = MOB_AI.get() else {
        return;
    };
    let normalized = source.and_then(|id| normalized_target(world, mob, id));
    let target = normalized.map(|(id, _)| id);
    let previous = ai.target(mob);
    if !ai.set_target(world, mob, target) {
        return;
    }
    brain(mob.id(), |b| {
        b.player_target = normalized
            .filter(|(_, player)| *player)
            .and_then(|(anchor, _)| source.map(|id| (id, anchor)));
    });
    if previous != target {
        state(|s| leave(s, mob.id(), formation_tick(world)));
        if target.is_some() {
            ai.stop(mob);
            stop_flight(mob);
        }
    }
}

fn refresh_player_target(world: World<'_>, mob: Entity<'_>, current: Option<i32>) {
    let Some((source, anchor)) = brain(mob.id(), |b| b.player_target) else {
        return;
    };
    if current != Some(anchor) {
        // Another goal or native operation replaced this target.
        brain(mob.id(), |b| b.player_target = None);
    } else if normalized_target(world, mob, source).map(|(id, _)| id) != current {
        set_combat_target(world, mob, Some(source));
    }
}

fn near(world: World<'_>, at: Point, radius: f64, except: i32) -> Vec<i32> {
    ENTITIES.get().map_or_else(Vec::new, |e| {
        e.entities_matching(
            world,
            at.map(|v| v - radius),
            at.map(|v| v + radius),
            except,
            0,
        )
    })
}

/// Sensing.hasLineOfSight: use the native block ray rather than treating
/// every nonempty collision shape as a full cube.
fn visible(world: World<'_>, mob: Entity<'_>, from: Point, to: Point) -> bool {
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}

fn leave(s: &mut State, id: i32, now: u64) {
    if let Some(key) = s.brains.entry(id).or_default().group.take()
        && let Some(group) = s.groups.get_mut(&key)
        && group.remove_member(id, now)
    {
        s.groups.remove(&key);
    }
}

fn assign(s: &mut State, id: i32, key: GroupKey, now: u64) -> &mut Group {
    if s.brains.entry(id).or_default().group != Some(key) {
        leave(s, id, now);
        s.brains.entry(id).or_default().group = Some(key);
    }
    s.groups.entry(key).or_insert_with(|| Group {
        next_attack: now + 20,
        seen: now,
        ..Group::default()
    })
}

/// Nulljaw.alertNearbyNulljaws: a wild dragon alerts squads of at most four;
/// a tamed dragon retaliates alone.
fn retaliate(world: World<'_>, mob: Entity<'_>, attacker: i32, at: Point) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    // An accepted hit can alert the pack even if the hurt adult is seated,
    // mounted, or dying. Tactical eligibility is checked by the goal itself.
    if crate::eggs::is_juvenile(mob)
        || !entities
            .with_entity(world, attacker, |e| retaliation_enemy(world, mob, e))
            .unwrap_or(false)
    {
        return;
    }
    let mut responders = vec![(mobs.uuid(mob).unwrap_or_default(), mob.id())];
    if !taming::is_tamed(mob) {
        let (min, max) = mob.body().map_or_else(
            || (at.map(|v| v - 28.0), at.map(|v| v + 28.0)),
            |body| (body.min.map(|v| v - 28.0), body.max.map(|v| v + 28.0)),
        );
        for id in entities.entities_matching(world, min, max, mob.id(), 0) {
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
        let leader_id = crate::nulljaw_pack::combat_leader(world, squad);
        let leader = squad
            .iter()
            .find(|(_, id)| *id == leader_id)
            .map_or(squad[0].0, |(uuid, _)| *uuid);
        for &(_, id) in squad {
            entities.with_entity(world, id, |e| {
                set_combat_target(world, e, Some(attacker));
                mobs.set_no_gravity(e, true);
            });
            brain(id, |b| b.formation_leader = Some(leader));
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
    // Nulljaw.hurt alerts on accepted damage only. Native last-hurt memory
    // is not another alert event and may still contain an older attacker.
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
    sense_projectile(world, mob, view.position);
    if !eligible(mob) {
        set_combat_target(world, mob, None);
        return false;
    }
    refresh_player_target(world, mob, ai.target(mob));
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
        set_combat_target(world, mob, None);
    }
    let now = tick_count();
    let shulker_due = brain(mob.id(), |b| scan_due(&mut b.next_scan, now));
    let shulker = shulker_due
        .then(|| {
            near(world, view.position, 16.0, mob.id())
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
                .min_by(|a, b| a.1.total_cmp(&b.1))
        })
        .flatten();
    // Inherited DragonTargetingBehaviour supplies the swarm fallback at
    // priority 3, below assigned targets (0) and shulker hunting (1).
    let swarm_due = brain(mob.id(), |b| scan_due(&mut b.next_swarm_scan, now));
    let nearest = shulker.or_else(|| {
        if !swarm_due {
            return None;
        }
        let range = swarm_range(mob.attribute_value("minecraft:follow_range"));
        let (min, max) = mob.body().map_or_else(
            || {
                (
                    view.position.map(|v| v - range),
                    view.position.map(|v| v + range),
                )
            },
            |body| (body.min.map(|v| v - range), body.max.map(|v| v + range)),
        );
        entities
            .entities_matching(world, min, max, mob.id(), 0)
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |e| {
                        let d = distance2(e.view()?.position, view.position);
                        (MOBS
                            .get()
                            .and_then(|m| m.kind(e))
                            .and_then(|kind| kind.strip_prefix("saintsdragons:"))
                            .and_then(crate::swarm::damage)
                            .is_some()
                            && enemy(world, mob, e)
                            && d <= range * range
                            && crate::senses::recognizes(mob, e))
                        .then_some((id, d))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    });
    if let Some((id, _)) = nearest {
        set_combat_target(world, mob, Some(id));
    }
    false
}

fn scan_due(deadline: &mut u64, now: u64) -> bool {
    if now < *deadline {
        return false;
    }
    *deadline = now + 11;
    true
}

impl Group {
    fn needs_refresh(&self, requester: i32, now: u64) -> bool {
        now >= self.next_membership_refresh || !self.members.contains(&requester)
    }

    fn replace_members(&mut self, mut candidates: Vec<(Uuid, i32)>, now: u64) {
        let was_empty = self.members.is_empty();
        candidates.sort_unstable();
        candidates.dedup_by_key(|(uuid, _)| *uuid);
        self.members = candidates.into_iter().take(4).map(|(_, id)| id).collect();
        self.runs.retain(|id, _| self.members.contains(id));
        self.next_membership_refresh = now + 10;
        if was_empty && self.members.len() == 1 {
            self.next_attack = now;
        }
    }

    fn formation(&self, id: i32) -> (usize, usize) {
        self.members
            .iter()
            .position(|&m| m == id)
            .map_or((0, 1), |slot| (slot, self.members.len()))
    }

    fn remove_member(&mut self, id: i32, now: u64) -> bool {
        self.members.retain(|&member| member != id);
        if self.runs.remove(&id).is_some() && self.runs.is_empty() {
            self.next_attack = now + 32 + self.members.len().max(1) as u64 * 5;
        }
        self.members.is_empty()
    }

    fn directive(
        &mut self,
        id: i32,
        now: u64,
        at: Point,
        center: Point,
        angle: f64,
    ) -> (Phase, Point, bool) {
        self.seen = now;
        let count = self.members.len().max(1);
        let (slot, formation_size) = self.formation(id);
        let slot_angle =
            |n: usize, size: usize| angle + n as f64 * std::f64::consts::TAU / size as f64;
        if self.runs.is_empty() && now >= self.next_attack {
            let primary = self.next_slot % count;
            self.next_slot += 1;
            let mut launch = |n: usize, delay: u64| {
                if let Some(&member) = self.members.get(n) {
                    self.runs.insert(
                        member,
                        Run {
                            phase: Phase::Stage,
                            start: now + delay,
                            direction: radial(slot_angle(n, count)),
                            bite: None,
                            exit: None,
                        },
                    );
                }
            };
            launch(primary, 0);
            if count >= 3 && self.wave.is_multiple_of(2) {
                launch((primary + count / 2) % count, 6);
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
                self.next_attack = now + 32 + count as u64 * 5;
            }
        }
        let height =
            [2.5, 5.0, 3.75, 6.0][slot % 4] + (now as f64 * 0.08 + slot as f64 * 1.7).sin() * 0.45;
        let point = flight::add(
            flight::add(
                center,
                scale(
                    radial(slot_angle(slot, formation_size)),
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

fn defended_owner(world: World<'_>, mob: Entity<'_>, at: Point) -> Option<(i32, Point)> {
    let owner_uuid = taming::owner(mob)?;
    if !eligible(mob) {
        return None;
    }
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    let owner = mobs.by_uuid(world, &owner_uuid)?;
    let owner_at = entities.with_entity(world, owner, |e| {
        let view = e.view()?;
        (e.flags() & ENTITY_ALIVE != 0 && view.kind & ENTITY_LIVING != 0).then_some(view.position)
    })??;
    (distance2(at, owner_at) <= 48.0 * 48.0).then_some((owner, owner_at))
}

fn valid_projectile(world: World<'_>, id: i32, owner_at: Point) -> bool {
    ENTITIES.get().is_some_and(|entities| {
        entities
            .with_entity(world, id, |e| {
                e.type_id().trim_start_matches("minecraft:") == "shulker_bullet"
                    && e.flags() & ENTITY_ALIVE != 0
                    && e.projectile_owner().is_some_and(|shooter| {
                        entities.with_entity(world, shooter, |s| {
                            s.type_id().trim_start_matches("minecraft:") == "shulker"
                        }) == Some(true)
                    })
                    && e.view()
                        .is_some_and(|v| distance2(v.position, owner_at) <= 1600.0)
            })
            .unwrap_or(false)
    })
}

fn remembered_projectile(world: World<'_>, mob: Entity<'_>, at: Point) -> Option<i32> {
    let id = brain(mob.id(), |b| b.projectile)?;
    let (_, owner_at) = defended_owner(world, mob, at)?;
    valid_projectile(world, id, owner_at).then_some(id)
}

pub(crate) fn has_intercept(world: World<'_>, mob: Entity<'_>, at: Point) -> bool {
    remembered_projectile(world, mob, at).is_some()
}

// Called by the always-running targeting goal, even when idle, following
// the owner, mounted, or sitting. Combat only consumes valid sensor memory.
fn sense_projectile(world: World<'_>, mob: Entity<'_>, at: Point) {
    let defended = defended_owner(world, mob, at);
    let previous = brain(mob.id(), |b| b.projectile);
    let remembered_valid = defended.is_some_and(|(_, owner_at)| {
        previous.is_some_and(|id| valid_projectile(world, id, owner_at))
    });
    let due = brain(mob.id(), |b| {
        b.projectile_scan_due(defended.is_some(), remembered_valid)
    });
    if !due {
        return;
    }
    let (Some(entities), Some((owner, owner_at))) = (ENTITIES.get(), defended) else {
        return;
    };
    let Some(owner_body) = entities.with_entity(world, owner, |e| e.body()).flatten() else {
        return;
    };
    let owner_center = scale(flight::add(owner_body.min, owner_body.max), 0.5);
    let selected = entities
        .entities_matching(
            world,
            owner_body.min.map(|v| v - 32.0),
            owner_body.max.map(|v| v + 32.0),
            mob.id(),
            0,
        )
        .into_iter()
        .filter_map(|id| {
            if !valid_projectile(world, id, owner_at) {
                return None;
            }
            entities
                .with_entity(world, id, |e| {
                    let v = e.view()?;
                    let targeted = e.projectile_owner().is_some_and(|shooter| {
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
}

fn approaching_owner(delta: Point, motion: Point) -> bool {
    flight::length_squared(delta) <= 64.0
        && delta.iter().zip(motion).map(|(x, y)| x * y).sum::<f64>() > 0.0
}

// AABB.intersects requires positive overlap on every axis, including at
// the boundary of the dragon's inflated projectile-eating volume.
fn projectile_in_eat_reach(
    own_min: Point,
    own_max: Point,
    bullet_min: Point,
    bullet_max: Point,
) -> bool {
    (0..3).all(|i| own_min[i] - 1.25 < bullet_max[i] && own_max[i] + 1.25 > bullet_min[i])
}

fn sound(world: World<'_>, mob: Entity<'_>, original: &str, fallback: &str) {
    if let Some(effects) = EFFECTS.get() {
        let sound = if cfg!(feature = "original-assets") {
            original
        } else {
            fallback
        };
        effects.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, 1.0, 1.0);
    }
}

/// Strict-air tactical intent, backed by the same bounded route planner
/// as ordinary Nulljaw movement. Pending routes still check local motion.
fn fly(world: World<'_>, mob: Entity<'_>, at: Point, target: Point, speed: f64) {
    let Some(body) = mob.body() else { return };
    let waypoint = crate::flight_route::waypoint(world, mob, at, target, false);
    let delta = flight::offset(waypoint, at);
    let length = flight::length_squared(delta).sqrt();
    let mut motion = scale(delta, speed / length.max(speed).max(1.0e-8));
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

fn stop_flight(mob: Entity<'_>) {
    brain(mob.id(), |b| b.movement = None);
    crate::flight_route::forget(mob.id());
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
}

fn tactical_fly(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    mode: MovementMode,
    target: Point,
    speed: f64,
    now: u64,
) {
    let pathing = crate::flight_route::is_pathing(mob.id(), at);
    let (waypoint, changed) = brain(mob.id(), |b| {
        movement_intent(&mut b.movement, mode, target, now, pathing)
    });
    if changed {
        crate::flight_route::forget(mob.id());
    }
    fly(world, mob, at, waypoint, speed);
}

fn start_bite(world: World<'_>, mob: Entity<'_>, now: u64) -> bool {
    let started = brain(mob.id(), |b| b.begin_bite(now));
    if started {
        sound(
            world,
            mob,
            "saintsdragons:nulljaw_bite",
            "entity.spider.hurt",
        );
    }
    started
}

/// DragonMeleeGeometry.findBodySweepTargets: horizontal body facing, not rider pitch.
fn bite_sweep(at: Point, yaw: f32, width: f64, height: f64) -> (Point, Point, Point) {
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

// DragonMeleeGeometry orders hits by distance from the offset attack origin
// to the closest point of each target's box, rather than its entity position.
fn point_box_distance_squared(point: Point, min: Point, max: Point) -> f64 {
    (0..3)
        .map(|i| (min[i] - point[i]).max(point[i] - max[i]).max(0.0).powi(2))
        .sum()
}

fn boxes_overlap(min: Point, max: Point, other_min: Point, other_max: Point) -> bool {
    (0..3).all(|i| min[i] < other_max[i] && max[i] > other_min[i])
}

fn bite_tick(world: World<'_>, mob: Entity<'_>, now: u64) {
    if brain(mob.id(), |b| b.advance_bite(now)) {
        let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view())
        else {
            return;
        };
        let damage =
            crate::dragon_config::damage("nulljaw", "bite", 8.0) * hunger::melee_multiplier(mob);
        let Some(own) = mob.body() else { return };
        let width = own.max[0] - own.min[0];
        let height = own.max[1] - view.position[1];
        // Nulljaw.getControllingPassenger returns only the first passenger
        // if it is living; a nonliving passenger is not a mounted attacker.
        let mounted = MOBS.get().is_some_and(|m| {
            m.passengers(mob).first().is_some_and(|&id| {
                entities.with_entity(world, id, |e| {
                    e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                }) == Some(true)
            })
        });
        let (ids, direct) = match bite_victims(mounted, ai.target(mob)) {
            BiteVictims::Direct(id) => (vec![id], true),
            BiteVictims::Sweep => {
                let (origin, min, max) = bite_sweep(view.position, view.body_yaw, width, height);
                let mut targets: Vec<_> = entities
                    .entities_matching(world, min, max, mob.id(), 0)
                    .into_iter()
                    .filter_map(|id| {
                        entities
                            .with_entity(world, id, |e| {
                                let body = e.body()?;
                                (enemy(world, mob, e)
                                    && boxes_overlap(min, max, body.min, body.max))
                                .then_some((
                                    id,
                                    point_box_distance_squared(origin, body.min, body.max),
                                ))
                            })
                            .flatten()
                    })
                    .collect();
                targets.sort_by(|a, b| a.1.total_cmp(&b.1));
                (targets.into_iter().map(|(id, _)| id).collect(), false)
            }
            BiteVictims::None => return,
        };
        for target in ids {
            let valid = entities
                .with_entity(world, target, |e| {
                    let (Some(v), Some(body)) = (e.view(), e.body()) else {
                        return false;
                    };
                    enemy(world, mob, e)
                        && (!direct
                            || distance2(v.position, view.position)
                                <= reach(2.75, width, body.max[0] - body.min[0]).powi(2))
                })
                .unwrap_or(false);
            if valid && ai.attack(world, mob, target, damage) {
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
    let flight_speed = mob
        .attribute_value("minecraft:flying_speed")
        .unwrap_or(FLIGHT)
        .max(0.0);
    let can = eligible(mob);
    let bullet = if can
        && matches!(
            phase,
            goal_phase::CAN_START | goal_phase::CONTINUE | goal_phase::TICK
        ) {
        remembered_projectile(world, mob, view.position)
    } else {
        None
    };
    let range = follow_range_squared(mob.attribute_value("minecraft:follow_range"));
    let target = ai.target(mob).and_then(|id| {
        entities
            .with_entity(world, id, |e| {
                let (v, body) = (e.view()?, e.body()?);
                (enemy(world, mob, e) && distance2(v.position, view.position) <= range)
                    .then_some((id, v, body))
            })
            .flatten()
    });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            can && (bullet.is_some() || target.is_some())
        }
        goal_phase::START => {
            ai.stop(mob);
            mobs.set_no_gravity(mob, true);
            brain(mob.id(), |b| {
                b.movement = None;
                b.projectile_track = ProjectileTrack::default();
            });
            false
        }
        goal_phase::STOP => {
            state(|s| leave(s, mob.id(), formation_tick(world)));
            brain(mob.id(), |b| {
                b.projectile_track = ProjectileTrack::default()
            });
            ai.stop(mob);
            stop_flight(mob);
            false
        }
        goal_phase::TICK => {
            if let Some(id) = bullet {
                state(|s| leave(s, mob.id(), formation_tick(world)));
                if let Some(Some((v, body))) =
                    entities.with_entity(world, id, |e| Some((e.view()?, e.body()?)))
                {
                    let center = scale(flight::add(body.min, body.max), 0.5);
                    if let Some(own) = mob.body()
                        && projectile_in_eat_reach(own.min, own.max, body.min, body.max)
                    {
                        stop_flight(mob);
                        entities.with_entity(world, id, |e| e.discard());
                        brain(mob.id(), |b| {
                            b.projectile = None;
                            b.projectile_track = ProjectileTrack::default();
                            b.eat_until = now + 22;
                        });
                        sound(
                            world,
                            mob,
                            "saintsdragons:nulljaw_eat",
                            "entity.generic.eat",
                        );
                    } else {
                        let origin = mob
                            .body()
                            .map_or(view.position, |b| scale(flight::add(b.min, b.max), 0.5));
                        let intercept = brain(mob.id(), |b| {
                            b.projectile_track.predict(
                                id,
                                center,
                                v.motion,
                                origin,
                                flight_speed * 1.35,
                            )
                        });
                        let tracking = visible(
                            world,
                            mob,
                            flight::add(view.position, [0.0, mob.eye_height().unwrap_or(0.6), 0.0]),
                            center,
                        );
                        tactical_fly(
                            world,
                            mob,
                            view.position,
                            MovementMode::Projectile(id, tracking),
                            intercept,
                            flight_speed * 1.35,
                            now,
                        );
                        ai.look_at(mob, center);
                    }
                } else {
                    brain(mob.id(), |b| {
                        b.projectile_track = ProjectileTrack::default()
                    });
                    stop_flight(mob);
                }
                return false;
            }
            brain(mob.id(), |b| {
                if b.projectile_track.id.is_some() {
                    b.projectile_track = ProjectileTrack::default();
                }
            });
            let Some((id, v, body)) = target else {
                state(|s| leave(s, mob.id(), formation_tick(world)));
                stop_flight(mob);
                return false;
            };
            let center = flight::add(
                scale(flight::add(body.min, body.max), 0.5),
                scale(v.motion, 2.0),
            );
            let (Some(dimension), Some(own_uuid), Some(target_uuid)) = (
                world.dimension_id(),
                mobs.uuid(mob),
                entities.with_entity(world, id, |e| mobs.uuid(e)).flatten(),
            ) else {
                stop_flight(mob);
                return false;
            };
            let leader = brain(mob.id(), |b| *b.formation_leader.get_or_insert(own_uuid));
            let key = GroupKey {
                dimension,
                leader,
                target: target_uuid,
            };
            let formation_now = formation_tick(world);
            let refresh = state(|s| {
                if formation_now.is_multiple_of(100) {
                    s.groups.retain(|k, g| {
                        k.dimension != dimension || formation_now.saturating_sub(g.seen) <= 200
                    });
                }
                assign(s, mob.id(), key, formation_now).needs_refresh(mob.id(), formation_now)
            });
            // Java refreshes membership around the target, independently of
            // whether each other member's tactical goal has ticked yet.
            let candidates = refresh.then(|| {
                let radius = mob
                    .attribute_value("minecraft:follow_range")
                    .unwrap_or(FOLLOW)
                    .max(28.0);
                let mut candidates = vec![(own_uuid, mob.id())];
                for member in entities.entities_matching(
                    world,
                    body.min.map(|x| x - radius),
                    body.max.map(|x| x + radius),
                    mob.id(),
                    0,
                ) {
                    let same_leader = state(|s| {
                        s.brains.get(&member).and_then(|b| b.formation_leader) == Some(leader)
                    });
                    if same_leader
                        && let Some(Some(uuid)) = entities.with_entity(world, member, |e| {
                            (mobs.kind(e) == Some(KIND)
                                && e.flags() & ENTITY_ALIVE != 0
                                && !crate::eggs::is_juvenile(e)
                                && mobs.passengers(e).is_empty()
                                && ai.target(e) == Some(id))
                            .then(|| mobs.uuid(e))
                            .flatten()
                        })
                    {
                        candidates.push((uuid, member));
                    }
                }
                candidates
            });
            let (mode, waypoint, may_bite) = state(|s| {
                let group = assign(s, mob.id(), key, formation_now);
                if let Some(candidates) = candidates {
                    group.replace_members(candidates, formation_now);
                }
                let angle = formation_now as f64
                    * 0.035
                    * if target_uuid[15] & 1 != 0 { -1.0 } else { 1.0 };
                group.directive(mob.id(), formation_now, view.position, center, angle)
            });
            if may_bite
                && distance2(view.position, v.position)
                    <= reach(
                        1.5,
                        mob.body().map_or(WIDTH, |b| b.max[0] - b.min[0]),
                        body.max[0] - body.min[0],
                    )
                    .powi(2)
                && visible(
                    world,
                    mob,
                    flight::add(view.position, [0.0, mob.eye_height().unwrap_or(0.6), 0.0]),
                    flight::add(v.position, [0.0, (body.max[1] - body.min[1]) * 0.85, 0.0]),
                )
                && start_bite(world, mob, now)
            {
                state(|s| {
                    if let Some(run) = s
                        .groups
                        .get_mut(&key)
                        .and_then(|g| g.runs.get_mut(&mob.id()))
                    {
                        run.bite = Some(formation_now);
                    }
                });
            }
            let speed = match mode {
                Phase::Orbit => 0.9,
                Phase::Stage => 1.1,
                Phase::Dive => 1.4,
                Phase::Egress => 1.3,
            };
            tactical_fly(
                world,
                mob,
                view.position,
                MovementMode::Combat(id, mode),
                waypoint,
                flight_speed * speed,
                now,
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
    fn mounted_combat_uses_outermost_living_mount_and_follows_dismount() {
        let mut chain = HashMap::from([(1, (2, true)), (2, (3, false)), (3, (4, true))]);
        assert_eq!(living_mount(1, |id| chain.get(&id).copied()), 4);
        chain.insert(3, (4, false));
        assert_eq!(living_mount(1, |id| chain.get(&id).copied()), 2);
        chain.remove(&1);
        assert_eq!(living_mount(1, |id| chain.get(&id).copied()), 1);
        chain.insert(1, (5, false));
        assert_eq!(living_mount(1, |id| chain.get(&id).copied()), 1);
    }

    #[test]
    fn projectile_sensor_tracks_and_cools_down_only_with_eligible_owner() {
        let mut brain = Brain::default();
        assert!(brain.projectile_scan_due(true, false));
        assert_eq!(brain.projectile_scan_cooldown, 4);
        brain.projectile = Some(7);
        assert!(!brain.projectile_scan_due(true, true));
        assert_eq!(brain.projectile, Some(7));
        assert_eq!(brain.projectile_scan_cooldown, 3);
        // Mount, sit or move beyond the defender range: erase memory and
        // preserve cooldown until an owner can be defended again.
        assert!(!brain.projectile_scan_due(false, false));
        assert_eq!(brain.projectile, None);
        assert_eq!(brain.projectile_scan_cooldown, 3);
        for expected in [2, 1, 0] {
            assert!(!brain.projectile_scan_due(true, false));
            assert_eq!(brain.projectile_scan_cooldown, expected);
        }
        assert!(brain.projectile_scan_due(true, false));
        brain.projectile = Some(8);
        for _ in 0..5 {
            assert!(!brain.projectile_scan_due(true, true));
        }
        assert_eq!(brain.projectile, Some(8));
        assert!(brain.projectile_scan_due(true, false));
        assert_eq!(brain.projectile, None);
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
        assert!(brain.begin_bite(129));
        assert!(brain.advance_bite(135));
        assert!(!brain.advance_bite(135));
    }

    #[test]
    fn target_retention_observes_live_follow_attribute_with_released_minimum() {
        assert_eq!(follow_range_squared(None), 48.0 * 48.0);
        assert_eq!(follow_range_squared(Some(8.0)), 16.0 * 16.0);
        assert_eq!(follow_range_squared(Some(32.0)), 32.0 * 32.0);
        assert_eq!(follow_range_squared(Some(96.0)), 96.0 * 96.0);
    }

    #[test]
    fn swarm_acquisition_uses_its_own_range_and_scan_deadline() {
        assert_eq!(swarm_range(Some(16.0)), 32.0);
        assert_eq!(swarm_range(Some(64.0)), 64.0);
        let mut shulker = 0;
        let mut swarm = 0;
        assert!(scan_due(&mut shulker, 100));
        assert!(scan_due(&mut swarm, 105));
        assert!(!scan_due(&mut shulker, 110));
        assert!(scan_due(&mut shulker, 111));
        assert!(!scan_due(&mut swarm, 111));
        assert!(scan_due(&mut swarm, 116));
    }

    #[test]
    fn mounted_sweep_requires_positive_box_overlap() {
        let (_, min, max) = bite_sweep([0.0; 3], 90.0, 1.2, 1.15);
        let mut target_min = min;
        let mut target_max = max;
        target_min[0] = max[0];
        target_max[0] = max[0] + 1.0;
        assert!(!boxes_overlap(min, max, target_min, target_max));
        target_min[0] -= 0.01;
        assert!(boxes_overlap(min, max, target_min, target_max));
        target_min[1] = max[1];
        target_max[1] = max[1] + 1.0;
        assert!(!boxes_overlap(min, max, target_min, target_max));
    }

    #[test]
    fn last_chance_requires_close_approaching_bullet() {
        assert!(approaching_owner([8.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!approaching_owner([8.1, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!approaching_owner([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]));
    }

    #[test]
    fn projectile_eat_requires_overlap_not_boundary_contact() {
        let min = [0.0; 3];
        let max = [1.0; 3];
        assert!(projectile_in_eat_reach(
            min,
            max,
            [2.24, 0.0, 0.0],
            [2.5, 0.25, 0.25]
        ));
        assert!(!projectile_in_eat_reach(
            min,
            max,
            [2.25, 0.0, 0.0],
            [2.5, 0.25, 0.25]
        ));
        assert!(!projectile_in_eat_reach(
            min,
            max,
            [-1.5, 0.0, 0.0],
            [-1.25, 0.25, 0.25]
        ));
        assert!(!projectile_in_eat_reach(
            min,
            max,
            [0.0, 2.25, 0.0],
            [0.25, 2.5, 0.25]
        ));
    }

    #[test]
    fn cloak_uuid_matches_vanilla_int_array() {
        let cloak = Cloak {
            remaining: 6000,
            rider: fastnbt::IntArray::new(vec![0x01020304, 0x05060708, -1, 0]),
        };
        let loaded: Cloak = fastnbt::from_bytes(&fastnbt::to_bytes(&cloak).unwrap()).unwrap();
        assert_eq!(loaded.remaining, 6000);
        assert_eq!(Cloak::new(loaded.uuid()).rider, loaded.rider);
        assert_eq!(
            loaded.uuid(),
            [1, 2, 3, 4, 5, 6, 7, 8, 255, 255, 255, 255, 0, 0, 0, 0]
        );
    }
    #[test]
    fn teleport_stops_at_first_obstruction_and_requires_one_block() {
        assert_eq!(teleport_distance(|_| true), Some(16.0));
        assert_eq!(teleport_distance(|d| d < 5.0), Some(4.5));
        assert_eq!(teleport_distance(|d| d < 1.0), None);
        assert_eq!(teleport_distance(|d| d != 0.5), None);
    }

    #[test]
    fn rider_bite_sweep_uses_body_forward_offset() {
        let (origin, min, max) = bite_sweep([0.0; 3], 0.0, 1.2, 1.15);
        assert!((origin[2] - 2.17).abs() < 1e-8);
        assert!((min[2] + 1.13).abs() < 1e-8);
        assert!((max[2] - 8.22).abs() < 1e-8);
        assert_eq!(min[0], -3.3);
        assert_eq!(max[0], 3.3);
        let (_, min, max) = bite_sweep([0.0; 3], 0.0, 2.4, 2.3);
        assert!((max[2] - 8.64).abs() < 1e-8);
        assert!((min[1] - (2.3 * 0.52 - 3.3)).abs() < 1e-8);
    }
    #[test]
    fn mounted_bite_orders_by_nearest_box_face_from_offset_origin() {
        let (origin, _, _) = bite_sweep([0.0; 3], 0.0, 1.2, 1.15);
        let large = point_box_distance_squared(origin, [-1.0, 0.0, 2.0], [1.0, 2.0, 7.0]);
        let small = point_box_distance_squared(origin, [-0.5, 0.0, 3.0], [0.5, 1.0, 3.5]);
        assert_eq!(large, 0.0);
        assert!((small - 0.83_f64.powi(2)).abs() < 1e-8);
        assert!(large < small);
        assert_eq!(
            point_box_distance_squared([0.0; 3], [1.0, 2.0, 3.0], [4.0; 3]),
            14.0
        );
    }
    #[test]
    fn village_defenders_include_ivy_and_both_villager_types() {
        for kind in [
            "villager",
            "minecraft:wandering_trader",
            "minecraft:iron_golem",
        ] {
            assert!(village_defender(kind, None));
        }
        assert!(village_defender("minecraft:zombie", Some(crate::ivy::KIND)));
        assert!(!village_defender("minecraft:ravager", None));
    }
    #[test]
    fn bite_and_intercept_geometry() {
        assert_eq!(reach(2.75, 1.2, 1.2), 3.95);
        assert_eq!(reach(1.5, 1.2, 1.2), 2.7);
        assert_eq!(reach(2.75, 2.4, 1.2), 4.55);
        assert!((intercept_time([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 1.0) - 5.0).abs() < 1e-8);
        assert_eq!(intercept_time([10.0, 0.0, 0.0], [0.0; 3], 2.0), 5.0);
    }
    #[test]
    fn projectile_prediction_blends_observed_motion_and_resets_on_new_bullet() {
        let mut track = ProjectileTrack::default();
        let point = track.predict(1, [10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0; 3], 1.0);
        assert_eq!(point, [5.0, 0.0, 0.0]);
        track.predict(1, [8.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0; 3], 1.0);
        assert!((track.velocity[0] + 1.105).abs() < 1.0e-8);
        let point = track.predict(2, [0.0, 20.0, 0.0], [0.0; 3], [0.0; 3], 1.0);
        assert_eq!(track.velocity, [0.0; 3]);
        assert_eq!(track.lead, 10.0);
        assert_eq!(point, [0.0, 20.0, 0.0]);
        track.predict(2, [0.0, 0.1, 0.0], [0.0; 3], [0.0; 3], 1.0);
        assert_eq!(track.lead, 1.5);
    }
    #[test]
    fn tactical_intent_refreshes_at_phase_cadence_and_on_route_or_target_change() {
        let mut intent = None;
        let zero = [0.0; 3];
        let near = [1.0, 0.0, 0.0];
        for (phase, interval) in [
            (Phase::Orbit, 8),
            (Phase::Stage, 5),
            (Phase::Dive, 2),
            (Phase::Egress, 5),
        ] {
            let mode = MovementMode::Combat(7, phase);
            assert_eq!(
                movement_intent(&mut intent, mode, zero, 10, true),
                (zero, true)
            );
            assert_eq!(
                movement_intent(&mut intent, mode, near, 10 + interval - 1, true),
                (zero, false)
            );
            assert_eq!(
                movement_intent(&mut intent, mode, near, 10 + interval, true),
                (near, false)
            );
        }
        let mode = MovementMode::Combat(7, Phase::Egress);
        assert_eq!(
            movement_intent(&mut intent, mode, [5.0, 0.0, 0.0], 16, true).0,
            [5.0, 0.0, 0.0]
        );
        assert_eq!(movement_intent(&mut intent, mode, zero, 17, false).0, zero);
        assert!(
            movement_intent(
                &mut intent,
                MovementMode::Combat(8, Phase::Egress),
                zero,
                18,
                true
            )
            .1
        );
        let blocked = MovementMode::Projectile(9, false);
        assert!(movement_intent(&mut intent, blocked, zero, 20, true).1);
        assert_eq!(
            movement_intent(&mut intent, blocked, near, 24, true).0,
            zero
        );
        assert_eq!(
            movement_intent(&mut intent, blocked, [3.0, 0.0, 0.0], 24, true).0,
            [3.0, 0.0, 0.0]
        );
        let tracking = MovementMode::Projectile(9, true);
        assert!(movement_intent(&mut intent, tracking, zero, 25, true).1);
        assert_eq!(
            movement_intent(&mut intent, tracking, near, 26, true).0,
            near
        );
    }
    #[test]
    fn pincer_is_staggered_and_committed_bite_exits() {
        let mut group = Group {
            members: vec![1, 2, 3, 4],
            ..Group::default()
        };
        let center = [0.0; 3];
        assert_eq!(
            group.directive(1, 10, [10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Dive
        );
        assert_eq!(
            group.directive(3, 15, [-10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Orbit
        );
        assert_eq!(
            group.directive(3, 16, [-10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Dive
        );
        group.runs.get_mut(&1).unwrap().bite = Some(11);
        assert_eq!(group.directive(1, 18, center, center, 0.0).0, Phase::Egress);
    }
    #[test]
    fn formation_refresh_uses_uuid_slots_warmup_and_live_membership() {
        let mut group = Group {
            next_attack: 120,
            ..Group::default()
        };
        let center = [0.0; 3];
        let candidates = vec![
            ([4; 16], 14),
            ([2; 16], 12),
            ([5; 16], 15),
            ([1; 16], 11),
            ([3; 16], 13),
        ];
        group.replace_members(candidates, 100);
        assert_eq!(group.members, [11, 12, 13, 14]);
        assert_eq!(group.formation(13), (2, 4));
        assert_eq!(group.formation(15), (0, 1));
        assert!(!group.needs_refresh(13, 109));
        assert!(group.needs_refresh(13, 110));
        assert!(group.needs_refresh(15, 101));
        assert_eq!(
            group.directive(11, 119, [10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Orbit
        );
        assert_eq!(
            group.directive(11, 120, [10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Dive
        );
        assert!(group.runs.contains_key(&13));
        assert_eq!(
            group.directive(13, 125, [-10.0, 3.5, 0.0], center, 0.0).0,
            Phase::Orbit
        );
        group.replace_members(vec![([1; 16], 11), ([2; 16], 12)], 130);
        assert!(!group.runs.contains_key(&13));
        assert!(!group.remove_member(11, 131));
        assert_eq!(group.next_attack, 168);
        assert!(group.remove_member(12, 132));
        let mut solo = Group {
            next_attack: 220,
            ..Group::default()
        };
        solo.replace_members(vec![([1; 16], 11)], 200);
        assert_eq!(solo.next_attack, 200);
    }
    #[test]
    fn formation_slots_include_low_unsigned_uuids_after_first_query_page() {
        let mut group = Group::default();
        let mut candidates: Vec<(Uuid, i32)> = (1_i32..=300)
            .rev()
            .map(|id| {
                let mut uuid = [0; 16];
                uuid[12..].copy_from_slice(&(id as u32).to_be_bytes());
                (uuid, id)
            })
            .collect();
        // A signed Java long comparison would incorrectly put this first.
        candidates.push(([0xff; 16], 301));
        group.replace_members(candidates, 0);
        assert_eq!(group.members, [1, 2, 3, 4]);
    }
    #[test]
    fn attack_run_uses_exact_timeouts_and_keeps_committed_exit() {
        let mut group = Group {
            members: vec![1],
            ..Group::default()
        };
        let center = [0.0; 3];
        let far = [30.0, 30.0, 30.0];
        assert_eq!(group.directive(1, 10, far, center, 0.0).0, Phase::Stage);
        assert_eq!(group.directive(1, 64, far, center, 0.0).0, Phase::Stage);
        assert_eq!(group.directive(1, 65, far, center, 0.0).0, Phase::Dive);
        assert_eq!(group.directive(1, 99, far, center, 0.0).0, Phase::Dive);
        let exit = group.directive(1, 100, far, center, 0.0);
        assert_eq!(exit, (Phase::Egress, [-11.0, 3.0, 0.0], false));
        assert_eq!(group.directive(1, 154, far, [5.0, 0.0, 0.0], 1.0), exit);
        assert_eq!(group.directive(1, 155, far, center, 0.0).0, Phase::Orbit);
        assert_eq!(group.next_attack, 192);
    }
}
