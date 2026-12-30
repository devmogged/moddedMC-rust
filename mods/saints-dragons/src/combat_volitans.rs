//! Volitans combat from Saint's Dragons 0.9.88.
use crate::codex::traits::bonuses;
use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, TAGS,
    abilities::enemy,
    combat_raevyx::learning,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    Pos,
    abi::CollisionBox,
    content::{BlockUpdate, UPDATE_ALL, World},
    effects::{ParticleOption, SOUND_NEUTRAL},
    entities::{
        ENTITY_PLAYER, Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION,
        SET_YAW,
    },
    mob_ai::goal_phase,
    mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    player_actions::{ACTION_PRESSED, ACTION_RELEASED},
    tick_count,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

pub const TARGET: u64 = 130;
pub const COMBAT: u64 = 131;
const KEY: &str = "saintsdragons:volitans_combat";
mod air;
mod breath;
mod ridden;
pub(crate) mod water;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attack {
    Bite,
    Claw,
    Gore,
    Breath,
    Orb,
    Roar,
    Burrow,
    Ultimate,
    Flex,
}
impl Attack {
    fn name(self) -> &'static str {
        match self {
            Self::Bite => "bite",
            Self::Claw => "claw",
            Self::Gore => "horn_gore",
            Self::Breath => "breath",
            Self::Orb => "poison_ball",
            Self::Roar => "roar",
            Self::Burrow => "burrow",
            Self::Ultimate => "ultimate",
            Self::Flex => "flex",
        }
    }
    fn melee(self) -> bool {
        matches!(self, Self::Bite | Self::Claw | Self::Gore)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Medium {
    Ground,
    Water,
    Air,
}
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    last: String,
    ready: [i64; 7],
    major: i64,
    cadence: i64,
    energy: f32,
    energy_tick: i64,
    poison_energy: f32,
    poison_energy_tick: i64,
    poison_depleted: bool,
    poison_last: bool,
    rider_ready: [i64; 9],
    rider_gore: bool,
    depleted: bool,
    // The selected breath mode survives stopping the ability and unloading.
    breath_poison: bool,
    temp_invuln_ticks: u64,
    feeding_cooldown_ticks: i32,
}
impl Default for Saved {
    fn default() -> Self {
        Self {
            last: "none".into(),
            ready: [0; 7],
            major: 0,
            cadence: 0,
            energy: 1.0,
            energy_tick: 0,
            poison_energy: 1.0,
            poison_energy_tick: 0,
            poison_depleted: false,
            poison_last: false,
            rider_ready: [0; 9],
            rider_gore: false,
            depleted: false,
            breath_poison: false,
            temp_invuln_ticks: 0,
            feeding_cooldown_ticks: 0,
        }
    }
}
fn saved(mob: Entity<'_>) -> Saved {
    mob.data(KEY)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}
fn save(mob: Entity<'_>, state: &Saved) {
    if let Ok(bytes) = fastnbt::to_bytes(state) {
        mob.set_data(KEY, &bytes);
    }
}
fn start_feeding(state: &mut Saved, ticks: u64) -> bool {
    if state.feeding_cooldown_ticks > 0 {
        return false;
    }
    state.feeding_cooldown_ticks = ticks.min(i32::MAX as u64) as i32;
    true
}

pub(crate) fn start_eating(mob: Entity<'_>, ticks: u64) -> bool {
    let mut state = saved(mob);
    if !start_feeding(&mut state, ticks) {
        return false;
    }
    if ticks > 0 {
        save(mob, &state);
    }
    true
}
fn now(world: World<'_>) -> i64 {
    world.game_time().unwrap_or(tick_count() as i64)
}
fn energy(s: &Saved, _time: i64, _poison: bool) -> f32 {
    s.energy
}

fn refresh_breath(s: &mut Saved, time: i64, poison: bool) {
    let value = energy(s, time, poison);
    s.energy = value;
    s.depleted &= value < 0.20;
    touch_breath(s, time, poison);
}

fn touch_breath(s: &mut Saved, time: i64, _poison: bool) {
    s.energy_tick = time;
    // Both Java NBT fields represent one gauge. Keep the old serialized fields
    // synchronized for compatibility with existing saves and debug consumers.
    s.poison_energy_tick = time;
    s.poison_energy = s.energy;
    s.poison_depleted = s.depleted;
}

// VolitansBreathAbility resets the mode on both normal completion and interruption.
fn finish_breath_state(s: &mut Saved, time: i64) {
    s.breath_poison = false;
    touch_breath(s, time, false);
}

fn breath_available(s: &Saved, time: i64, _poison_allowed: bool) -> f32 {
    energy(s, time, false)
}

// Java advances these counters only on a loaded dragon's server tick.
fn advance_saved(s: &mut Saved, breathing: bool, regen: f32) -> bool {
    let mut changed = false;
    if s.feeding_cooldown_ticks > 0 {
        s.feeding_cooldown_ticks -= 1;
        changed = true;
    }
    if s.temp_invuln_ticks > 0 {
        s.temp_invuln_ticks -= 1;
        changed = true;
    }
    if !breathing && s.energy < 1.0 {
        s.energy = (s.energy + regen.max(0.0)).min(1.0);
        s.depleted &= s.energy < 0.20;
        s.poison_energy = s.energy;
        s.poison_depleted = s.depleted;
        changed = true;
    }
    changed
}

fn poison_allowed(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    !venom_neutralized(mob)
        && ENTITIES.get().is_some_and(|e| {
            e.with_entity(world, id, |e| !poison_immune(e))
                .unwrap_or(false)
        })
}

const BREATH_STARTUP: u64 = 17;
const BREATH_LOOP_TICKS: u32 = 800;
const ORB_READY_TICKS: u64 = 13;
// VolitansPoisonBallAbility.java:104-123 counts the shoot cue tick as release tick 1.
const ORB_RELEASE_TICK_OFFSET: u64 = 7;
const BURROW_STARTUP: u64 = 14;
const BURROW_ACTIVE_MAX: u64 = 300;
const BURROW_RECOVERY: u64 = 52;
const BURROW_TAKEOFF_BUFFER: u64 = 8;
const DASH_VERTICAL_DRAG: f64 = 0.95;
const DASH_COOLDOWN: u64 = 30;
const FORWARD_DASH_TICKS: u64 = 25;
const BACK_DASH_TICKS: u64 = 8;
const SIDE_DODGE_TICKS: u64 = 7;
const DASH_RECOVERY_TICKS: u64 = 5;
const DASH_RECOVERY_DRAG: f64 = 0.82;
const DASH_HORIZONTAL_DRAG: f64 = 0.90;
const FORWARD_DASH_DISTANCE: f64 = 26.0;
const BACK_DASH_DISTANCE: f64 = 12.0;
const SIDE_DODGE_DISTANCE: f64 = 7.0;
mod burrow_visuals;
pub(crate) use burrow_visuals::timed_falling as timed_slam_debris;
pub(crate) use burrow_visuals::{require as require_burrow_visuals, tick as tick_burrow_visuals};

fn breath_duration() -> u64 {
    BREATH_STARTUP
        + (crate::dragon_config::extra("volitans", "breath_active_ticks_max", 240.0).round() as u64)
            .clamp(1, 1200)
}

fn breath_loop_due(age: u64) -> bool {
    age.checked_sub(BREATH_STARTUP)
        .is_some_and(|ticks| ticks.is_multiple_of(u64::from(BREATH_LOOP_TICKS)))
}

fn drain_breath(s: &mut Saved, drain: f32, _poison: bool) -> bool {
    s.energy = (s.energy - drain.max(0.0)).clamp(0.0, 1.0);
    if s.energy >= 0.20 {
        s.depleted = false;
    }
    if s.energy <= 0.01 {
        s.depleted = true;
    }
    s.poison_energy = s.energy;
    s.poison_depleted = s.depleted;
    !s.depleted
}

fn breath_drain() -> f32 {
    crate::dragon_config::extra("volitans", "breath_drain_per_tick", 1.0 / 240.0) as f32
}

// VolitansBreathAbility throttles emission by the dragon's own tick count.
fn breath_emission_tick(entity_age: Option<i32>, world_tick: u64) -> Option<u64> {
    let tick = entity_age.map_or(world_tick, |age| age as u64);
    tick.is_multiple_of(2).then_some(tick)
}

fn bite_push(v: EntityView, motion: [f64; 3]) -> [f64; 3] {
    bite_push_direction(v.yaw, v.pitch, motion)
}

fn bite_push_direction(yaw: f32, pitch: f32, motion: [f64; 3]) -> [f64; 3] {
    let f = look_dir(yaw, pitch);
    add(motion, [f[0] * 0.30, 0.1, f[2] * 0.30])
}

struct Action {
    kind: Attack,
    target: i32,
    start: u64,
    duration: u64,
    medium: Medium,
    poison: bool,
    hit: HashSet<i32>,
    exit: Option<(u64, bool)>,
    burrow_origin: [f64; 3],
    burrow_progress: u64,
    burrow_particle_pos: Option<[f64; 3]>,
    burrow_chunk_pos: Option<[f64; 3]>,
    burrow: BurrowPursuit,
    rider: bool,
    left_claw: bool,
    released: bool,
    learning_firing: u32,
    shot_grace: breath::ShotGrace,
    learning_outcome: learning::Outcome,
    breath_extended: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ShotKind {
    Water,
    Poison,
    Spine,
    DashSpine,
}
struct Shot {
    kind: ShotKind,
    pos: [f64; 3],
    velocity: [f64; 3],
    age: u32,
    display: Option<i32>,
    learning_token: u64,
    spine_damage: f32,
    breath_stats: Option<crate::dragon_config::VolitansBreathStats>,
    breath_section: Option<breath::Section>,
}
#[derive(Default)]
struct Runtime {
    action: Option<Action>,
    breath_aim: Option<(i32, u64, [f64; 3])>,
    last_breath_mode: Option<bool>,
    water_bursts: u8,
    melee_animation: [Option<TimedClip>; 3],
    movement_animation: Option<TimedClip>,
    slam_impact_animation: Option<TimedClip>,
    shots: Vec<Shot>,
    last_breath_emission: Option<u64>,
    breath_hits: HashMap<[u8; 16], i64>,
    spine_drop_until: i32,
    last_hurt: Option<i32>,
    owner_hurt: Option<(i32, i32)>,
    engagement: u64,
    repath: u64,
    next_burrow: u64,
    burrow_retreat_ticks: u64,
    burrow_route_progress: Option<([f64; 3], u64)>,
    last_target: Option<i32>,
    opener_used: bool,
    water: water::Course,
    water_entry: water::Entry,
    air: air::Course,
    reactive_ready: u64,
    breath_end_until: u64,
    rider: RiderRuntime,
    water_preference: WaterPreference,
    flight_visuals: FlightVisuals,
    burrow_shaking: bool,
    sitting: SitTransition,
}

impl Runtime {
    // VolitansBreathStream shares one emission gate and bounded stream across
    // every caller, without evicting unrelated spine projectiles.
    fn emit_breath(
        &mut self,
        tick: u64,
        origin: [f64; 3],
        direction: [f64; 3],
        poison: bool,
        learning_token: u64,
        stats: crate::dragon_config::VolitansBreathStats,
    ) {
        if self.last_breath_emission == Some(tick) {
            return;
        }
        let Some(section) = breath::Section::new(direction) else {
            return;
        };
        self.last_breath_emission = Some(tick);
        if self
            .shots
            .iter()
            .filter(|shot| shot.breath_section.is_some())
            .count()
            >= breath::LIFETIME as usize
            && let Some(oldest) = self
                .shots
                .iter()
                .position(|shot| shot.breath_section.is_some())
        {
            self.shots.remove(oldest);
        }
        self.shots.push(Shot {
            kind: if poison {
                ShotKind::Poison
            } else {
                ShotKind::Water
            },
            pos: origin,
            velocity: unit(direction).map(|x| x * breath::SPEED),
            age: 0,
            display: None,
            learning_token,
            spine_damage: 0.0,
            breath_stats: Some(stats),
            breath_section: Some(section),
        });
    }
}

#[derive(Default)]
struct SitTransition {
    progress: u8,
    transition: Option<(&'static str, u8)>,
}

impl SitTransition {
    fn tick(&mut self, ordered: bool, wet: bool, mounted: bool) -> Option<&'static str> {
        if wet || (!ordered && mounted) {
            *self = Self::default();
            return None;
        }
        if let Some((clip, remaining)) = self.transition {
            self.transition = (remaining > 1).then(|| (clip, remaining - 1));
        }
        if ordered {
            if (self.progress == 0 || self.transition.is_some_and(|(c, _)| c == "sit_up"))
                && !self.transition.is_some_and(|(c, _)| c == "sit_down")
            {
                self.transition = Some(("sit_down", 50));
            }
            self.progress = (self.progress + 1).min(50);
        } else if self.progress > 0 {
            if (self.progress == 50 || self.transition.is_some_and(|(c, _)| c == "sit_down"))
                && !self.transition.is_some_and(|(c, _)| c == "sit_up")
            {
                self.transition = Some(("sit_up", 25));
            }
            self.progress = self.progress.saturating_sub(2);
        }
        self.transition.map(|(c, _)| c).or(ordered.then_some("sit"))
    }
}

pub(crate) fn sitting_transition(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| rt.sitting.transition.is_some())
}

#[derive(Default)]
struct FlightVisuals {
    pitch: f64,
    rider_pitch: f64,
    vertical_smoothing: bool,
    yaw: Option<f32>,
    bank_yaw: f64,
    bank: f64,
    roll: crate::rider_flight::Roll,
}

fn barrel_roll_delta(allowed: bool, input: [f64; 3]) -> f64 {
    // DragonRideInputHandler sends the raw strafe and forward axes; the
    // ridden movement controller's 0.45/0.9 scaling is not used for rolls.
    if allowed && input[2] > 0.1 && input[0].abs() > 0.1 {
        input[0] * 0.275
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct VisualRider {
    raw: f64,
    moving: bool,
    up: bool,
    down: bool,
    key_pitch: bool,
}

impl FlightVisuals {
    fn tick_pitch(
        &mut self,
        flying: bool,
        landing: bool,
        wet: bool,
        velocity: [f64; 3],
        rider: Option<VisualRider>,
    ) {
        if !flying && !landing && !wet {
            self.pitch = 0.0;
            self.rider_pitch = 0.0;
            self.vertical_smoothing = false;
            return;
        }
        let (target, slow) = if let Some(r) = rider {
            let vertical = r.up != r.down;
            let release = self.vertical_smoothing && !vertical && !r.key_pitch;
            let slow = vertical || release;
            let blend = if slow { 0.18 } else { 0.35 };
            let mut target = 0.0;
            if r.raw != 0.0 || r.key_pitch || r.moving || vertical || release {
                self.rider_pitch = self.rider_pitch * (1.0 - blend) + r.raw * blend;
                target = self
                    .rider_pitch
                    .clamp(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
            } else {
                self.rider_pitch = 0.0;
                self.vertical_smoothing = false;
            }
            if landing {
                target = 35_f64.to_radians();
            }
            (target, slow)
        } else {
            let horizontal = velocity[0].hypot(velocity[2]);
            let mut target = if wet {
                if horizontal > 0.05 {
                    (-velocity[1]).atan2(horizontal)
                } else {
                    0.0
                }
            } else if length_squared(velocity) > 0.06 * 0.06 && velocity[1].abs() >= 0.06 {
                let pitch = (-velocity[1]).atan2(horizontal.max(0.08));
                if pitch.abs() < 4_f64.to_radians() {
                    0.0
                } else {
                    pitch
                }
            } else {
                0.0
            };
            if landing {
                target = target.max(18_f64.to_radians());
            }
            (target, false)
        };
        self.pitch += (target - self.pitch) * if slow { 0.18 } else { 0.35 };
        self.vertical_smoothing = rider.is_some_and(|r| {
            r.up != r.down
                || (self.vertical_smoothing
                    && !r.up
                    && !r.down
                    && (self.pitch - target).abs() > 0.01)
        });
        if self.pitch.abs() < 0.001 {
            self.pitch = 0.0;
        }
    }

    fn tick_bank(&mut self, flying: bool, collided: bool, yaw: f32) {
        let previous = self.yaw.replace(yaw).unwrap_or(yaw);
        if !flying {
            self.bank_yaw = 0.0;
            self.bank = 0.0;
        } else if collided {
            self.bank_yaw *= 0.45;
            self.bank *= 0.45;
        } else {
            let change = f64::from((yaw - previous + 180.0).rem_euclid(360.0) - 180.0);
            self.bank_yaw = self.bank_yaw * 0.70 + change * 0.30;
            self.bank += ((self.bank_yaw * 5.5).clamp(-90.0, 90.0) - self.bank) * 0.32;
        }
        if self.bank.abs() < 0.01 {
            self.bank = 0.0;
        }
    }
}

pub(crate) fn visual_angles(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> (f64, f64, f64) {
    let Some(mobs) = MOBS.get() else {
        return (0.0, 0.0, 0.0);
    };
    let wet = mob.water_contact().map_or_else(
        || medium(world, view) == Medium::Water,
        |(wet, eyes, _)| wet || eyes,
    );
    let passenger = mobs.passengers(mob).first().copied().and_then(|id| {
        ENTITIES
            .get()?
            .with_entity(world, id, |player| {
                let v = player.view()?;
                if v.kind & ENTITY_PLAYER == 0 {
                    return None;
                }
                Some((
                    v.pitch,
                    player.body()?.input,
                    mobs.player_input(player).unwrap_or_default(),
                ))
            })
            .flatten()
    });
    let collided = mobs.movement_collided(mob).unwrap_or(false);
    with_runtime(mob, |rt| {
        let flying = if passenger.is_some() {
            rt.rider.movement.aerial()
        } else {
            !view.on_ground && !wet
        };
        let landing = crate::flight::landing(mob.id()) == Some(true)
            || rt.air.is_landing()
            || rt.rider.movement.landing();
        let rider = passenger.map(|(pitch, input, keys)| {
            let up = rt.rider.ascend || keys & PLAYER_INPUT_JUMP != 0;
            let down = rt.rider.descend;
            let key_pitch = rt.rider.key_pitch;
            let raw = if key_pitch {
                match (up, down) {
                    (true, false) => -25.0,
                    (false, true) => 25.0,
                    _ => 0.0,
                }
            } else if flying {
                crate::rider_flight::biased_pitch(f64::from(pitch), input[2], up, down)
            } else {
                f64::from(pitch)
            };
            VisualRider {
                raw: raw.to_radians(),
                moving: input[0].abs() > 0.01 || input[2].abs() > 0.01,
                up,
                down,
                key_pitch,
            }
        });
        rt.flight_visuals
            .tick_pitch(flying, landing, wet, view.motion, rider);
        rt.flight_visuals
            .tick_bank(flying && !landing, collided, view.yaw);
        let locked = rt.rider.movement.locked(tick_count())
            || rt
                .rider
                .action
                .as_ref()
                .is_some_and(|a| rider_locked(a, tick_count()));
        let burrowing = rt
            .rider
            .action
            .as_ref()
            .is_some_and(|a| a.kind == Attack::Burrow);
        let input = passenger.map_or([0.0; 3], |(_, input, _)| input);
        rt.flight_visuals.roll.advance(
            passenger.is_none() || view.on_ground || wet,
            landing,
            barrel_roll_delta(
                flying
                    && !locked
                    && !burrowing
                    && !rt.rider.dash_active(tick_count())
                    && crate::config::gameplay("barrelRollEnabled"),
                input,
            ),
            flying && !locked && !wet && input[0].abs() <= 0.05,
            None, // Volitans uses isLanding for both flags; landing wins.
        );
        (
            rt.flight_visuals.pitch,
            rt.flight_visuals.bank.to_radians(),
            rt.flight_visuals.roll.smoothed,
        )
    })
}

#[derive(Default, Clone, Copy)]
struct WaterPreference {
    wet_ticks: u16,
    dry_ticks: u16,
}

impl WaterPreference {
    fn tick(&mut self, wet: bool) {
        if wet {
            self.wet_ticks = (self.wet_ticks + 1).min(1200);
            self.dry_ticks = 0;
        } else {
            self.dry_ticks = (self.dry_ticks + 1).min(1200);
            self.wet_ticks = 0;
        }
    }

    fn enter(self, burning: bool, injured_in_combat: bool, roll: u64) -> bool {
        burning || injured_in_combat || (self.dry_ticks > 1000 && roll < 8)
    }

    fn leave(self, roll: u64) -> bool {
        self.wet_ticks >= 1200 && roll < 8
    }
}

pub(crate) fn prefers_water(mob: Entity<'_>, burning: bool, injured_in_combat: bool) -> bool {
    with_runtime(mob, |rt| {
        rt.water_preference
            .enter(burning, injured_in_combat, crate::ai::random(100))
    })
}

pub(crate) fn prefers_land(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| rt.water_preference.leave(crate::ai::random(100)))
}
#[derive(Default)]
struct RiderRuntime {
    id: Option<i32>,
    primary: Option<Instant>,
    tertiary: Option<u64>,
    action: Option<Action>,
    ascend: bool,
    descend: bool,
    accelerate: bool,
    takeoff_block: u64,
    dash: Option<Dash>,
    dash_ready: u64,
    movement: ridden::Movement,
    key_pitch: bool,
    movement_seen: [u64; 4],
}
impl RiderRuntime {
    fn expire_movement(&mut self, now: u64) {
        let [ascend, descend, accelerate, pitch] = self
            .movement_seen
            .map(|seen| crate::rider_actions::held_recently(seen, now));
        self.ascend &= ascend;
        self.descend &= descend;
        self.accelerate &= accelerate;
        self.key_pitch &= pitch;
    }

    fn clear_burrow_input(&mut self) {
        self.primary = None;
        self.tertiary = None;
        self.ascend = false;
        self.descend = false;
        self.accelerate = false;
        self.key_pitch = false;
    }
}
struct Dash {
    direction: usize,
    start: u64,
    velocity: [f64; 3],
    damage_applied: bool,
}

#[derive(Clone, Copy)]
struct TimedClip {
    name: &'static str,
    end: u64,
}

impl TimedClip {
    fn active(self, now: u64) -> Option<&'static str> {
        (now < self.end).then_some(self.name)
    }
}

impl Runtime {
    fn trigger_slam_impact_animation(&mut self, now: u64) {
        // The released 1.6667-second flight clip outlasts the 20-tick recovery.
        self.slam_impact_animation = Some(TimedClip {
            name: "slammed",
            end: now + 34,
        });
    }

    fn trigger_ability_animation(&mut self, action: &Action) {
        let end = |length| action.start + length;
        let (slot, name, length) = match action.kind {
            Attack::Gore => (0, "horn_gore", 21),
            Attack::Claw => (
                if action.medium == Medium::Air { 2 } else { 0 },
                action.swipe_clip(),
                14,
            ),
            Attack::Bite => (1, "bite", 25),
            Attack::Roar if action.medium != Medium::Ground => (1, "roar_air_water", 34),
            Attack::Roar | Attack::Flex => {
                self.movement_animation = Some(TimedClip {
                    name: "roar",
                    end: end(68),
                });
                return;
            }
            // These abilities trigger their own stages on the action controller.
            Attack::Breath | Attack::Orb | Attack::Burrow => {
                self.melee_animation[0] = None;
                self.breath_end_until = 0;
                return;
            }
            Attack::Ultimate => return,
        };
        self.melee_animation[slot] = Some(TimedClip {
            name,
            end: end(length),
        });
    }
}

impl RiderRuntime {
    fn dash_active(&self, now: u64) -> bool {
        self.dash.as_ref().is_some_and(|dash| dash.active(now))
    }
}

impl Action {
    fn swipe_clip(&self) -> &'static str {
        if self.left_claw {
            "swipe_left"
        } else {
            "swipe_right"
        }
    }

    fn animation_clip(&self, now: u64, moving: bool) -> &'static str {
        let age = now.saturating_sub(self.start);
        match self.kind {
            Attack::Bite => "bite",
            Attack::Claw => self.swipe_clip(),
            Attack::Gore => "horn_gore",
            Attack::Breath if age < BREATH_STARTUP => "breath_start",
            Attack::Breath => "breathing",
            Attack::Orb => orb_animation_clip(age, self.duration, self.released),
            Attack::Roar if self.medium != Medium::Ground => "roar_air_water",
            Attack::Roar | Attack::Flex => "roar",
            Attack::Burrow if self.exit.is_some() => "burrow_exit",
            Attack::Burrow if age < BURROW_STARTUP => "enter_burrow",
            Attack::Burrow if moving => "burrow_move",
            Attack::Burrow => "burrow_idle",
            Attack::Ultimate if self.exit.is_some() => "slammed",
            Attack::Ultimate => "slamming",
        }
    }
}
const DASH_CLIPS: [&str; 4] = [
    "dash_forward",
    "dash_backwards",
    "dodge_left",
    "dodge_right",
];
static RUNTIME: Mutex<Option<HashMap<i32, Runtime>>> = Mutex::new(None);

pub(crate) fn rider_airborne(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| rt.rider.movement.aerial())
}

pub(crate) fn rescue_blocked(mob: Entity<'_>) -> bool {
    rescue_state(mob).0
}

pub(crate) fn rescue_state(mob: Entity<'_>) -> (bool, bool) {
    with_runtime(mob, |r| {
        let now = tick_count();
        (
            binder_blocked(r, now) || now < r.rider.takeoff_block,
            r.air.active() || r.rider.movement.aerial(),
        )
    })
}

fn binder_blocked(rt: &Runtime, now: u64) -> bool {
    rt.action.is_some()
        || rt.rider.action.is_some()
        || rt.rider.dash_active(now)
        || rt.rider.movement.locked(now)
}

pub(crate) fn ability_active(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| rt.action.is_some() || rt.rider.action.is_some())
}

pub(crate) fn can_bind(mob: Entity<'_>) -> bool {
    mob.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
        && crate::flight::landing(mob.id()) != Some(true)
        && !with_runtime(mob, |rt| binder_blocked(rt, tick_count()))
}

pub fn debug_snapshot(world: World<'_>, mob: Entity<'_>) -> serde_json::Value {
    let s = saved(mob);
    let time = now(world);
    let lock = RUNTIME.lock().unwrap_or_else(PoisonError::into_inner);
    let runtime = lock.as_ref().and_then(|all| all.get(&mob.id()));
    let action = runtime.and_then(|r| r.rider.action.as_ref().or(r.action.as_ref()));
    let names = ["bite", "claw", "gore", "breath", "orb", "roar", "burrow"];
    let cooldowns: std::collections::BTreeMap<_, _> = names
        .into_iter()
        .zip(s.ready.map(|t| (t - time).max(0)))
        .collect();
    serde_json::json!({
        "ability":action.map(|a| a.kind.name()),"age":action.map(|a| (time.max(0) as u64).saturating_sub(a.start)),
        "cooldowns":cooldowns,"cadence":(s.cadence-time).max(0),"major":(s.major-time).max(0),
        "energy":energy(&s,time,false),"poison_energy":energy(&s,time,true),
        "last":s.last,"depleted":s.depleted,"poison_depleted":s.poison_depleted
    })
}
// Java persists the remaining entity ticks, so unloading a dragon pauses the timer.
const VENOM_KEY: &str = "saintsdragons:volitans_venom_neutralized";
static VENOM_WRITES: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];

#[derive(Default, Serialize, Deserialize)]
struct Neutralized {
    ticks: i32,
}

impl Neutralized {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(VENOM_KEY)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(VENOM_KEY, &bytes);
        }
    }

    fn refresh(&mut self, ticks: i32) -> bool {
        let next = self.ticks.max(ticks.max(0));
        let changed = next != self.ticks;
        self.ticks = next;
        changed
    }

    fn advance(&mut self) -> bool {
        if self.ticks <= 0 {
            return false;
        }
        self.ticks -= 1;
        true
    }
}

fn update_neutralization(mob: Entity<'_>, update: impl FnOnce(&mut Neutralized) -> bool) {
    // A projectile refresh and native entity tick may touch the same actor.
    // Keep the small saved-state read/modify/write together, not other AI work.
    let slot = usize::try_from(mob.id().unsigned_abs() & 63).unwrap_or_default();
    let _guard = VENOM_WRITES[slot]
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut state = Neutralized::load(mob);
    if update(&mut state) {
        state.save(mob);
    }
}

pub fn neutralize_venom(mob: Entity<'_>, ticks: i32) {
    update_neutralization(mob, |state| state.refresh(ticks));
}

/// One call per alive registered Volitans native entity tick, regardless of AI.
pub(crate) fn neutralization_tick(_world: World<'_>, mob: Entity<'_>) {
    update_neutralization(mob, Neutralized::advance);
}

#[test]
fn venom_clock_is_one_step_and_refresh_never_shortens_it() {
    let mut state = Neutralized::default();
    assert!(!state.advance());
    assert!(state.refresh(600));
    for _ in 0..20 {
        assert!(state.advance());
    }
    assert_eq!(state.ticks, 580);
    assert!(!state.refresh(300));
    assert!(state.refresh(600));
    for _ in 0..600 {
        assert!(state.advance());
    }
    assert_eq!(state.ticks, 0);
    assert!(!state.advance());
    assert!(!state.refresh(-1));
}

pub(crate) fn venom_neutralized(mob: Entity<'_>) -> bool {
    Neutralized::load(mob).ticks > 0
}

// Volitans.java:1079-1080,1855-1869: only a successful loot roll starts
// the 30-tick cooldown, measured in this dragon's own ticks.
pub(crate) fn drop_spine_on_hit(mob: Entity<'_>, damage_type: &str) {
    let Some(age) = mob.age() else {
        return;
    };
    if with_runtime(mob, |rt| age < rt.spine_drop_until) {
        return;
    }
    if mob.drop_damage_loot(
        "saintsdragons:gameplay/dragon_drops/volitans_hit",
        damage_type,
    ) == Some(true)
    {
        with_runtime(mob, |rt| rt.spine_drop_until = age.saturating_add(30));
    }
}

pub fn forget(id: i32) {
    if let Some(all) = RUNTIME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
}
/// Volitans.canSeekSleepDepthNow excludes burrowing, breath and active abilities.
pub(crate) fn sleep_blocked(mob: Entity<'_>) -> bool {
    let lock = RUNTIME.lock().unwrap_or_else(PoisonError::into_inner);
    lock.as_ref()
        .and_then(|all| all.get(&mob.id()))
        .is_some_and(|rt| rt.action.is_some() || rt.rider.action.is_some())
}

impl Runtime {
    // DragonBrainProfile keeps FIGHT active through entry and exit recovery.
    // Only the AI action counts. The rider has a separate action slot.
    fn committed_burrow(&self) -> bool {
        self.action
            .as_ref()
            .is_some_and(|a| a.kind == Attack::Burrow)
    }
}

pub(crate) fn committed_burrow(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| rt.committed_burrow())
}

#[test]
fn volitans_burrow_commitment_lasts_through_quiet_and_burst_recovery() {
    let mut rt = Runtime::default();
    assert!(!rt.committed_burrow());
    rt.action = Some(Action {
        kind: Attack::Burrow,
        target: 7,
        start: 0,
        duration: BURROW_STARTUP + BURROW_ACTIVE_MAX,
        medium: Medium::Ground,
        poison: false,
        hit: HashSet::new(),
        exit: None,
        burrow_origin: [0.0; 3],
        burrow_progress: 0,
        burrow_particle_pos: None,
        burrow_chunk_pos: None,
        burrow: BurrowPursuit::default(),
        rider: false,
        left_claw: false,
        released: false,
        learning_firing: 0,
        shot_grace: breath::ShotGrace::default(),
        learning_outcome: learning::Outcome::Cancelled,
        breath_extended: false,
    });
    assert!(rt.committed_burrow());
    for burst in [false, true] {
        rt.action.as_mut().unwrap().exit = Some((100, burst));
        assert!(rt.committed_burrow());
        let action = rt.action.as_ref().unwrap();
        assert_eq!(
            action.animation_clip(100 + BURROW_RECOVERY - 1, false),
            "burrow_exit"
        );
    }
    rt.rider.action = rt.action.take();
    assert!(!rt.committed_burrow());
}

pub(crate) fn is_burrowing(mob: Entity<'_>) -> bool {
    with_runtime(mob, |rt| {
        rt.rider
            .action
            .as_ref()
            .or(rt.action.as_ref())
            .is_some_and(|a| {
                a.kind == Attack::Burrow
                    && a.exit.is_none()
                    && tick_count().saturating_sub(a.start) >= BURROW_STARTUP
            })
    })
}

pub fn exit_invulnerable(mob: Entity<'_>) -> bool {
    saved(mob).temp_invuln_ticks > 0
}

/// Volitans.tryReactiveHitEvade: incoming sourced hits have a 35% chance
/// to trigger an available ground backstep or side dodge.
pub fn reactive_evade(world: World<'_>, mob: Entity<'_>, amount: f32) -> bool {
    let (Some(ai), Some(entities), Some(mobs), Some(mut view)) =
        (MOB_AI.get(), ENTITIES.get(), MOBS.get(), mob.view())
    else {
        return false;
    };
    if amount <= 0.0
        || !mobs.passengers(mob).is_empty()
        || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
        || mob.water_contact().map_or_else(
            || wet(world, view.position),
            |(water, eyes, _)| water || eyes,
        )
        || (!crate::taming::is_tamed(mob) && crate::stun::volitans_stunned(mob))
    {
        return false;
    }
    let Some((causing, direct)) = ai.damage_source() else {
        return false;
    };
    if causing < 0 && direct < 0 {
        return false;
    }
    let living = |id| {
        entities
            .with_entity(world, id, |e| {
                let v = e.view()?;
                (v.kind & moddedmc_api::abi::ENTITY_LIVING != 0).then_some(id)
            })
            .flatten()
    };
    let attacker = living(causing).or_else(|| living(direct)).or_else(|| {
        entities
            .with_entity(world, direct, |e| {
                crate::combat::projectile_owner_in_world(world, e)
            })
            .flatten()
            .and_then(living)
    });
    if attacker.is_some_and(|id| {
        entities.with_entity(world, id, |e| matches!(mobs.game_mode(e), Some(1 | 3))) == Some(true)
    }) || crate::ai::random(100) >= 35
    {
        return false;
    }
    let threat = attacker
        .and_then(|id| entities.with_entity(world, id, |e| e.view()))
        .flatten();
    let tick = tick_count();
    let mut rt = with_runtime(mob, std::mem::take);
    let evaded = if reactive_mobility_blocked(&rt, tick, crate::flight::active(mob.id())) {
        false
    } else {
        let mut selected = None;
        for _ in 0..2 {
            let backstep = crate::ai::random(2) == 0;
            if backstep && tick < rt.rider.dash_ready {
                continue;
            }
            if backstep {
                if let Some(threat) = threat {
                    let [x, _, z] = offset(threat.position, view.position);
                    if x * x + z * z > 1.0e-4 {
                        view.body_yaw = (z.atan2(x).to_degrees() - 90.0) as f32;
                        view.yaw = view.body_yaw;
                        mob.change(&EntityChange {
                            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                            yaw: view.body_yaw,
                            body_yaw: view.body_yaw,
                            head_yaw: view.body_yaw,
                            ..Default::default()
                        });
                    }
                }
                selected = Some(1);
            } else {
                let yaw = f64::from(view.yaw).to_radians();
                let side = threat.map_or(0.0, |t| {
                    let d = offset(view.position, t.position);
                    d[0] * yaw.cos() + d[2] * yaw.sin()
                });
                selected = Some(if side.abs() > 0.05 {
                    if side > 0.0 { 2 } else { 3 }
                } else if crate::ai::random(2) == 0 {
                    2
                } else {
                    3
                });
            }
            break;
        }
        if let Some(i) = selected {
            let (angle, speed) = match i {
                1 => (
                    180.0,
                    dash_speed(
                        BACK_DASH_DISTANCE,
                        BACK_DASH_TICKS as i32,
                        DASH_HORIZONTAL_DRAG,
                    ),
                ),
                2 => (-90.0, SIDE_DODGE_DISTANCE / SIDE_DODGE_TICKS as f64),
                _ => (90.0, SIDE_DODGE_DISTANCE / SIDE_DODGE_TICKS as f64),
            };
            begin_dash(
                &mut rt,
                tick,
                i,
                look_dir(view.yaw + angle, 0.0).map(|x| x * speed),
            );
            rt.rider.dash_ready = tick + DASH_COOLDOWN;
            rt.reactive_ready = tick + if i == 1 { 26 } else { 20 };
            dash_sound(world, mob, i);
            ai.stop(mob);
            if let Some(id) = attacker
                && entities.with_entity(world, id, |e| enemy(world, mob, e)) == Some(true)
            {
                crate::senses::set_combat_target(ai, world, mob, Some(id));
            }
            true
        } else {
            false
        }
    };
    with_runtime(mob, |s| *s = rt);
    evaded
}

// Volitans.java:2287-2340 checks explicit aerial state, active ground
// mobility and rider locks; a dry falling dragon need not be in flight.
fn reactive_mobility_blocked(rt: &Runtime, tick: u64, autonomous_flight: bool) -> bool {
    autonomous_flight
        || rt.air.active()
        || rt.rider.movement.aerial()
        || rt.rider.movement.locked(tick)
        || tick < rt.reactive_ready
        || rt.rider.dash_active(tick)
        || rt
            .action
            .iter()
            .chain(rt.rider.action.iter())
            .any(|action| match action.kind {
                Attack::Burrow => {
                    action.exit.is_some() || tick.saturating_sub(action.start) >= BURROW_STARTUP
                }
                Attack::Ultimate => true,
                Attack::Roar => action.medium == Medium::Ground,
                _ => false,
            })
}
fn with_runtime<T>(mob: Entity<'_>, f: impl FnOnce(&mut Runtime) -> T) -> T {
    let mut all = RUNTIME.lock().unwrap_or_else(PoisonError::into_inner);
    f(all.get_or_insert_default().entry(mob.id()).or_default())
}
fn medium(world: World<'_>, view: EntityView) -> Medium {
    if wet(world, view.position) {
        Medium::Water
    } else if view.on_ground {
        Medium::Ground
    } else {
        Medium::Air
    }
}
fn wet(world: World<'_>, p: [f64; 3]) -> bool {
    world
        .fluid_id(cell(p))
        .is_some_and(|id| id.ends_with("water"))
}
fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = length_squared(v).sqrt();
    if n < 1e-8 { [0.0; 3] } else { v.map(|x| x / n) }
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    length_squared(offset(a, b)).sqrt()
}
fn motion(mob: Entity<'_>, v: [f64; 3]) {
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: v,
        ..Default::default()
    });
}
fn target_info(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
) -> Option<(EntityView, f64, [f64; 3], bool)> {
    ENTITIES.get()?.with_entity(world, id, |e| {
        if !enemy(world, mob, e) {
            return None;
        }
        let (v, b) = (e.view()?, e.body()?);
        Some((
            v,
            b.max[0] - b.min[0],
            std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5),
            crate::hunt::tagged_prey("volitans", e),
        ))
    })?
}
pub(crate) fn poison_immune(e: Entity<'_>) -> bool {
    let kind = MOBS
        .get()
        .and_then(|m| m.kind(e))
        .unwrap_or_else(|| e.type_id());
    kind == "saintsdragons:volitans"
        || TAGS.get().is_some_and(|t| {
            t.contains(
                "minecraft:entity_type",
                "saintsdragons:immune_to/poison",
                kind,
            )
        })
}
fn eligible(mob: Entity<'_>) -> bool {
    !crate::eggs::is_juvenile(mob)
        && !crate::stun::volitans_stunned(mob)
        && crate::taming::order_name(mob) != "stay"
        && mob.vehicle().is_none()
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
}
/// VolitansTamingHandler clears flight and force-ends abilities when stunned.
pub(crate) fn interrupt_for_stun(world: World<'_>, mob: Entity<'_>) {
    goal(goal_phase::STOP, world, mob);
    let mut rt = with_runtime(mob, std::mem::take);
    finish_rider(world, mob, &mut rt);
    rt.rider = RiderRuntime::default();
    rt.breath_end_until = 0;
    with_runtime(mob, |state| *state = rt);
    crate::combat::air::stop(mob);
}

pub(crate) fn ground_for_stun(mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let delta = stun_motion(view.on_ground);
    motion(mob, delta);
    if !view.on_ground {
        mob.move_by(delta);
        motion(mob, stun_motion(mob.view().is_some_and(|v| v.on_ground)));
    }
}

fn stun_motion(on_ground: bool) -> [f64; 3] {
    if on_ground {
        [0.0; 3]
    } else {
        [0.0, -0.42, 0.0]
    }
}

impl Runtime {
    // DragonTargetingBehaviour.pollRetaliation consumes the victim's hurt timestamp once.
    fn poll_retaliation(&mut self, stamp: i32, tick: i32) -> Option<u64> {
        let age = tick.checked_sub(stamp)?;
        if !(0..=100).contains(&age) || self.last_hurt == Some(stamp) {
            return None;
        }
        self.last_hurt = Some(stamp);
        Some(age as u64)
    }
}

#[test]
fn volitans_retaliation_consumes_only_fresh_hits_once() {
    let mut rt = Runtime::default();
    assert_eq!(rt.poll_retaliation(20, 19), None);
    assert_eq!(rt.poll_retaliation(20, 20), Some(0));
    assert_eq!(rt.poll_retaliation(20, 21), None);
    assert_eq!(rt.poll_retaliation(30, 130), Some(100));
    assert_eq!(rt.poll_retaliation(31, 132), None);
}

/// VolitansTargetingBehaviour: owner defense, retaliation, aggressive wild players, hungry fish hunting.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(entities), Some(mobs), Some(view)) =
        (MOB_AI.get(), ENTITIES.get(), MOBS.get(), mob.view())
    else {
        return false;
    };
    if !eligible(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        return false;
    }
    let valid = |id| {
        target_info(world, mob, id)
            .is_some_and(|(v, _, _, _)| distance(v.position, view.position) <= 64.0)
    };
    let owner = crate::taming::owner(mob).and_then(|uuid| mobs.by_uuid(world, &uuid));
    if let Some(hurt) = owner.and_then(|id| {
        entities
            .with_entity(world, id, |e| ai.last_hurt_by(e))
            .flatten()
    }) && valid(hurt.0)
        && with_runtime(mob, |s| s.owner_hurt.replace(hurt) != Some(hurt))
    {
        crate::senses::set_combat_target(ai, world, mob, Some(hurt.0));
        return false;
    }
    if let Some(id) = crate::senses::owner_attack(world, mob, valid) {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
        return false;
    }
    if let Some(threat) = crate::family::defend(world, mob) {
        if let Some(id) = threat.filter(|id| valid(*id)) {
            crate::senses::set_combat_target(ai, world, mob, Some(id));
        }
        return false;
    }
    if let Some(hurt) = ai.last_hurt_by(mob)
        && valid(hurt.0)
        && let Some(tick) = mob.age()
        && let Some(age) = with_runtime(mob, |s| s.poll_retaliation(hurt.1, tick))
    {
        crate::senses::volitans_retaliation(world, mob, hurt, age);
        return false;
    }
    if ai.target(mob).is_some_and(valid) {
        return false;
    }
    crate::senses::set_combat_target(ai, world, mob, None);
    if !(tick_count() + mob.id() as u64).is_multiple_of(10) {
        return false;
    }
    // VolitansTargetingBehaviour polls DragonVision.nearest before hunting.
    if owner.is_none()
        && !crate::taming::is_tamed(mob)
        && crate::dragon_config::aggressive_wild("volitans")
        && let Some(id) = crate::senses::recognized_player(world, mob, valid)
    {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
        return false;
    }
    if !(tick_count() / 10).is_multiple_of(8) || !crate::hunt::can_acquire(mob) {
        return false;
    }
    let mut best: Option<(i32, f64)> = None;
    for id in entities.entities_matching(
        world,
        add(view.position, [-64.0; 3]),
        add(view.position, [64.0; 3]),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::entities::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        let Some((v, _, center, true)) = target_info(world, mob, id) else {
            continue;
        };
        let d = distance(view.position, v.position);
        if d <= 64.0
            && best.is_none_or(|(_, old)| d < old)
            && clear_line(world, add(view.position, [0.0, 1.0, 0.0]), center)
        {
            best = Some((id, d));
        }
    }
    if let Some((id, _)) = best
        && crate::senses::set_combat_target(ai, world, mob, Some(id))
    {
        crate::hunt::mark_selected(world, mob, id);
    }
    false
}

fn clear_line(world: World<'_>, a: [f64; 3], b: [f64; 3]) -> bool {
    let delta = offset(b, a);
    let n = (length_squared(delta).sqrt() * 4.0).ceil().max(1.0) as u32;
    (1..=n).all(|i| {
        let p = add(a, delta.map(|x| x * f64::from(i) / f64::from(n)));
        block_clear(world, p)
    })
}
fn block_clear(world: World<'_>, p: [f64; 3]) -> bool {
    let pos = cell(p);
    world.collision_shape(pos).is_some_and(|boxes| {
        let local = p.map(|x| x - x.floor());
        !boxes
            .iter()
            .any(|b| (0..3).all(|i| (b.min[i]..=b.max[i]).contains(&local[i])))
    })
}
fn sound_cue(event: &str) -> (&str, Option<u32>) {
    match event {
        // Volitans.java:567-569 plays flex at the current position, unlike
        // the moving combat roar in VolitansRoarAbility.java:92-97.
        "flex_roar" => ("roar", None),
        "roar" => ("roar", Some(100)),
        "roar_air_water" => ("roar_air_water", Some(60)),
        "slamming" => ("slamming", Some(90)),
        _ => (event, None),
    }
}

fn sound(world: World<'_>, mob: Entity<'_>, event: &str, volume: f32) {
    if let (Some(e), Some(v)) = (EFFECTS.get(), mob.view()) {
        let (cue, tracked_duration) = sound_cue(event);
        let id = if cfg!(feature = "original-assets") {
            format!("saintsdragons:volitans_{cue}")
        } else {
            "minecraft:entity.ender_dragon.growl".into()
        };
        if cfg!(feature = "original-assets") {
            if let Some(duration) = tracked_duration {
                e.start_entity_audio(
                    world,
                    mob.id(),
                    &id,
                    SOUND_NEUTRAL,
                    volume,
                    1.0,
                    duration,
                    false,
                );
                return;
            }
            match event {
                "breathing" => {
                    // VolitansBreathLoopSound's 800-tick segment, stopped on ability end.
                    e.start_entity_audio(
                        world,
                        mob.id(),
                        &id,
                        SOUND_NEUTRAL,
                        1.4,
                        1.0,
                        BREATH_LOOP_TICKS,
                        true,
                    );
                    return;
                }
                "breath_end" => {
                    e.stop_entity_audio(world, mob.id(), "saintsdragons:volitans_breathing");
                    // The same randomized moving cue as breath_start.
                    let pitch = 0.96 + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 0.08;
                    crate::audio::moving(world, mob, &id, volume, pitch);
                    return;
                }
                "breath_start" | "enter_burrow" | "burrow_exit" | "claws" => {
                    let pitch = 0.96 + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 0.08;
                    crate::audio::moving(world, mob, &id, volume, pitch);
                    return;
                }
                "bite" | "horn_gore" | "poison_ball_ready" | "poison_ball_shoot" => {
                    crate::audio::moving(world, mob, &id, volume, 1.0);
                    return;
                }
                _ => {}
            }
        }
        e.play_sound(world, v.position, &id, SOUND_NEUTRAL, volume, 1.0);
    }
}
fn particle(world: World<'_>, id: &str, p: [f64; 3], spread: f64, count: u32) {
    if let Some(e) = EFFECTS.get() {
        e.particles(world, id, p, [spread; 3], 0.02, count);
    }
}

fn burrow_ground(world: World<'_>, mob: Entity<'_>, p: [f64; 3]) -> Option<([f64; 3], u32)> {
    ground_at(
        world,
        cell([p[0], mob.body().map_or(p[1], |b| b.min[1]) - 0.05, p[2]]),
        4,
    )
}

fn ground_at(
    world: World<'_>,
    origin: moddedmc_api::Pos,
    depth_limit: i32,
) -> Option<([f64; 3], u32)> {
    let content = CONTENT.get()?;
    let mut pos = origin;
    for depth in 0..=depth_limit {
        pos.y = origin.y - depth;
        let mut states = [moddedmc_api::content::UNLOADED_STATE];
        if !world.read(&[pos], &mut states) {
            continue;
        }
        let Some(name) = content.describe_state(states[0]) else {
            continue;
        };
        let name = name.split('[').next().unwrap_or(&name);
        if matches!(
            name,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) || world.fluid_id(pos).as_deref() != Some("minecraft:empty")
        {
            continue;
        }
        let normalized = match name {
            "minecraft:grass_block"
            | "minecraft:dirt_path"
            | "minecraft:podzol"
            | "minecraft:mycelium" => content.state("minecraft:dirt"),
            "minecraft:sand" => content.state("minecraft:sandstone"),
            "minecraft:red_sand" => content.state("minecraft:red_sandstone"),
            "minecraft:soul_sand" => content.state("minecraft:soul_soil"),
            _ => Some(states[0]),
        }?;
        return Some((
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 1.0,
                f64::from(pos.z) + 0.5,
            ],
            normalized,
        ));
    }
    Some((
        [
            f64::from(origin.x) + 0.5,
            f64::from(origin.y),
            f64::from(origin.z) + 0.5,
        ],
        content.state("minecraft:dirt")?,
    ))
}

// VolitansBurrowAbility uses ordinary, non-forced server particle delivery.
const BURROW_PARTICLE_RANGE: f32 = 32.0;

fn sees_burrow_particle(player: [f64; 3], at: [f64; 3]) -> bool {
    let block_center = player.map(|coordinate| coordinate.floor() + 0.5);
    length_squared(offset(block_center, at)) < f64::from(BURROW_PARTICLE_RANGE).powi(2)
}

fn burrow_viewers(world: World<'_>) -> Vec<(i32, [f64; 3])> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |player| {
                    player.view().map(|view| (id, view.position))
                })
                .flatten()
        })
        .collect()
}

fn burrow_debris(
    effects: moddedmc_api::effects::Effects,
    world: World<'_>,
    viewers: &[(i32, [f64; 3])],
    state: u32,
    at: [f64; 3],
    motion: [f64; 3],
    (speed, count): (f32, u32),
) {
    for &(viewer, position) in viewers {
        if sees_burrow_particle(position, at) {
            effects.particles_with_options(
                world,
                "minecraft:block",
                at,
                motion,
                speed,
                count,
                ParticleOption::Block(state),
                Some(viewer),
            );
        }
    }
}

fn burrow_movement_particles(world: World<'_>, mob: Entity<'_>, p: [f64; 3], delta: [f64; 3]) {
    let (Some(e), Some((center, state))) = (EFFECTS.get(), burrow_ground(world, mob, p)) else {
        return;
    };
    let viewers = burrow_viewers(world);
    let forward = unit([delta[0], 0.0, delta[2]]);
    let side = [-forward[2], 0.0, forward[0]];
    let speed = (delta[0].hypot(delta[2]) * 0.08).min(0.35);
    let random = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
    for _ in 0..12 {
        let side_offset = (random() - 0.5) * 4.8;
        let back_offset = random() * -3.2;
        let at = [
            center[0] + side[0] * side_offset + forward[0] * back_offset,
            center[1] + 0.08 + random() * 0.2,
            center[2] + side[2] * side_offset + forward[2] * back_offset,
        ];
        let vx = -forward[0] * speed + side[0] * (random() - 0.5) * 0.2;
        let vz = -forward[2] * speed + side[2] * (random() - 0.5) * 0.2;
        burrow_debris(
            *e,
            world,
            &viewers,
            state,
            at,
            [vx, 0.08 + random() * 0.14, vz],
            (0.0, 1),
        );
    }
    crate::particles::dragon_dust(
        world,
        add(center, [0.0, 0.08, 0.0]),
        [2.1, 0.12, 2.1],
        0.03,
        8,
        BURROW_PARTICLE_RANGE,
    );
}

/// Released exit dust column, radial block debris/trails, and late dust ring.
fn burrow_exit_particles(
    late: bool,
    mut random: impl FnMut() -> f64,
    mut emit: impl FnMut(bool, [f64; 3], [f64; 3]),
) {
    let radial = |angle: f64| [angle.cos(), 0.0, angle.sin()];
    if late {
        for _ in 0..42 {
            let dir = radial(random() * std::f64::consts::TAU);
            let radius = random() * 4.2;
            let y = 0.08 + random() * 0.28;
            let speed = 0.04 + random() * 0.18;
            emit(
                false,
                [dir[0] * radius, y, dir[2] * radius],
                [dir[0] * speed, 0.04 + random() * 0.12, dir[2] * speed],
            );
        }
        return;
    }
    for step in 0..10 {
        let progress = f64::from(step) / 9.0;
        for _ in 0..5 {
            let dir = radial(random() * std::f64::consts::TAU);
            let radius = random() * (0.18 + progress * 0.75);
            emit(
                false,
                [dir[0] * radius, progress * 6.0, dir[2] * radius],
                [dir[0] * 0.035, 0.32 + random() * 0.18, dir[2] * 0.035],
            );
        }
    }
    for _ in 0..120 {
        let dir = radial(random() * std::f64::consts::TAU);
        let radius = random() * 2.8;
        let speed = 0.12 + random() * 0.24;
        emit(
            true,
            [dir[0] * radius, 0.12 + random() * 0.35, dir[2] * radius],
            [dir[0] * speed, 0.03 + random() * 0.05, dir[2] * speed],
        );
    }
    for _ in 0..96 {
        let dir = radial(random() * std::f64::consts::TAU);
        let radius = 0.35 + random() * 5.2;
        let jitter = (random() - 0.5) * 0.55;
        let y = 0.04 + random() * 0.14;
        let speed = 0.02 + random() * 0.07;
        emit(
            true,
            [
                dir[0] * radius - dir[2] * jitter,
                y,
                dir[2] * radius + dir[0] * jitter,
            ],
            [dir[0] * speed, 0.015 + random() * 0.035, dir[2] * speed],
        );
    }
}

fn emit_burrow_exit(world: World<'_>, mob: Entity<'_>, p: [f64; 3], late: bool) {
    let (Some(e), Some((center, state))) = (EFFECTS.get(), burrow_ground(world, mob, p)) else {
        return;
    };
    let viewers = if late {
        Vec::new()
    } else {
        burrow_viewers(world)
    };
    burrow_exit_particles(
        late,
        || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64,
        |block, at, velocity| {
            let at = add(center, at);
            if block {
                burrow_debris(*e, world, &viewers, state, at, velocity, (1.0, 0));
            } else {
                crate::particles::dragon_dust(world, at, velocity, 1.0, 0, BURROW_PARTICLE_RANGE);
            }
        },
    );
    if !late
        && let Some(content) = CONTENT.get()
        && content.state("minecraft:bedrock") != Some(state)
    {
        let random = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
        for _ in 0..16 {
            let angle = random() * std::f64::consts::TAU;
            let radius = 0.6 + random() * 3.8;
            let (s, c) = angle.sin_cos();
            let origin = cell(add(center, [c * radius, 0.35, s * radius]));
            if let Some((at, sampled)) = ground_at(world, origin, 5) {
                let material = if content.state("minecraft:bedrock") == Some(sampled) {
                    state
                } else {
                    sampled
                };
                let speed = 0.32 + random() * 0.30;
                burrow_visuals::falling(
                    world,
                    material,
                    add(at, [0.0, 0.05, 0.0]),
                    [c * speed, 0.32 + random() * 0.26, s * speed],
                );
            }
        }
    }
}

// VolitansGroundCombatBehaviour checks the target's root vehicle for ground
// and water contact, but uses the target itself for the approach height.
fn burrow_approach_grounded(on_ground: bool, wet: bool, height_delta: f64) -> bool {
    on_ground && !wet && height_delta.abs() <= 6.0
}

fn burrow_arrival_radius(width: f64) -> f64 {
    (width * 0.75).max(1.5)
}

// The AI's decision cooldown starts at entry; the ability's own cooldown
// starts after recovery or interruption and applies to either controller.
fn finish_ai_burrow(state: &mut Saved, time: i64) {
    state.rider_ready[Attack::Burrow as usize] = time + rider_cooldown(Attack::Burrow);
    state.cadence = state.cadence.max(time + 10);
}

fn burrow_approach_chance(stalled: bool, pressured: bool, retreat_ticks: u64, gap: f64) -> u64 {
    if stalled {
        100
    } else if pressured || retreat_ticks >= 20 {
        70
    } else if gap >= 16.0 {
        30
    } else {
        0
    }
}

fn burrow_retreat_ticks(previous: u64, away_speed: f64) -> u64 {
    if away_speed >= 0.07 {
        (previous + 1).min(60)
    } else {
        previous.saturating_sub(2)
    }
}

fn burrow_has_sight(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    entities.with_entity(world, id, |target| {
        burrow_contact(
            crate::senses::visible(world, mob, target),
            || {
                let (Some(hurt), Some(tick)) = (ai.last_hurt_by(mob), mob.age()) else {
                    return false;
                };
                crate::senses::volitans_melee_contact(mob.id(), id, hurt, tick, || {
                    mob.body().zip(target.body())
                })
            },
            || ai.can_see(mob, target),
        )
    }) == Some(true)
}

// Ground combat checks sensing LOS even on the tick the attacker was felt.
fn burrow_contact(
    visual: bool,
    felt: impl FnOnce() -> bool,
    can_see: impl FnOnce() -> bool,
) -> bool {
    (visual || felt()) && can_see()
}

#[test]
fn volitans_burrow_felt_attacker_bypasses_the_cone_but_never_a_wall() {
    let contact = |visual, felt, clear| burrow_contact(visual, || felt, || clear);
    assert!(contact(false, true, true));
    assert!(contact(true, false, true));
    assert!(!contact(false, false, true));
    assert!(!contact(false, true, false));
    assert!(!contact(true, false, false));
}

#[derive(Default)]
struct BurrowPursuit {
    last_anchor: Option<([f64; 3], bool)>,
    lost_sight_at: Option<i64>,
}

impl BurrowPursuit {
    // VolitansGroundCombatBehaviour remembers the root vehicle during entry,
    // but starts the 80-tick sight timeout only once underground.
    fn observe(&mut self, anchor: Option<([f64; 3], bool)>, active: bool, time: i64) {
        if let Some(anchor) = anchor {
            self.last_anchor = Some(anchor);
            self.lost_sight_at = None;
        } else if active {
            self.lost_sight_at.get_or_insert(time);
        }
    }

    // Return (burst exit, quiet exit). Hidden targets cannot trigger a burst.
    fn exit(
        &self,
        position: [f64; 3],
        arrival: f64,
        gap: f64,
        stalled_ticks: u64,
        time: i64,
    ) -> (bool, bool) {
        let Some((destination, wet)) = self.last_anchor else {
            return (false, true);
        };
        if let Some(lost) = self.lost_sight_at {
            let arrived = length_squared(offset(destination, position)) <= arrival * arrival;
            return (
                false,
                arrived || stalled_ticks >= 50 || time.saturating_sub(lost) >= 80,
            );
        }
        let reachable = !wet && (destination[1] - position[1]).abs() < 6.0;
        if reachable && gap <= 4.75 {
            (true, false)
        } else {
            (false, !reachable || stalled_ticks >= 50)
        }
    }
}

#[test]
fn volitans_burrow_holds_the_last_anchor_for_eighty_active_ticks_without_sight() {
    let mut pursuit = BurrowPursuit::default();
    let seen = ([30.0, 0.0, 0.0], false);
    pursuit.observe(Some(seen), false, 100);
    pursuit.observe(None, false, 101);
    // Sight was lost during entry. Even a close hidden target cannot trigger the burst.
    for time in [114, 122, 193] {
        pursuit.observe(None, true, time);
        assert_eq!(pursuit.last_anchor, Some(seen));
        assert_eq!(pursuit.exit([0.0; 3], 1.5, 1.0, 0, time), (false, false));
    }
    pursuit.observe(None, true, 194);
    let (burst, quiet) = pursuit.exit([0.0; 3], 1.5, 1.0, 0, 194);
    assert_eq!(burrow_exit_burst(burst, quiet, false), Some(false));
}

#[test]
fn volitans_burrow_reacquisition_resets_loss_and_only_visible_reach_can_burst() {
    let mut pursuit = BurrowPursuit::default();
    pursuit.observe(Some(([20.0, 0.0, 0.0], false)), true, 10);
    pursuit.observe(None, true, 11);
    pursuit.observe(Some(([4.0, 0.0, 0.0], false)), true, 90);
    assert_eq!(pursuit.exit([0.0; 3], 1.5, 4.75, 50, 90), (true, false));
    pursuit.observe(None, true, 91);
    let arrival = burrow_arrival_radius(2.0);
    let exit = |x, stalled| pursuit.exit([x, 0.0, 0.0], arrival, 0.0, stalled, 92);
    assert_eq!(exit(2.49, 49), (false, false));
    assert_eq!(exit(2.5, 49), (false, true));
    assert_eq!(exit(2.49, 50), (false, true));
}

fn burrow_exit_burst(reached: bool, aborted: bool, timed_out: bool) -> Option<bool> {
    if aborted {
        Some(false)
    } else if reached || timed_out {
        Some(true)
    } else {
        None
    }
}

fn burrow_exit_motion(velocity: [f64; 3]) -> [f64; 3] {
    [velocity[0] * 0.35, velocity[1].max(1.0), velocity[2] * 0.35]
}

/// AI melee ranges and the ground/water/air pacing from the respective Java behaviours.
fn melee_choice(m: Medium, gap: f64, prey: bool, retreat: bool, roll: u64) -> Option<Attack> {
    if gap > if m == Medium::Air { 6.0 } else { 6.2 } {
        return None;
    }
    if prey {
        return (gap <= 4.1 || m == Medium::Air).then_some(Attack::Bite);
    }
    if m == Medium::Air {
        return Some(if roll < 40 {
            Attack::Bite
        } else if roll < 72 {
            Attack::Claw
        } else {
            Attack::Gore
        });
    }
    if gap <= 4.1 {
        return Some(if m == Medium::Ground && retreat {
            Attack::Gore
        } else if roll < if m == Medium::Water { 42 } else { 50 } {
            Attack::Claw
        } else if m == Medium::Water && roll >= 72 {
            Attack::Gore
        } else {
            Attack::Bite
        });
    }
    Some(if gap <= 5.1 && (m == Medium::Ground || roll < 58) {
        Attack::Claw
    } else {
        Attack::Gore
    })
}
#[allow(clippy::too_many_arguments)]
fn choose(
    s: &Saved,
    rt: &mut Runtime,
    m: Medium,
    gap: f64,
    visible: bool,
    prey: bool,
    retreat: bool,
    time: i64,
    poison_allowed: bool,
    can_burrow: impl FnOnce() -> bool,
    burrow_pressured: bool,
    burrow_route_stalled: bool,
) -> Option<Attack> {
    if time < s.cadence || !visible {
        return None;
    }
    let ready = |a: Attack| time >= s.ready[a as usize];
    if let Some(a) = melee_choice(m, gap, prey, retreat, crate::ai::random(100)) {
        return ready(a).then_some(a);
    }
    if prey || time < s.major {
        return None;
    }
    if m == Medium::Ground
        && (8.0..=40.0).contains(&gap)
        && tick_count() >= rt.next_burrow
        && ready(Attack::Burrow)
        && time >= s.rider_ready[Attack::Burrow as usize]
        && can_burrow()
    {
        rt.next_burrow = tick_count() + 20;
        if crate::ai::random(100)
            < burrow_approach_chance(
                burrow_route_stalled,
                burrow_pressured,
                rt.burrow_retreat_ticks,
                gap,
            )
        {
            return Some(Attack::Burrow);
        }
    }
    if (7.0..=37.0).contains(&gap)
        && ready(Attack::Breath)
        && breath_available(s, time, poison_allowed) >= 0.25
    {
        return Some(Attack::Breath);
    }
    if m == Medium::Ground
        && !rt.opener_used
        && (32..=100).contains(&tick_count().saturating_sub(rt.engagement))
        && (5.0..=14.0).contains(&gap)
        && ready(Attack::Roar)
    {
        return Some(Attack::Roar);
    }
    if m != Medium::Ground && (4.5..=12.0).contains(&gap) && ready(Attack::Roar) {
        return Some(Attack::Roar);
    }
    if m != Medium::Water
        && (if m == Medium::Air {
            12.0..=32.0
        } else {
            8.0..=24.0
        })
        .contains(&gap)
        && ready(Attack::Orb)
    {
        return Some(Attack::Orb);
    }
    None
}
fn start(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    kind: Attack,
    id: i32,
    m: Medium,
    v: EntityView,
) {
    let time = now(world);
    let mut s = saved(mob);
    let action_medium = if kind == Attack::Roar {
        ai_roar_medium(m, mob.water_contact().map(|(wet, eyes, _)| wet || eyes))
    } else {
        m
    };
    let (duration, cadence, cooldown, major, event, volume) = match kind {
        Attack::Bite => (14, 30, 30, 0, "bite", 1.4),
        Attack::Claw => (10, 30, 30, 0, "claws", 1.9),
        Attack::Gore => (15, 30, 30, 0, "horn_gore", 1.4),
        Attack::Breath => (57 + crate::ai::random(41), 16, 20, 20, "breath_start", 2.0),
        Attack::Orb => (
            26 + crate::ai::random(8) + if m == Medium::Air { 2 } else { 0 },
            if m == Medium::Air { 14 } else { 16 },
            if m == Medium::Air { 120 } else { 110 },
            90,
            "poison_ball_ready",
            2.0,
        ),
        Attack::Roar => (
            if action_medium == Medium::Ground {
                64
            } else {
                33
            },
            if m == Medium::Air { 12 } else { 24 },
            if m == Medium::Air { 140 } else { 200 },
            120,
            if action_medium == Medium::Ground {
                "roar"
            } else {
                "roar_air_water"
            },
            1.6,
        ),
        Attack::Burrow => (
            BURROW_STARTUP + BURROW_ACTIVE_MAX,
            14,
            160 + crate::ai::random(61) as i64,
            80,
            "enter_burrow",
            2.0,
        ),
        Attack::Ultimate | Attack::Flex => return,
    };
    let poison = kind == Attack::Breath
        && choose_breath_poison(
            poison_allowed(world, mob, id) && energy(&s, time, true) >= 0.25,
            rt.last_breath_mode,
            rt.water_bursts,
            crate::ai::random(100),
        );
    if kind == Attack::Breath {
        refresh_breath(&mut s, time, poison);
        s.breath_poison = poison;
    }
    if kind == Attack::Roar {
        rt.opener_used = true;
        block_roar_takeoff(&mut rt.rider, action_medium, tick_count(), true);
    }
    if kind == Attack::Burrow {
        rt.next_burrow = tick_count() + 20;
    }
    s.last = kind.name().into();
    s.ready[kind as usize] = time + cooldown;
    s.cadence = time + cadence;
    if major > 0 {
        s.major = time + major;
    }
    save(mob, &s);
    let action = Action {
        kind,
        target: id,
        start: tick_count(),
        duration,
        medium: action_medium,
        poison,
        hit: HashSet::new(),
        exit: None,
        burrow_origin: v.position,
        burrow_progress: tick_count(),
        burrow_particle_pos: None,
        burrow_chunk_pos: None,
        burrow: if kind == Attack::Burrow {
            BurrowPursuit {
                last_anchor: water::anchor(world, id).map(|a| (a.position, a.wet)),
                lost_sight_at: None,
            }
        } else {
            BurrowPursuit::default()
        },
        rider: false,
        left_claw: kind == Attack::Claw && crate::ai::random(2) == 0,
        released: false,
        learning_firing: 0,
        shot_grace: breath::ShotGrace::default(),
        learning_outcome: learning::Outcome::Cancelled,
        breath_extended: false,
    };
    rt.trigger_ability_animation(&action);
    rt.action = Some(action);
    if kind == Attack::Breath {
        learning::begin(mob, v.position, m == Medium::Air);
    }
    sound(world, mob, event, volume);
}
fn aim(mob: Entity<'_>, view: EntityView) -> [f64; 3] {
    let yaw = f64::from(view.yaw).to_radians();
    let height = mob.body().map_or(1.5, |b| (b.max[1] - b.min[1]) * 0.7);
    add(view.position, [-yaw.sin() * 1.8, height, yaw.cos() * 1.8])
}

fn choose_breath_poison(useful: bool, last: Option<bool>, water_bursts: u8, roll: u64) -> bool {
    useful
        && last != Some(true)
        && (water_bursts >= 2 || roll < if last == Some(false) { 75 } else { 50 })
}

/// Hold the previous shot during lost sight and update aim at most once per tick.
fn track_ai_breath(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    view: EntityView,
    target: i32,
    aerial: bool,
) -> (breath::Shot, [f64; 3], [f64; 3]) {
    use crate::combat_raevyx::{direction_angles, turn_aim};
    let tick = tick_count();
    let old = rt
        .breath_aim
        .filter(|(id, last, _)| *id == target && tick.saturating_sub(*last) <= 2);
    let mut direction = old.map_or_else(|| look_dir(view.head_yaw, view.pitch), |(_, _, dir)| dir);
    let origin = breath_origin(mob, view, view.head_yaw, view.pitch);
    let prediction = learning::predict(mob, 1.0, 2.0);
    if let Some(predicted) = prediction {
        let wanted = unit(offset(predicted, origin));
        if old.is_none_or(|(_, last, _)| last != tick) && length_squared(wanted) > 1e-6 {
            let reachable = if aerial {
                wanted
            } else {
                let (yaw, pitch) = direction_angles(wanted, f64::from(view.body_yaw));
                let error = (yaw - f64::from(view.body_yaw) + 180.0).rem_euclid(360.0) - 180.0;
                look_dir(
                    view.body_yaw + error.clamp(-70.0, 70.0) as f32,
                    pitch.clamp(-90.0, 90.0) as f32,
                )
            };
            direction = turn_aim(direction, reachable, 8.0);
        }
    }
    rt.breath_aim = Some((target, tick, direction));
    let (yaw, pitch) = direction_angles(direction, f64::from(view.head_yaw));
    mob.change(&EntityChange {
        mask: SET_HEAD_YAW,
        head_yaw: yaw as f32,
        ..Default::default()
    });
    mob.set_pitch(pitch as f32);
    let origin = breath_origin(mob, mob.view().unwrap_or(view), yaw as f32, pitch as f32);
    let shot = if prediction.is_some() {
        ENTITIES
            .get()
            .and_then(|entities| entities.with_entity(world, target, |t| t.body()))
            .flatten()
            .map_or(breath::Shot::Blocked, |body| {
                breath::assess(origin, direction, body, |contact| {
                    crate::combat_raevyx::clear_line(world, mob, origin, contact)
                })
            })
    } else {
        breath::Shot::Blocked
    };
    (shot, origin, direction)
}

/// Volitans.computeBreathOriginFallback; use an animated locator for the
/// controlling owner when its report is fresh and near the expected mouth.
fn breath_origin(mob: Entity<'_>, view: EntityView, yaw: f32, pitch: f32) -> [f64; 3] {
    let (width, height) = mob
        .body()
        .map_or((2.4, 2.1), |b| (b.max[0] - b.min[0], b.max[1] - b.min[1]));
    let fallback = fallback_breath_origin(view.position, width, height, yaw, pitch);
    resolve_breath_origin(fallback, |bone| {
        crate::taming::owner(mob).and_then(|owner| {
            let mobs = MOBS.get()?;
            if mobs.passengers(mob).is_empty() {
                return None;
            }
            mobs.rig_bone_position(mob, bone, Some(&owner))
        })
    })
}

fn fallback_breath_origin(
    position: [f64; 3],
    width: f64,
    height: f64,
    yaw: f32,
    pitch: f32,
) -> [f64; 3] {
    // Keep the released locator's local rotation, including its yaw sign.
    let (sy, cy) = (-f64::from(yaw).to_radians()).sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    let (up, forward) = (height * 0.72, width * 0.75);
    let (y, z) = (up * cp - forward * sp, up * sp + forward * cp);
    add(position, [-z * sy, y, z * cy])
}

fn resolve_breath_origin(
    fallback: [f64; 3],
    locator: impl FnOnce(&str) -> Option<[f64; 3]>,
) -> [f64; 3] {
    // Volitans.java:1425-1431,1487-1495: only breathBoneOrigin is a spawn locator.
    locator("breathBoneOrigin")
        .filter(|point| length_squared(offset(*point, fallback)) <= 9.0)
        .unwrap_or(fallback)
}
fn face(mob: Entity<'_>, target: [f64; 3], view: EntityView) {
    let [x, _, z] = offset(target, view.position);
    if x.hypot(z) > 0.001 {
        let yaw = (z.atan2(x).to_degrees() - 90.0) as f32;
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW,
            yaw,
            body_yaw: yaw,
            ..Default::default()
        });
    }
}
#[allow(clippy::too_many_arguments)]
fn chase(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    view: EntityView,
    at: [f64; 3],
    m: Medium,
    gap: f64,
    burrow: bool,
    stop_gap: f64,
) {
    let Some(ai) = MOB_AI.get() else {
        return;
    };
    if gap <= stop_gap {
        ai.stop(mob);
        return;
    }
    if m == Medium::Ground {
        if tick_count() >= rt.repath || !ai.navigating(mob) {
            rt.repath = tick_count() + 5;
            ai.walk_to(mob, at, if burrow { 1.55 } else { 1.2 });
        }
    } else {
        // shortcut: local collision checked swimming/flight, until species navigation is exposed.
        ai.stop(mob);
        let dir = unit(offset(at, view.position));
        let speed = if m == Medium::Water {
            0.28
        } else if view.position[1] - at[1] > 7.0 {
            0.70
        } else {
            0.46
        };
        let speed = if m == Medium::Air {
            speed * crate::dragon_config::wild_flight_multiplier("volitans", mob)
        } else {
            speed
        };
        let step = dir.map(|x| x * speed);
        if clear_line(world, view.position, add(view.position, step)) {
            motion(mob, step);
        }
        if m == Medium::Air {
            mob.reset_fall_distance();
        }
    }
}
pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let target = ai.target(mob).and_then(|id| {
        let (view, width, center, _) = target_info(world, mob, id)?;
        Some((
            id,
            (view, width, center, crate::hunt::bite_only(world, mob, id)),
        ))
    });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            eligible(mob)
                && (target.is_some()
                    || with_runtime(mob, |s| {
                        s.action.is_some() || s.rider.dash_active(tick_count())
                    }))
        }
        goal_phase::STOP => {
            let mut course = with_runtime(mob, |s| std::mem::take(&mut s.air));
            course.reset(mob);
            with_runtime(mob, |s| s.water = water::Course::default());
            with_runtime(mob, |s| s.water_entry = water::Entry::default());
            if let Some(action) = with_runtime(mob, |s| s.action.take()) {
                if action.kind == Attack::Breath {
                    with_runtime(mob, |rt| rt.breath_end_until = tick_count() + 14);
                    let mut s = saved(mob);
                    let time = now(world);
                    if tick_count().saturating_sub(action.start) < BREATH_STARTUP {
                        refresh_breath(&mut s, time, action.poison);
                    }
                    finish_breath_state(&mut s, time);
                    s.ready[Attack::Breath as usize] = time + 40 + crate::ai::random(21) as i64;
                    save(mob, &s);
                    sound(world, mob, "breath_end", 2.0);
                } else if action.kind == Attack::Burrow {
                    let mut state = saved(mob);
                    finish_ai_burrow(&mut state, now(world));
                    save(mob, &state);
                    with_runtime(mob, |rt| {
                        rt.rider.takeoff_block = rt
                            .rider
                            .takeoff_block
                            .max(tick_count() + 8 + BURROW_TAKEOFF_BUFFER);
                        rt.rider.ascend = false;
                        rt.rider.descend = false;
                    });
                } else if action.kind == Attack::Roar {
                    with_runtime(mob, |rt| {
                        block_roar_takeoff(&mut rt.rider, action.medium, tick_count(), false);
                    });
                }
                ai.stop(mob);
            }
            learning::defer(mob, learning::Outcome::Cancelled, 30);
            if !eligible(mob) {
                learning::clear(mob);
            } else {
                learning::observe(mob, None, false);
            }
            false
        }
        goal_phase::TICK => {
            let mut rt = with_runtime(mob, std::mem::take);
            tick_combat(world, mob, &mut rt, view, target);
            with_runtime(mob, |s| *s = rt);
            false
        }
        _ => false,
    }
}
type Target = (i32, (EntityView, f64, [f64; 3], bool));
fn tick_combat(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    view: EntityView,
    target: Option<Target>,
) {
    let Some(ai) = MOB_AI.get() else {
        return;
    };
    let mut m = medium(world, view);
    let bursting = rt.rider.dash_active(tick_count());
    if bursting {
        ai.stop(mob);
        if rt.action.is_none() {
            return;
        }
    }
    if m == Medium::Water {
        rt.water_entry = water::Entry::default();
    }
    let exiting = !bursting
        && rt
            .water
            .tick_shore_exit(world, mob, view, target.map(|(id, _)| id), tick_count());
    if exiting && rt.action.is_none() {
        return;
    }
    if !exiting && m != Medium::Water {
        rt.water = water::Course::default();
    }
    let burrowing = rt.committed_burrow();
    if !bursting
        && !burrowing
        && !exiting
        && m != Medium::Water
        && let Some((id, (v, _, center, prey))) = target
        && (crate::family::protecting(mob.id()) || !water::anchor(world, id).is_some_and(|a| a.wet))
    {
        use crate::combat::air::Tactic;
        let tactic = rt
            .air
            .plan(world, mob, view, id, v, center, prey, rt.action.is_some());
        if tactic == Tactic::Land {
            let anchor = crate::combat::air::movement_view(world, id, v);
            rt.air.land(world, mob, view, anchor.position, 0.45);
            return;
        }
        if m == Medium::Ground && tactic == Tactic::Air {
            m = Medium::Air;
        }
    }
    // Keep the binding for validity and follow range only. Neither turning
    // nor learning should follow a hidden opponent during Earthbreach.
    let observed_target = target.filter(|(id, _)| !burrowing || burrow_has_sight(world, mob, *id));
    if let Some(action) = rt.action.as_mut()
        && action.kind == Attack::Burrow
        && action.exit.is_none()
    {
        let anchor = observed_target
            .and_then(|(id, _)| water::anchor(world, id))
            .map(|a| (a.position, a.wet));
        let active = tick_count().saturating_sub(action.start) >= BURROW_STARTUP;
        action.burrow.observe(anchor, active, now(world));
    }
    let observation = observed_target
        .and_then(|(id, _)| {
            ENTITIES
                .get()?
                .with_entity(world, id, learning::Observation::from_entity)
                .flatten()
        })
        .filter(|o| clear_line(world, aim(mob, view), o.center));
    let expectation = learning::observe(mob, observation, m == Medium::Air);
    let gap = observed_target.map_or(f64::INFINITY, |(_, (v, w, _, _))| {
        let own = mob.body().map_or(2.0, |b| b.max[0] - b.min[0]);
        (distance(view.position, v.position) - (own + w) * 0.5).max(0.0)
    });
    if let Some((id, (v, _, center, _))) = observed_target {
        if rt.last_target != Some(id) {
            rt.last_target = Some(id);
            rt.engagement = tick_count();
            rt.opener_used = false;
            rt.burrow_retreat_ticks = 0;
            rt.burrow_route_progress = None;
        }
        if !bursting {
            ai.look_at(mob, center);
            if m != Medium::Air {
                face(mob, v.position, view);
            }
        }
    }
    if !bursting && m == Medium::Air && !exiting && !burrowing {
        let mut course = std::mem::take(&mut rt.air);
        course.tick(world, mob, rt, view, target, gap, expectation);
        rt.air = course;
        return;
    }
    if !bursting {
        rt.air.reset(mob);
    }
    if let Some(mut action) = rt.action.take() {
        if !bursting && m == Medium::Water && action.kind.melee() {
            rt.water.hold_melee();
            motion(mob, [0.0; 3]);
        }
        if run_action(world, mob, rt, &mut action, view, target, gap, m) {
            if !bursting
                && !exiting
                && m == Medium::Water
                && action.kind == Attack::Breath
                && let Some((id, (_, _, center, prey))) = target
            {
                let destination = rt.water.destination(
                    world,
                    mob,
                    view,
                    id,
                    clear_line(world, aim(mob, view), center),
                    prey,
                    true,
                    true,
                    expectation.spacing(),
                    tick_count(),
                );
                rt.water
                    .swim(world, mob, view, id, destination, tick_count());
            }
            rt.action = Some(action);
        } else if action.kind == Attack::Breath {
            learning::defer(mob, action.learning_outcome, 30);
        } else if action.kind == Attack::Burrow {
            let mut state = saved(mob);
            finish_ai_burrow(&mut state, now(world));
            save(mob, &state);
        }
        return;
    }
    let Some((id, (v, width, center, prey))) = target else {
        return;
    };
    let visible = clear_line(world, aim(mob, view), center);
    if rt.water_entry.entering()
        && rt
            .water_entry
            .tick(world, mob, view, id, visible, tick_count())
    {
        return;
    }
    let retreat = unit(offset(v.position, view.position))
        .iter()
        .zip(v.motion)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        >= 0.07;
    let s = saved(mob);
    let poison_allowed = poison_allowed(world, mob, id);
    let anchor = crate::combat::air::movement_view(world, id, v);
    let horizontal = unit([
        anchor.position[0] - view.position[0],
        0.0,
        anchor.position[2] - view.position[2],
    ]);
    let away_speed = horizontal[0] * anchor.motion[0] + horizontal[2] * anchor.motion[2];
    rt.burrow_retreat_ticks = if m == Medium::Ground && visible {
        burrow_retreat_ticks(rt.burrow_retreat_ticks, away_speed)
    } else {
        0
    };
    // shortcut: use progress during requested ground pursuit until the host
    // exposes the Java brain's unreachable-path memory.
    let tick = tick_count();
    let route_stalled = if m == Medium::Ground
        && gap >= 8.0
        && let Some(progress) = rt.burrow_route_progress.as_mut()
    {
        if distance(view.position, progress.0) > 1.5 {
            *progress = (view.position, tick);
        }
        tick.saturating_sub(progress.1) >= 24
    } else {
        rt.burrow_route_progress = None;
        false
    };
    let time = now(world);
    let pressured = MOBS
        .get()
        .and_then(|m| m.last_hurt_by_mob(mob))
        .is_some_and(|(_, stamp)| (0..40).contains(&time.saturating_sub(stamp)));
    let can_burrow = || {
        view.on_ground
            && !mob
                .water_contact()
                .is_some_and(|(wet, eyes, _)| wet || eyes)
            && burrow_approach_grounded(
                anchor.on_ground,
                water::anchor(world, id).map_or_else(|| wet(world, anchor.position), |a| a.wet),
                v.position[1] - view.position[1],
            )
            && burrow_has_sight(world, mob, id)
    };
    let swim_target = (m == Medium::Water).then(|| {
        rt.water.destination(
            world,
            mob,
            view,
            id,
            visible,
            prey,
            false,
            now(world) >= s.ready[Attack::Breath as usize]
                && breath_available(&s, now(world), poison_allowed) >= 0.25,
            expectation.spacing(),
            tick_count(),
        )
    });
    let making_space =
        m == Medium::Water && gap <= 6.2 && rt.water.making_space(tick_count(), prey);
    let chosen = (!making_space)
        .then(|| {
            choose(
                &s,
                rt,
                m,
                gap,
                visible,
                prey,
                retreat,
                now(world),
                poison_allowed,
                can_burrow,
                pressured,
                route_stalled,
            )
        })
        .flatten()
        .filter(|&a| {
            if a != Attack::Breath {
                return true;
            }
            let (shot, origin, _) = track_ai_breath(world, mob, rt, view, id, false);
            shot == breath::Shot::Aligned && distance(origin, center) <= breath::range() * 0.9
        });
    if let Some(a) = chosen {
        start(world, mob, rt, a, id, m, view);
        rt.burrow_route_progress = None;
        ai.stop(mob);
        if m == Medium::Water && a.melee() {
            rt.water.hold_melee();
            motion(mob, [0.0; 3]);
        } else if a == Attack::Breath
            && let Some(destination) = swim_target
        {
            rt.water.begin_breath();
            rt.water
                .swim(world, mob, view, id, destination, tick_count());
        }
    } else if let Some(destination) = swim_target {
        rt.water
            .swim(world, mob, view, id, destination, tick_count());
    } else {
        let stop_gap = if m == Medium::Ground
            && !prey
            && visible
            && now(world) >= s.ready[Attack::Breath as usize]
            && breath_available(&s, now(world), poison_allowed) >= 0.25
        {
            18.0 + expectation.spacing() * 0.5
        } else {
            3.5
        };
        let (at, chase_gap) = if m == Medium::Ground {
            let (at, width) = crate::swim_route::ground_anchor(world, id, v.position, width);
            let own = mob.body().map_or(2.0, |b| b.max[0] - b.min[0]);
            (
                at,
                (distance(view.position, at) - (own + width) * 0.5).max(0.0),
            )
        } else {
            (v.position, gap)
        };
        if m == Medium::Ground
            && chase_gap > stop_gap
            && rt
                .water_entry
                .tick(world, mob, view, id, visible, tick_count())
        {
            rt.burrow_route_progress = None;
            return;
        }
        if m == Medium::Ground && chase_gap > stop_gap {
            rt.burrow_route_progress
                .get_or_insert((view.position, tick));
        } else {
            rt.burrow_route_progress = None;
        }
        chase(world, mob, rt, view, at, m, chase_gap, false, stop_gap);
    }
}
#[allow(clippy::too_many_arguments)]
fn run_action(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    a: &mut Action,
    v: EntityView,
    target: Option<Target>,
    gap: f64,
    m: Medium,
) -> bool {
    let age = tick_count().saturating_sub(a.start);
    if !a.rider
        && (a.kind != Attack::Burrow || age < BURROW_STARTUP || a.exit.is_some())
        && let Some(ai) = MOB_AI.get()
    {
        ai.stop(mob);
    }
    if a.kind.melee()
        && melee_active(a.kind, age)
        && let Some(e) = ENTITIES.get()
    {
        if age == melee_first(a.kind) {
            let (width, height) = mob
                .body()
                .map_or((2.0, 2.0), |b| (b.max[0] - b.min[0], b.max[1] - b.min[1]));
            let (range, color) = melee_geometry(a.kind);
            let (min, max) = melee_sweep(v, width, height, range);
            crate::debug::ability_box(world, mob, min, max, color);
        }
        let target_id = MOB_AI.get().and_then(|ai| ai.target(mob));
        if let Some(target_id) = target_id {
            e.with_entity(world, target_id, |t| {
                if !enemy(world, mob, t)
                    || t.is_attackable() != Some(true)
                    || !a.hit.insert(target_id)
                {
                    return;
                }
                apply_melee(world, mob, t, a.kind, mob.view().unwrap_or(v));
            });
        }
    }
    match a.kind {
        Attack::Orb => {
            let release = target.is_none_or(|(_, (_, _, center, _))| {
                let in_range = if m == Medium::Air {
                    (8.0..=36.0).contains(&distance(v.position, center))
                } else {
                    (5.0..=28.0).contains(&gap)
                };
                !in_range || !clear_line(world, aim(mob, v), center)
            });
            if release && !a.released && age + ORB_RELEASE_TICK_OFFSET <= a.duration {
                a.duration = a.duration.min(orb_release_end(age));
            }
            if !a.released && (release || age + ORB_RELEASE_TICK_OFFSET >= a.duration) {
                a.released = true;
                block_orb_takeoff(&mut rt.rider, tick_count(), 24);
            }
            if age + ORB_RELEASE_TICK_OFFSET == a.duration {
                sound(world, mob, "poison_ball_shoot", 2.0);
            }
            if age == a.duration {
                let origin = breath_origin(mob, v, v.head_yaw, v.pitch);
                let aim = MOB_AI.get().and_then(|ai| ai.target(mob)).and_then(|id| {
                    ENTITIES
                        .get()?
                        .with_entity(world, id, |t| {
                            let tv = t.view()?;
                            if t.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
                                return None;
                            }
                            Some((
                                add(tv.position, [0.0, t.eye_height().unwrap_or(0.0), 0.0]),
                                tv.motion,
                            ))
                        })
                        .flatten()
                });
                let velocity = orb_velocity(origin, look_dir(v.yaw, v.pitch), aim);
                crate::effect_actors::charged::volitans(world, mob, origin, velocity);
                block_orb_takeoff(&mut rt.rider, tick_count(), 16);
            }
        }
        Attack::Breath => {
            let (shot, origin, direction) =
                track_ai_breath(world, mob, rt, v, a.target, m == Medium::Air);
            if !a.rider {
                if gap < 4.5 || target.is_none_or(|(id, _)| id != a.target) {
                    a.learning_outcome = if gap < 4.5 && a.learning_firing >= 10 {
                        learning::Outcome::Completed
                    } else if gap < 4.5 {
                        learning::Outcome::ResponseOnly
                    } else {
                        learning::Outcome::Cancelled
                    };
                    let mut s = saved(mob);
                    s.ready[a.kind as usize] = now(world) + 40 + crate::ai::random(21) as i64;
                    if age < BREATH_STARTUP {
                        refresh_breath(&mut s, now(world), a.poison);
                    }
                    finish_breath_state(&mut s, now(world));
                    save(mob, &s);
                    rt.breath_end_until = tick_count() + 14;
                    sound(world, mob, "breath_end", 2.0);
                    rt.breath_aim = None;
                    return false;
                }
                let overextended = age >= BREATH_STARTUP
                    && m == Medium::Air
                    && target.is_some_and(|(_, (_, width, center, _))| {
                        learning::predict(mob, 4.0, 6.0).is_some_and(|predicted| {
                            let body = mob.body();
                            let own_center = body.map_or(v.position, |b| {
                                std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5)
                            });
                            let clearance =
                                (body.map_or(2.0, |b| b.max[0] - b.min[0]) + width) * 0.5 + 3.0;
                            crate::combat_raevyx::flight_pass_overextended(
                                own_center,
                                center,
                                predicted,
                                v.motion,
                                crate::combat::air::forward(v.body_yaw),
                                clearance,
                            )
                        })
                    });
                if overextended || !a.shot_grace.allows(shot) {
                    a.learning_outcome = if !overextended && shot == breath::Shot::Blocked {
                        learning::Outcome::Blocked
                    } else if a.learning_firing >= 10 {
                        learning::Outcome::Completed
                    } else {
                        learning::Outcome::ResponseOnly
                    };
                    let mut s = saved(mob);
                    s.ready[a.kind as usize] = now(world) + 40 + crate::ai::random(21) as i64;
                    if age < BREATH_STARTUP {
                        refresh_breath(&mut s, now(world), a.poison);
                    }
                    finish_breath_state(&mut s, now(world));
                    save(mob, &s);
                    rt.breath_end_until = tick_count() + 14;
                    sound(world, mob, "breath_end", 2.0);
                    rt.breath_aim = None;
                    return false;
                }
            }
            if age >= BREATH_STARTUP {
                let time = now(world);
                let mut s = saved(mob);
                if age == BREATH_STARTUP {
                    refresh_breath(&mut s, time, a.poison);
                    rt.last_breath_mode = Some(a.poison);
                    rt.water_bursts = if a.poison {
                        0
                    } else {
                        rt.water_bursts.saturating_add(1).min(2)
                    };
                    s.poison_last = a.poison;
                    learning::release(mob);
                }
                let aligned = shot == breath::Shot::Aligned;
                if age >= a.duration
                    && age < breath_duration()
                    && !a.breath_extended
                    && aligned
                    && gap >= 10.0
                    && s.energy >= 0.4
                    && target.is_some_and(|(_, (tv, _, _, _))| length_squared(tv.motion) < 0.04)
                    && crate::ai::random(100) < 40
                {
                    a.duration += 20;
                    a.breath_extended = true;
                }
                if age >= a.duration.min(breath_duration())
                    || !drain_breath(&mut s, breath_drain(), a.poison)
                {
                    a.learning_outcome = if a.learning_firing >= 10 {
                        learning::Outcome::Completed
                    } else {
                        learning::Outcome::ResponseOnly
                    };
                    s.ready[a.kind as usize] = time + 40 + crate::ai::random(21) as i64;
                    finish_breath_state(&mut s, time);
                    save(mob, &s);
                    rt.breath_end_until = tick_count() + 14;
                    sound(world, mob, "breath_end", 2.0);
                    rt.breath_aim = None;
                    return false;
                }
                if breath_loop_due(age) {
                    sound(world, mob, "breathing", 2.0);
                }
                touch_breath(&mut s, time, a.poison);
                save(mob, &s);
                if aligned {
                    a.learning_firing += 1;
                }
                if length_squared(direction) >= 1.0e-6 {
                    let Some(tick) = breath_emission_tick(mob.age(), tick_count()) else {
                        return true;
                    };
                    rt.emit_breath(
                        tick,
                        origin,
                        direction,
                        a.poison,
                        learning::token(mob),
                        breath_stats(world, mob, a.poison),
                    );
                }
            }
        }
        Attack::Roar => {
            let ground = a.medium == Medium::Ground;
            let begin = if ground { 23 } else { 0 };
            let end = if ground { 63 } else { 33 };
            if ground
                && age == begin
                && let Some(effects) = crate::EFFECTS.get()
            {
                crate::config::screen_shake(effects, world, mob.id(), 20.0, 0.85, 40, 0.0);
            }
            if (begin..end).contains(&age) {
                let (damage, duration, amplifier) = roar_stats(ground);
                let damage = bonuses(world, mob).elemental(damage);
                let poison_active = !venom_neutralized(mob);
                for_near(
                    world,
                    mob,
                    v.position,
                    if ground { 20.0 } else { 12.0 },
                    true,
                    |t| {
                        if t.is_attackable() == Some(true)
                            && (!poison_active || duration == 0 || !poison_immune(t))
                            && a.hit.insert(t.id())
                        {
                            hit(world, mob, t, damage);
                            if poison_active && duration > 0 && amplifier >= 0 {
                                t.add_effect(
                                    "minecraft:poison",
                                    duration,
                                    amplifier as u8,
                                    false,
                                    true,
                                );
                            }
                            stun(t, if ground { 40 } else { 20 });
                        }
                    },
                );
                if let Some(pulse) = roar_spine_pulse(ground, age) {
                    for ring in roar_rings(ground, pulse) {
                        spine_ring(rt, mob, v, ring);
                    }
                }
            }
            if age >= a.duration {
                block_roar_takeoff(&mut rt.rider, a.medium, tick_count(), false);
            }
        }
        Attack::Burrow => {
            if age == 13
                && let Some((center, state)) = burrow_ground(world, mob, v.position)
            {
                burrow_visuals::mound(world, state, center, v.body_yaw);
            }
            if age >= BURROW_STARTUP && a.exit.is_none() {
                if a.burrow_particle_pos.is_none() || distance(v.position, a.burrow_origin) > 1.5 {
                    a.burrow_origin = v.position;
                    a.burrow_progress = tick_count();
                }
                let arrival = mob
                    .body()
                    .map_or(1.5, |b| burrow_arrival_radius(b.max[0] - b.min[0]));
                let (reached, target_aborted) = if a.rider {
                    (a.released, false)
                } else if let Some((_, (tv, _, _, _))) = target {
                    let follow_range = mob
                        .attribute_value("minecraft:follow_range")
                        .filter(|range| *range > 0.0)
                        .unwrap_or(32.0);
                    if distance(v.position, tv.position) > follow_range {
                        (false, true)
                    } else {
                        a.burrow.exit(
                            v.position,
                            arrival,
                            gap,
                            tick_count().saturating_sub(a.burrow_progress),
                            now(world),
                        )
                    }
                } else {
                    (false, true)
                };
                let timed_out = age >= BURROW_STARTUP + BURROW_ACTIVE_MAX;
                let aborted = mob
                    .water_contact()
                    .map_or(m == Medium::Water, |(wet, eyes, _)| wet || eyes)
                    || target_aborted;
                if let Some(previous) = a.burrow_particle_pos.replace(v.position) {
                    let delta = offset(v.position, previous);
                    if delta[0] * delta[0] + delta[2] * delta[2] >= 0.015 {
                        if let Some((center, state)) = burrow_ground(world, mob, v.position)
                            && burrow_visuals::chunk_due(
                                age - BURROW_STARTUP,
                                a.burrow_chunk_pos,
                                center,
                            )
                        {
                            burrow_visuals::ground(world, state, center, delta);
                            a.burrow_chunk_pos = Some(center);
                        }
                        burrow_movement_particles(world, mob, v.position, delta);
                    }
                }
                if let Some(burst) = burrow_exit_burst(reached, aborted, timed_out) {
                    a.exit = Some((tick_count(), burst));
                    if !a.rider
                        && let Some(ai) = MOB_AI.get()
                    {
                        ai.stop(mob);
                    }
                    let mut state = saved(mob);
                    state.temp_invuln_ticks = state.temp_invuln_ticks.max(BURROW_RECOVERY);
                    save(mob, &state);
                    rt.rider.ascend = false;
                    rt.rider.descend = false;
                    rt.rider.takeoff_block = rt
                        .rider
                        .takeoff_block
                        .max(tick_count() + BURROW_RECOVERY + BURROW_TAKEOFF_BUFFER);
                    sound(world, mob, "burrow_exit", 2.0);
                } else if !a.rider
                    && let Some((destination, _)) = a.burrow.last_anchor
                {
                    chase(
                        world,
                        mob,
                        rt,
                        v,
                        destination,
                        Medium::Ground,
                        distance(v.position, destination),
                        true,
                        arrival,
                    );
                }
            }
            if let Some((exit, burst)) = a.exit {
                let elapsed = tick_count() - exit;
                if elapsed == 26
                    && let Some((center, state)) = burrow_ground(world, mob, v.position)
                {
                    burrow_visuals::mound(world, state, center, v.body_yaw);
                }
                if elapsed == 28 && burst {
                    emit_burrow_exit(world, mob, v.position, false);
                    for_near(world, mob, v.position, 12.0, true, |t| {
                        if t.is_attackable() != Some(true) {
                            return;
                        }
                        let damage = bonuses(world, mob)
                            .physical(t, crate::dragon_config::damage("volitans", "burrow", 30.0));
                        if t.hurt_by(mob.id(), "minecraft:mob_attack", damage)
                            .is_none()
                        {
                            hit(world, mob, t, damage);
                        }
                        if let Some(tv) = t.view() {
                            motion(t, burrow_exit_motion(tv.motion));
                        }
                    });
                }
                if elapsed == 50 {
                    emit_burrow_exit(world, mob, v.position, true);
                }
                return elapsed < BURROW_RECOVERY;
            }
            return true;
        }
        _ => {}
    }
    age < a.duration
}
fn hit(world: World<'_>, mob: Entity<'_>, t: Entity<'_>, damage: f32) {
    if let Some(ai) = MOB_AI.get() {
        ai.attack(world, mob, t.id(), damage);
    }
}
fn melee_first(kind: Attack) -> u64 {
    if kind == Attack::Claw { 3 } else { 5 }
}

fn melee_active(kind: Attack, age: u64) -> bool {
    age == melee_first(kind) || (kind == Attack::Gore && age == 6)
}

fn melee_geometry(kind: Attack) -> (f64, u32) {
    match kind {
        Attack::Claw => (3.5, 0x66FFAA),
        Attack::Gore => (4.5, 0xFFCC33),
        _ => (4.5, 0x33D1FF),
    }
}

/// Java LivingEntity.knockback normalizes the horizontal look and halves
/// horizontal velocity, then the ability enforces its minimum lift.
fn gore_motion(mut motion: [f64; 3], yaw: f32, grounded: bool, resistance: f64) -> [f64; 3] {
    let strength = 1.4 * (1.0 - resistance);
    if strength > 0.0 {
        let f = look_dir(yaw, 0.0);
        motion[0] = motion[0] * 0.5 + f[0] * strength;
        motion[2] = motion[2] * 0.5 + f[2] * strength;
        if grounded {
            motion[1] = (motion[1] * 0.5 + strength).min(0.4);
        }
    }
    motion[1] = motion[1].max(0.35);
    motion
}

fn apply_melee(world: World<'_>, mob: Entity<'_>, t: Entity<'_>, kind: Attack, v: EntityView) {
    let base = match kind {
        Attack::Bite => 12.0,
        Attack::Claw => 11.0,
        _ => 15.0,
    };
    hit(
        world,
        mob,
        t,
        bonuses(world, mob).melee_hit(
            t,
            crate::dragon_config::damage("volitans", kind.name(), base),
            crate::hunger::melee_multiplier(mob),
        ),
    );
    if let Some(tv) = t.view() {
        match kind {
            Attack::Bite => motion(t, bite_push(v, tv.motion)),
            Attack::Gore => motion(
                t,
                gore_motion(
                    tv.motion,
                    v.yaw,
                    tv.on_ground,
                    t.attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.0),
                ),
            ),
            _ => {}
        }
    }
}

fn rider_cooldown(kind: Attack) -> i64 {
    match kind {
        Attack::Bite => 10,
        Attack::Claw => 8,
        Attack::Gore => 12,
        Attack::Breath | Attack::Orb => 20,
        Attack::Roar => 30,
        Attack::Burrow => 50,
        Attack::Ultimate => 40,
        Attack::Flex => 65,
    }
}

fn primary_held(press: Instant, now: Instant) -> bool {
    now.saturating_duration_since(press) >= Duration::from_millis(180)
}

fn tertiary_held(press: u64, now: u64) -> bool {
    now.saturating_sub(press) >= 5
}

fn controlling(mob: Entity<'_>, player: Entity<'_>) -> bool {
    player.vehicle() == Some(mob.id())
        && MOBS
            .get()
            .is_some_and(|m| m.passengers(mob).first() == Some(&player.id()))
        && crate::taming::is_owner(mob, player)
        && !crate::eggs::is_juvenile(mob)
}

fn reset_rider(rt: &mut Runtime, id: i32) {
    if rt.rider.id != Some(id) {
        rt.rider = RiderRuntime {
            id: Some(id),
            ..Default::default()
        };
    }
}

/// Volitans.getPrimaryRiderDualAbility/getTertiaryRiderDualAbility.
pub fn rider_input(world: World<'_>, mob: Entity<'_>, player: Entity<'_>, action: &str, phase: u8) {
    if !controlling(mob, player) {
        return;
    }
    let Some(view) = mob.view() else {
        return;
    };
    let mut rt = with_runtime(mob, std::mem::take);
    reset_rider(&mut rt, player.id());
    let pressed = phase == ACTION_PRESSED;
    let released = phase == ACTION_RELEASED;
    let active = rt.rider.action.as_ref().map(|a| a.kind);
    if active == Some(Attack::Burrow) {
        rt.rider.clear_burrow_input();
        if pressed
            && action == "saintsdragons:ability_secondary"
            && let Some(a) = rt.rider.action.as_mut()
            && a.exit.is_none()
            && tick_count().saturating_sub(a.start) >= BURROW_STARTUP
        {
            a.released = true;
        }
        with_runtime(mob, |s| *s = rt);
        return;
    }
    let locked = rt
        .rider
        .action
        .as_ref()
        .is_some_and(|a| rider_locked(a, tick_count()))
        || rt.rider.movement.locked(tick_count());
    if let Some(slot) = crate::rider_actions::movement_slot(action) {
        rt.rider.movement_seen[slot] = tick_count();
    }
    match action {
        action if pressed && !locked && action.starts_with("moddedmc:double_tap/") => {
            if let Some(i) = ["forward", "back", "left", "right"]
                .iter()
                .position(|d| action.strip_prefix("moddedmc:double_tap/") == Some(*d))
            {
                start_dash(world, mob, &mut rt, view, i);
            }
        }
        "saintsdragons:ascend" => {
            rt.rider.ascend = !released && tick_count() >= rt.rider.takeoff_block
        }
        "saintsdragons:descend" => {
            rt.rider.descend = !released && tick_count() >= rt.rider.takeoff_block
        }
        "saintsdragons:accelerate" => rt.rider.accelerate = !released,
        "moddedmc:mounted_use" if released || !locked => rt.rider.key_pitch = !released,
        "saintsdragons:ability_primary" if pressed && !locked => {
            rt.rider.primary = Some(Instant::now());
        }
        "saintsdragons:ability_primary" if released => {
            if active == Some(Attack::Orb) {
                release_orb(&mut rt.rider, tick_count());
            } else if let Some(press) = rt.rider.primary.take() {
                let held = primary_held(press, Instant::now());
                start_rider(
                    world,
                    mob,
                    &mut rt,
                    if held { Attack::Orb } else { Attack::Roar },
                    view,
                );
                if held {
                    release_orb(&mut rt.rider, tick_count());
                }
            }
            rt.rider.primary = None;
        }
        "saintsdragons:ability_tertiary" if pressed && !locked => {
            rt.rider.tertiary = Some(tick_count());
        }
        "saintsdragons:ability_tertiary" if released => {
            if active == Some(Attack::Breath) {
                finish_rider(world, mob, &mut rt);
            } else if let Some(press) = rt.rider.tertiary.take()
                && !tertiary_held(press, tick_count())
            {
                start_rider(world, mob, &mut rt, Attack::Claw, view);
            }
            rt.rider.tertiary = None;
        }
        "saintsdragons:ability_secondary" if pressed && !locked => {
            let kind = if medium(world, view) == Medium::Ground && !rt.rider.movement.aerial() {
                Attack::Burrow
            } else {
                Attack::Ultimate
            };
            start_rider(world, mob, &mut rt, kind, view);
        }
        "saintsdragons:toggle_melee" if pressed && !locked => {
            if let Some(a) = rt
                .rider
                .action
                .as_mut()
                .filter(|a| a.kind == Attack::Breath)
            {
                a.poison = !a.poison;
                let mut s = saved(mob);
                s.breath_poison = a.poison;
                refresh_breath(&mut s, now(world), a.poison);
                save(mob, &s);
                if let Some(m) = MOBS.get() {
                    m.message(
                        player,
                        if a.poison {
                            "Volitans breath mode: Poison"
                        } else {
                            "Volitans breath mode: Water"
                        },
                        true,
                    );
                }
            } else {
                let mut s = saved(mob);
                s.rider_gore = !s.rider_gore;
                save(mob, &s);
            }
        }
        "saintsdragons:flex" if pressed && !locked => {
            start_rider(world, mob, &mut rt, Attack::Flex, view)
        }
        "moddedmc:mounted_attack" if pressed && !locked => {
            let kind = if saved(mob).rider_gore {
                Attack::Gore
            } else {
                Attack::Bite
            };
            start_rider(world, mob, &mut rt, kind, view);
        }
        _ => {}
    }
    with_runtime(mob, |s| *s = rt);
}

fn rider_locked(a: &Action, tick: u64) -> bool {
    match a.kind {
        Attack::Roar => a.medium == Medium::Ground,
        Attack::Ultimate | Attack::Flex => true,
        Attack::Burrow => tick.saturating_sub(a.start) < 14 || a.exit.is_some(),
        _ => false,
    }
}

fn rider_roar_medium(flying: bool, wet: bool) -> Medium {
    if wet {
        Medium::Water
    } else if flying {
        Medium::Air
    } else {
        Medium::Ground
    }
}

// VolitansRoarAbility.java:75-85 selects the short roar from flight or water
// contact, not just the fluid at the dragon's feet. AI passes its flight mode.
fn ai_roar_medium(tactical_medium: Medium, water_contact: Option<bool>) -> Medium {
    rider_roar_medium(
        tactical_medium == Medium::Air,
        water_contact.unwrap_or(tactical_medium == Medium::Water),
    )
}

fn start_rider(world: World<'_>, mob: Entity<'_>, rt: &mut Runtime, kind: Attack, v: EntityView) {
    if rt.rider.action.is_some() || rt.rider.movement.locked(tick_count()) {
        return;
    }
    let m = medium(world, v);
    let m = if kind == Attack::Roar {
        rider_roar_medium(
            rt.rider.movement.aerial(),
            mob.water_contact()
                .map_or(m == Medium::Water, |(wet, eyes, _)| wet || eyes),
        )
    } else {
        m
    };
    let time = now(world);
    let mut s = saved(mob);
    if time < s.rider_ready[kind as usize] {
        return;
    }
    if kind == Attack::Breath {
        refresh_breath(&mut s, time, false);
        if s.depleted || s.energy <= 0.01 {
            return;
        }
    }
    if matches!(kind, Attack::Burrow | Attack::Flex) && m != Medium::Ground
        || kind == Attack::Burrow
            && (rt.rider.movement.aerial()
                || rt.rider.dash_active(tick_count())
                || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
                || mob
                    .water_contact()
                    .is_some_and(|(wet, eyes, _)| wet || eyes))
        || kind == Attack::Flex
            && (rt.rider.movement.aerial()
                || rt.rider.dash_active(tick_count())
                || mob
                    .water_contact()
                    .is_some_and(|(wet, eyes, _)| wet || eyes)
                || crate::taming::order_name(mob) == "stay"
                || crate::roost::sleep_clip(mob.id()).is_some()
                || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0)
        || kind == Attack::Ultimate && !can_start_ultimate(m, rt.rider.movement.aerial())
    {
        return;
    }
    let (duration, event, volume) = match kind {
        Attack::Bite => (14, "bite", 1.4),
        Attack::Claw => (10, "claws", 1.9),
        Attack::Gore => (15, "horn_gore", 1.4),
        Attack::Breath => (breath_duration(), "breath_start", 2.0),
        Attack::Orb => (u64::MAX, "poison_ball_ready", 2.0),
        Attack::Roar => (
            if m == Medium::Ground { 64 } else { 33 },
            if m == Medium::Ground {
                "roar"
            } else {
                "roar_air_water"
            },
            1.6,
        ),
        Attack::Burrow => (BURROW_STARTUP + BURROW_ACTIVE_MAX, "enter_burrow", 2.0),
        Attack::Ultimate => (12045, "slamming", 1.6),
        Attack::Flex => (65, "flex_roar", 1.6),
    };
    if kind == Attack::Burrow {
        rt.rider.clear_burrow_input();
    } else if kind == Attack::Roar {
        block_roar_takeoff(&mut rt.rider, m, tick_count(), true);
    } else if kind == Attack::Ultimate {
        rt.rider.ascend = false;
        rt.rider.descend = false;
        motion(mob, [v.motion[0] * 0.78, 0.0, v.motion[2] * 0.78]);
    }
    s.last = kind.name().into();
    if kind == Attack::Flex {
        s.rider_ready[kind as usize] = time + rider_cooldown(kind);
    }
    save(mob, &s);
    let action = Action {
        kind,
        target: 0,
        start: tick_count(),
        duration,
        medium: m,
        poison: kind == Attack::Breath && s.breath_poison,
        hit: HashSet::new(),
        exit: None,
        burrow_origin: v.position,
        burrow_progress: tick_count(),
        burrow_particle_pos: None,
        burrow_chunk_pos: None,
        burrow: BurrowPursuit::default(),
        rider: true,
        left_claw: kind == Attack::Claw && crate::ai::random(2) == 0,
        released: false,
        learning_firing: 0,
        shot_grace: breath::ShotGrace::default(),
        learning_outcome: learning::Outcome::Cancelled,
        breath_extended: false,
    };
    rt.trigger_ability_animation(&action);
    rt.rider.action = Some(action);
    sound(world, mob, event, volume);
}

fn finish_rider(world: World<'_>, mob: Entity<'_>, rt: &mut Runtime) {
    if let Some(a) = rt.rider.action.take() {
        let mut s = saved(mob);
        if a.kind != Attack::Flex {
            s.rider_ready[a.kind as usize] = now(world) + rider_cooldown(a.kind);
        }
        if a.kind == Attack::Breath {
            if tick_count().saturating_sub(a.start) < 17 {
                refresh_breath(&mut s, now(world), a.poison);
            }
            finish_breath_state(&mut s, now(world));
            rt.breath_end_until = tick_count() + 14;
            sound(world, mob, "breath_end", 2.0);
        }
        let block = match a.kind {
            Attack::Orb => {
                rt.rider.ascend = false;
                rt.rider.descend = false;
                16
            }
            Attack::Roar if a.medium == Medium::Ground => {
                rt.rider.ascend = false;
                rt.rider.descend = false;
                10
            }
            Attack::Burrow if a.exit.is_none() => 8 + BURROW_TAKEOFF_BUFFER,
            Attack::Ultimate => {
                rt.rider.ascend = false;
                rt.rider.descend = false;
                0
            }
            _ => 0,
        };
        rt.rider.takeoff_block = rt.rider.takeoff_block.max(tick_count() + block);
        save(mob, &s);
    }
}

fn release_orb(rider: &mut RiderRuntime, tick: u64) {
    if let Some(a) = rider
        .action
        .as_mut()
        .filter(|a| a.kind == Attack::Orb && !a.released)
    {
        a.released = true;
        block_orb_takeoff(rider, tick, 24);
    }
}

fn block_orb_takeoff(rider: &mut RiderRuntime, tick: u64, duration: u64) {
    rider.takeoff_block = rider.takeoff_block.max(tick + duration);
    rider.ascend = false;
    rider.descend = false;
}

// VolitansRoarAbility.java:75-88,142-162: ground roar blocks takeoff
// from startup through the animation plus ten ticks, including interruption.
fn block_roar_takeoff(rider: &mut RiderRuntime, medium: Medium, tick: u64, startup: bool) {
    if medium == Medium::Ground {
        block_orb_takeoff(rider, tick, if startup { 74 } else { 10 });
    }
}

fn orb_release_end(age: u64) -> u64 {
    // A release during charging must wait for all 13 ready ticks to finish.
    age.max(ORB_READY_TICKS + 1) + ORB_RELEASE_TICK_OFFSET
}

fn orb_animation_clip(age: u64, end: u64, released: bool) -> &'static str {
    if age < ORB_READY_TICKS || (age == ORB_READY_TICKS && released) {
        "poison_ball_ready"
    } else if age + ORB_RELEASE_TICK_OFFSET < end {
        "poison_ball_hold"
    } else {
        "poison_ball_shoot"
    }
}

fn orb_velocity(
    origin: [f64; 3],
    fallback: [f64; 3],
    target: Option<([f64; 3], [f64; 3])>,
) -> [f64; 3] {
    let direction = target
        .map(|(eye, motion)| offset(add(eye, motion.map(|x| x * 0.6)), origin))
        .filter(|d| length_squared(*d) > 1.0e-6)
        .map_or(fallback, unit);
    direction.map(|x| x * 3.5)
}

fn look_dir(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [-sy * cp, -sp, cy * cp]
}

fn dash_speed(distance: f64, ticks: i32, drag: f64) -> f64 {
    distance / (0..ticks).map(|i| drag.powi(i)).sum::<f64>()
}

fn dash_direction(yaw: f32, direction: usize) -> [f64; 3] {
    let angle = match direction {
        0 => 0.0,
        1 => 180.0,
        2 => -90.0,
        _ => 90.0,
    };
    look_dir(yaw + angle, 0.0)
}

fn dash_duration(direction: usize) -> u64 {
    match direction {
        0 => FORWARD_DASH_TICKS,
        1 => BACK_DASH_TICKS + DASH_RECOVERY_TICKS,
        _ => SIDE_DODGE_TICKS + DASH_RECOVERY_TICKS,
    }
}

impl Dash {
    fn active(&self, now: u64) -> bool {
        now.saturating_sub(self.start) < dash_duration(self.direction)
    }
}

fn begin_dash(rt: &mut Runtime, tick: u64, direction: usize, velocity: [f64; 3]) {
    block_orb_takeoff(&mut rt.rider, tick, dash_duration(direction));
    // The released clips play independently of the ground nudge and its recovery.
    rt.movement_animation = Some(TimedClip {
        name: DASH_CLIPS[direction],
        end: tick + [27, 21, 25, 25][direction],
    });
    rt.rider.dash = Some(Dash {
        direction,
        start: tick,
        velocity,
        damage_applied: false,
    });
}

fn dash_sound(world: World<'_>, mob: Entity<'_>, direction: usize) {
    if crate::eggs::is_juvenile(mob) {
        return;
    }
    let event = if direction < 2 {
        DASH_CLIPS[direction]
    } else {
        "dodge"
    };
    if cfg!(feature = "original-assets") {
        if let Some(e) = EFFECTS.get() {
            e.start_entity_audio(
                world,
                mob.id(),
                &format!("saintsdragons:volitans_{event}"),
                SOUND_NEUTRAL,
                1.6,
                1.0,
                60,
                false,
            );
        }
    } else {
        sound(world, mob, event, 1.6);
    }
}

fn start_dash(world: World<'_>, mob: Entity<'_>, rt: &mut Runtime, v: EntityView, i: usize) {
    let tick = tick_count();
    if medium(world, v) != Medium::Ground
        || rt.rider.movement.aerial()
        || mob
            .water_contact()
            .is_some_and(|(wet, eyes, _)| wet || eyes)
        || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
        || crate::taming::order_name(mob) == "stay"
        || (i != 0 && crate::stun::volitans_stunned(mob) && !crate::taming::is_tamed(mob))
        || tick < rt.rider.dash_ready
        || rt.rider.action.as_ref().is_some_and(|a| {
            a.kind == Attack::Burrow && tick.saturating_sub(a.start) >= 14 && a.exit.is_none()
        })
        || rt.rider.dash_active(tick)
    {
        return;
    }
    let speed = match i {
        0 => dash_speed(
            FORWARD_DASH_DISTANCE,
            FORWARD_DASH_TICKS as i32,
            DASH_HORIZONTAL_DRAG,
        ),
        1 => dash_speed(
            BACK_DASH_DISTANCE,
            BACK_DASH_TICKS as i32,
            DASH_HORIZONTAL_DRAG,
        ),
        _ => SIDE_DODGE_DISTANCE / SIDE_DODGE_TICKS as f64,
    };
    begin_dash(rt, tick, i, dash_direction(v.yaw, i).map(|x| x * speed));
    rt.rider.dash_ready = tick + DASH_COOLDOWN;
    dash_sound(world, mob, i);
}
fn dash_vertical_motion(direction: usize, vertical: f64) -> f64 {
    vertical.min(0.0)
        * if direction == 0 {
            1.0
        } else {
            DASH_VERTICAL_DRAG
        }
}

fn update_dash(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    v: EntityView,
    rider_yaw: Option<f32>,
) -> bool {
    let tick = tick_count();
    let Some(dash) = rt.rider.dash.as_mut() else {
        return false;
    };
    let age = tick.saturating_sub(dash.start);
    if !dash.active(tick) {
        rt.rider.dash = None;
        return false;
    }
    if let Some(yaw) = rider_yaw {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            ..Default::default()
        });
        dash.velocity = steer_dash(dash.velocity, yaw, dash.direction);
    }
    if dash_damage_due(dash, age, rider_yaw.is_some()) {
        let width = mob.body().map_or(2.0, |b| b.max[0] - b.min[0]);
        let center = mob.body().map_or(v.position, |b| {
            std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5)
        });
        let center = add(center, look_dir(v.yaw, v.pitch).map(|x| x * width * 0.75));
        for_near(world, mob, center, 8.0, false, |t| {
            if t.is_attackable() == Some(true) {
                hit(world, mob, t, bonuses(world, mob).physical(t, 16.0));
            }
        });
    } else if dash.direction == 1 && age == BACK_DASH_TICKS {
        let width = mob.body().map_or(2.0, |b| b.max[0] - b.min[0]);
        let muzzle = breath_origin(mob, v, v.head_yaw, v.pitch);
        for spread in [-0.24, 0.0, 0.24] {
            let (position, direction) = dash_spine_geometry(v.yaw, width, muzzle, spread);
            let jitter = || {
                let sample = || crate::ai::random(1 << 24) as f64 / f64::from(1 << 24);
                (sample() - sample()) * 0.0172275 * 0.10
            };
            rt.shots.push(Shot {
                kind: ShotKind::DashSpine,
                spine_damage: bonuses(world, mob).ability(5.0),
                pos: position,
                velocity: direction.map(|x| (x + jitter()) * 2.9),
                age: 0,
                display: None,
                learning_token: 0,
                breath_stats: None,
                breath_section: None,
            });
        }
    }
    let recovery = (dash.direction == 1 && age >= BACK_DASH_TICKS)
        || (dash.direction >= 2 && age >= SIDE_DODGE_TICKS);
    motion(
        mob,
        if recovery {
            recovery_motion(dash.direction, dash.velocity, v.motion[1], v.on_ground)
        } else {
            [
                dash.velocity[0],
                dash_vertical_motion(dash.direction, v.motion[1]),
                dash.velocity[2],
            ]
        },
    );
    let drag = match dash.direction {
        0 => DASH_HORIZONTAL_DRAG,
        1 if age < BACK_DASH_TICKS => DASH_HORIZONTAL_DRAG,
        2 | 3 if age < SIDE_DODGE_TICKS => 1.0,
        _ => DASH_RECOVERY_DRAG,
    };
    dash.velocity = dash.velocity.map(|x| x * drag);
    true
}

fn steer_dash(velocity: [f64; 3], yaw: f32, direction: usize) -> [f64; 3] {
    let speed = velocity[0].hypot(velocity[2]);
    if speed < 1e-6 {
        return velocity;
    }
    let [x, _, z] = dash_direction(yaw, direction);
    [x * speed, velocity[1], z * speed]
}

fn dash_damage_due(dash: &mut Dash, age: u64, mounted: bool) -> bool {
    if dash.direction != 0 || dash.damage_applied || age < 14 || !mounted {
        return false;
    }
    dash.damage_applied = true;
    true
}

fn recovery_motion(
    direction: usize,
    velocity: [f64; 3],
    vertical: f64,
    grounded: bool,
) -> [f64; 3] {
    let drag = if grounded {
        1.0
    } else if direction == 1 {
        0.90
    } else {
        0.88
    };
    let y = if grounded {
        vertical.max(0.0)
    } else {
        ((vertical - 0.22) * 0.98).min(-0.45)
    };
    [velocity[0] * drag, y, velocity[2] * drag]
}

/// DragonMeleeGeometry.bodyForwardAttack and sweep.
fn melee_sweep(v: EntityView, width: f64, height: f64, range: f64) -> ([f64; 3], [f64; 3]) {
    let forward = look_dir(v.body_yaw, 0.0);
    let origin = add(
        add(v.position, [0.0, height * 0.52, 0.0]),
        forward.map(|x| x * (width * 0.35 + 2.0)),
    );
    let end = add(origin, forward.map(|x| x * range));
    (
        std::array::from_fn(|i| origin[i].min(end[i]) - range),
        std::array::from_fn(|i| origin[i].max(end[i]) + range),
    )
}

fn rider_melee(world: World<'_>, mob: Entity<'_>, a: &mut Action, v: EntityView, age: u64) {
    if !melee_active(a.kind, age) {
        return;
    }
    let (width, height) = mob
        .body()
        .map_or((2.0, 2.0), |b| (b.max[0] - b.min[0], b.max[1] - b.min[1]));
    let (range, color) = melee_geometry(a.kind);
    let (min, max) = melee_sweep(v, width, height, range);
    if age == melee_first(a.kind) {
        crate::debug::ability_box(world, mob, min, max, color);
    }
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::entities::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |t| {
            if !enemy(world, mob, t) || t.is_attackable() != Some(true) || !a.hit.insert(id) {
                return;
            }
            apply_melee(world, mob, t, a.kind, v);
        });
    }
}

/// Tick the rider-controlled sections, sharing autonomous roar, burrow and projectile effects.
fn run_rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    rt: &mut Runtime,
    a: &mut Action,
    v: EntityView,
    look: EntityView,
) -> bool {
    let age = tick_count().saturating_sub(a.start);
    match a.kind {
        Attack::Bite | Attack::Claw | Attack::Gore => rider_melee(world, mob, a, v, age),
        Attack::Orb => {
            if a.released && age > ORB_READY_TICKS && a.duration == u64::MAX {
                a.duration = orb_release_end(age);
                sound(world, mob, "poison_ball_shoot", 2.0);
            }
            if age >= a.duration {
                let origin = breath_origin(mob, v, v.head_yaw, v.pitch);
                crate::effect_actors::charged::volitans(
                    world,
                    mob,
                    origin,
                    orb_velocity(origin, look_dir(look.yaw, look.pitch), None),
                );
                return false;
            }
        }
        Attack::Breath => {
            if age >= BREATH_STARTUP {
                if age >= a.duration {
                    return false;
                }
                let mut s = saved(mob);
                if age == BREATH_STARTUP {
                    refresh_breath(&mut s, now(world), a.poison);
                }
                let can_continue = drain_breath(&mut s, breath_drain(), a.poison);
                touch_breath(&mut s, now(world), a.poison);
                save(mob, &s);
                if !can_continue {
                    return false;
                }
                if breath_loop_due(age) {
                    sound(world, mob, "breathing", 2.0);
                }
                if let Some(tick) = breath_emission_tick(mob.age(), tick_count()) {
                    rt.emit_breath(
                        tick,
                        breath_origin(mob, v, v.head_yaw, v.pitch),
                        look_dir(look.yaw, look.pitch),
                        a.poison,
                        0,
                        breath_stats(world, mob, a.poison),
                    );
                }
            }
        }
        Attack::Roar | Attack::Burrow => {
            return run_action(world, mob, rt, a, v, None, f64::INFINITY, medium(world, v));
        }
        Attack::Ultimate => {
            if let Some((impact, _)) = a.exit {
                return tick_count().saturating_sub(impact) < 20;
            }
            if age < 25 {
                motion(mob, [v.motion[0] * 0.78, 0.0, v.motion[2] * 0.78]);
            } else if age == 25 {
                // ACTIVE entry sets the initial speed; impact and acceleration
                // begin on the next ability tick (VolitansUltimateAbility).
                motion(mob, slam_motion(v.motion, age));
            } else if age >= 12025 {
                a.exit = Some((tick_count(), false));
            } else if v.on_ground {
                a.exit = Some((tick_count(), false));
                rt.trigger_slam_impact_animation(tick_count());
                block_orb_takeoff(&mut rt.rider, tick_count(), 28);
                motion(mob, [0.0; 3]);
                sound(world, mob, "slammed", 1.9);
                if let Some(effects) = crate::EFFECTS.get() {
                    crate::config::screen_shake(effects, world, mob.id(), 20.0, 1.2, 12, 0.0);
                }
                let ground = [
                    v.position[0],
                    mob.body().map_or(v.position[1], |b| b.min[1]),
                    v.position[2],
                ];
                crate::vfx::volitans_impact_ground(world, ground, v.yaw);
                for_near(world, mob, v.position, 20.0, true, |t| {
                    let poison_active = !venom_neutralized(mob);
                    if t.is_attackable() == Some(true) && (!poison_active || !poison_immune(t)) {
                        hit(world, mob, t, bonuses(world, mob).elemental(24.0));
                        if poison_active {
                            t.add_effect("minecraft:poison", 600, 1, false, true);
                        }
                        stun(t, 40);
                        if let Some(tv) = t.view() {
                            motion(
                                t,
                                add(tv.motion, slam_push(offset(tv.position, v.position))),
                            );
                        }
                    }
                });
                for wave in 0..3 {
                    spine_ring(rt, mob, v, impact_ring(wave));
                }
            } else {
                motion(mob, slam_motion(v.motion, age));
            }
        }
        Attack::Flex => {}
    }
    age < a.duration
}

/// Called by the existing mounted movement goal. Does not compete with its motion writes.
pub fn ride(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    v: EntityView,
    look: EntityView,
    input: [f64; 3],
    keys: i32,
) {
    let mut rt = with_runtime(mob, std::mem::take);
    reset_rider(&mut rt, player.id());
    rt.rider.expire_movement(tick_count());
    if tick_count() < rt.rider.takeoff_block {
        rt.rider.ascend = false;
        rt.rider.descend = false;
    }
    if rt
        .rider
        .primary
        .is_some_and(|p| primary_held(p, Instant::now()))
    {
        rt.rider.primary = None;
        start_rider(world, mob, &mut rt, Attack::Orb, v);
    }
    if rt
        .rider
        .tertiary
        .is_some_and(|p| tertiary_held(p, tick_count()))
    {
        rt.rider.tertiary = None;
        start_rider(world, mob, &mut rt, Attack::Breath, v);
    }
    if let Some(mut a) = rt.rider.action.take() {
        let ongoing = run_rider_action(world, mob, &mut rt, &mut a, v, look);
        rt.rider.action = Some(a);
        if !ongoing {
            finish_rider(world, mob, &mut rt);
        }
    }
    let locked = rt
        .rider
        .action
        .as_ref()
        .is_some_and(|a| rider_locked(a, tick_count()));
    let ultimate = rt
        .rider
        .action
        .as_ref()
        .is_some_and(|a| a.kind == Attack::Ultimate);
    let tick = tick_count();
    rt.rider.dash.take_if(|dash| !dash.active(tick));
    let travel = rider_travel(ultimate, rt.rider.dash_active(tick), locked);
    if locked {
        rt.rider.accelerate = false;
        if !rt.rider.movement.aerial() {
            rt.rider.ascend = false;
            rt.rider.descend = false;
        }
    }
    if travel == RiderTravel::Burst {
        let yaw = if locked {
            look.yaw
        } else {
            ridden::yaw(v.yaw, look.yaw)
        };
        update_dash(world, mob, &mut rt, v, Some(yaw));
    } else if matches!(travel, RiderTravel::Slam | RiderTravel::Locked) {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw: look.yaw,
            body_yaw: look.yaw,
            head_yaw: look.yaw,
            ..Default::default()
        });
        if travel == RiderTravel::Locked {
            motion(mob, [0.0, v.motion[1].min(0.0), 0.0]);
        }
    } else {
        let active = rt.rider.action.as_ref();
        let m = medium(world, v);
        let burrowing = active.is_some_and(|a| a.kind == Attack::Burrow);
        let takeoff_allowed =
            tick_count() >= rt.rider.takeoff_block && active.is_none_or(|a| a.kind == Attack::Orb);
        let up = takeoff_allowed && (rt.rider.ascend || keys & PLAYER_INPUT_JUMP != 0);
        let down = !burrowing
            && (tick_count() >= rt.rider.takeoff_block || rt.rider.movement.aerial())
            && rt.rider.descend;
        let sprint = !burrowing && (rt.rider.accelerate || keys & PLAYER_INPUT_SPRINT != 0);
        let yaw = ridden::yaw(v.yaw, look.yaw);
        let key_pitch = rt.rider.key_pitch;
        let velocity = rt.rider.movement.tick(
            world,
            mob,
            v,
            m,
            ridden::Controls {
                input,
                yaw,
                pitch: look.pitch,
                up,
                down,
                sprint,
                key_pitch,
                burrowing,
            },
        );
        mob.set_pitch(if m == Medium::Ground || key_pitch {
            0.0
        } else {
            v.pitch + (look.pitch.clamp(-45.0, 45.0) - v.pitch) * 0.28
        });
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            motion: velocity,
            ..Default::default()
        });
    }
    mob.reset_fall_distance();
    player.reset_fall_distance();
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, rt.rider.movement.aerial() || ultimate);
    }
    if let Some(ai) = MOB_AI.get() {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    with_runtime(mob, |s| *s = rt);
}

#[derive(Debug, PartialEq, Eq)]
enum RiderTravel {
    Slam,
    Burst,
    Locked,
    Normal,
}

fn rider_travel(ultimate: bool, burst: bool, locked: bool) -> RiderTravel {
    // Volitans.travel checks slam, ground nudges and recovery, then the control lock.
    if ultimate {
        RiderTravel::Slam
    } else if burst {
        RiderTravel::Burst
    } else if locked {
        RiderTravel::Locked
    } else {
        RiderTravel::Normal
    }
}
fn stun(t: Entity<'_>, ticks: i32) {
    if t.view().is_some_and(|v| v.kind & ENTITY_PLAYER == 0) {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(t);
        }
        motion(t, [0.0; 3]);
        t.add_effect("minecraft:slowness", ticks, 6, false, true);
        t.add_effect("minecraft:weakness", ticks, 1, false, true);
        t.add_effect("minecraft:blindness", ticks.min(20), 0, false, true);
    }
}
fn for_near(
    world: World<'_>,
    mob: Entity<'_>,
    p: [f64; 3],
    radius: f64,
    sphere: bool,
    mut f: impl FnMut(Entity<'_>),
) {
    if let Some(e) = ENTITIES.get() {
        for id in e.entities_matching(
            world,
            add(p, [-radius; 3]),
            add(p, [radius; 3]),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING,
        ) {
            e.with_entity(world, id, |t| {
                if enemy(world, mob, t)
                    && (!sphere || t.view().is_some_and(|v| distance(v.position, p) <= radius))
                {
                    f(t);
                }
            });
        }
    }
}
fn breath_stats(
    world: World<'_>,
    mob: Entity<'_>,
    poison: bool,
) -> crate::dragon_config::VolitansBreathStats {
    let mut stats = crate::dragon_config::volitans_breath_stats(poison);
    stats.damage = bonuses(world, mob).elemental(stats.damage);
    stats
}

fn roar_stats(ground: bool) -> (f32, i32, i32) {
    let (key, duration_key, level_key, damage, duration, level) = if ground {
        (
            "roar_ground",
            "roar_ground_poison_duration_ticks",
            "roar_ground_poison_level",
            10.0,
            1200.0,
            3.0,
        )
    } else {
        (
            "roar_air_water",
            "roar_air_water_poison_duration_ticks",
            "roar_air_water_poison_level",
            7.0,
            200.0,
            2.0,
        )
    };
    (
        crate::dragon_config::damage("volitans", key, damage),
        crate::dragon_config::extra("volitans", duration_key, duration)
            .round()
            .max(0.0) as i32,
        crate::dragon_config::extra("volitans", level_key, level)
            .floor()
            .clamp(0.0, 4.0) as i32
            - 1,
    )
}

fn roar_spine_pulse(ground: bool, age: u64) -> Option<u64> {
    let (start, end) = if ground { (23, 63) } else { (5, 33) };
    ((start..end).contains(&age) && (age - start).is_multiple_of(6)).then(|| (age - start) / 6)
}

#[derive(Clone, Copy)]
struct SpineRing {
    count: u32,
    angle: f64,
    speed: f64,
    vertical: f64,
    width_factor: f64,
    min_radius: f64,
    scale: f64,
    jitter: f64,
    speed_jitter: f64,
}

fn roar_rings(ground: bool, pulse: u64) -> [SpineRing; 2] {
    let angle = if pulse.is_multiple_of(2) {
        0.0
    } else {
        std::f64::consts::PI / 12.0
    };
    let outer = SpineRing {
        count: if ground { 10 } else { 5 },
        angle,
        speed: if ground { 1.20 } else { 1.05 },
        vertical: if ground { 0.22 } else { 0.18 },
        width_factor: if ground { 0.65 } else { 0.58 },
        min_radius: if ground { 1.25 } else { 1.1 },
        scale: 1.0,
        jitter: 0.08,
        speed_jitter: 0.16,
    };
    [
        outer,
        SpineRing {
            count: if ground { 8 } else { 4 },
            angle: angle + std::f64::consts::PI / 8.0,
            speed: if ground { 1.45 } else { 1.25 },
            vertical: if ground { 0.05 } else { 0.04 },
            scale: if ground { 0.85 } else { 0.82 },
            ..outer
        },
    ]
}

fn impact_ring(wave: u32) -> SpineRing {
    let n = f64::from(wave);
    SpineRing {
        count: 10 + wave * 2,
        angle: std::f64::consts::PI / 10.0 * n,
        speed: 1.2 + n * 0.25,
        vertical: 0.14 + n * 0.07,
        width_factor: 0.65,
        min_radius: 1.25,
        scale: 1.0 + n * 0.35,
        jitter: 0.10,
        speed_jitter: 0.18,
    }
}

// VolitansUltimateAbility.tryAbility: falling without flight is not a slam.
fn can_start_ultimate(medium: Medium, flying: bool) -> bool {
    medium == Medium::Air && flying
}

fn slam_motion(current: [f64; 3], age: u64) -> [f64; 3] {
    let damping = if age == 25 { 0.78 } else { 1.0 };
    [
        current[0] * damping,
        -2.5 - 0.15 * age.saturating_sub(25) as f64,
        current[2] * damping,
    ]
}

fn slam_push(delta: [f64; 3]) -> [f64; 3] {
    let direction = if length_squared(delta) < 1e-4 {
        [0.0, 0.0, 1.0]
    } else {
        unit(delta)
    };
    [direction[0], 0.45, direction[2]]
}

fn spine_ring(rt: &mut Runtime, mob: Entity<'_>, v: EntityView, ring: SpineRing) {
    let (width, height) = mob
        .body()
        .map_or((2.0, 2.0), |b| (b.max[0] - b.min[0], b.max[1] - b.min[1]));
    let r = (width * ring.width_factor).max(ring.min_radius) * ring.scale;
    let p = add(v.position, [0.0, height * 0.55, 0.0]);
    let jitter = || crate::ai::random(1 << 24) as f64 / f64::from(1 << 24) - 0.5;
    for i in 0..ring.count {
        let angle = ring.angle + std::f64::consts::TAU * f64::from(i) / f64::from(ring.count);
        let (sin, cos) = angle.sin_cos();
        let direction = unit([
            cos + jitter() * ring.jitter,
            ring.vertical + jitter() * 0.06,
            sin + jitter() * ring.jitter,
        ]);
        let horizontal = unit([direction[0], 0.0, direction[2]]);
        let speed = ring.speed + jitter() * ring.speed_jitter;
        rt.shots.push(Shot {
            kind: ShotKind::Spine,
            spine_damage: 0.0,
            pos: add(p, horizontal.map(|x| x * r)),
            velocity: direction.map(|x| x * speed),
            age: 0,
            display: None,
            learning_token: 0,
            breath_stats: None,
            breath_section: None,
        });
    }
}
pub(crate) fn orb_motion(mut velocity: [f64; 3], age: u32) -> [f64; 3] {
    // VolitansPoisonOrbEntity.tick: ramp gravity over the first 20 ticks.
    velocity[1] -= 0.05 * (f64::from(age) / 20.0).min(1.0);
    velocity
}
fn water_contact(world: World<'_>, pos: Pos) -> bool {
    let mut states = [0];
    if !world.read(&[pos], &mut states) {
        return false;
    }
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let Some(name) = content.describe_state(states[0]) else {
        return false;
    };
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    if world
        .fluid_id(pos)
        .is_some_and(|s| matches!(s.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
    {
        if let Some(state) = content.state("minecraft:cobblestone")
            && world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: UPDATE_ALL,
            }]) == 1
            && let Some(effects) = EFFECTS.get()
        {
            effects.play_sound(
                world,
                center,
                "minecraft:block.lava.extinguish",
                SOUND_NEUTRAL,
                0.5,
                2.6,
            );
        }
        return false;
    }
    if !matches!(
        name.split('[').next(),
        Some("minecraft:fire" | "minecraft:soul_fire")
    ) || !world.destroy(pos, false)
    {
        return false;
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            center,
            "minecraft:block.fire.extinguish",
            SOUND_NEUTRAL,
            0.5,
            2.6,
        );
    }
    true
}

fn award_fire_hydrant(world: World<'_>, mob: Entity<'_>) {
    let rider = MOBS.get().and_then(|m| m.passengers(mob).first().copied());
    if let (Some(rider), Some(entities)) = (rider, ENTITIES.get())
        && entities
            .with_entity(world, rider, |player| {
                if !player.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0) {
                    return false;
                }
                crate::advancements::award(player, "fire_hydrant", "fire_hydrant");
                true
            })
            .unwrap_or(false)
    {
        return;
    }
    if let Some(owner) = crate::taming::owner(mob) {
        crate::advancements::award_uuid(world, owner, "fire_hydrant", "fire_hydrant");
    }
}
/// First entry time along a segment, including a start inside the box.
fn segment_entry(start: [f64; 3], delta: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let (mut near, mut far) = (0.0_f64, 1.0_f64);
    for axis in 0..3 {
        if delta[axis] == 0.0 {
            if !(min[axis]..=max[axis]).contains(&start[axis]) {
                return None;
            }
        } else {
            let a = (min[axis] - start[axis]) / delta[axis];
            let b = (max[axis] - start[axis]) / delta[axis];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return None;
            }
        }
    }
    Some(near)
}

/// The host identifies the first collider cell; recover its exact shape intersection.
pub(crate) fn collider_entry(world: World<'_>, start: [f64; 3], delta: [f64; 3]) -> Option<f64> {
    let (block, _) = world.raycast(start, add(start, delta), None)?;
    let block = block?;
    let origin = [f64::from(block.x), f64::from(block.y), f64::from(block.z)];
    world
        .collision_shape(block)?
        .iter()
        .filter_map(|b| segment_entry(start, delta, add(origin, b.min), add(origin, b.max)))
        .min_by(f64::total_cmp)
}

fn spine_motion(kind: ShotKind, velocity: [f64; 3], wet: bool) -> [f64; 3] {
    let drag = if wet { 0.6 } else { 0.99 };
    let mut velocity = velocity.map(|x| x * drag);
    if kind == ShotKind::Spine {
        velocity[1] -= 0.05;
    }
    velocity
}

fn spine_impact(kind: ShotKind, poison_active: bool, immune: bool) -> bool {
    kind == ShotKind::Spine || !poison_active || !immune
}

fn dash_spine_geometry(
    yaw: f32,
    width: f64,
    muzzle: [f64; 3],
    spread: f64,
) -> ([f64; 3], [f64; 3]) {
    let forward = look_dir(yaw, 0.0);
    let right = [-forward[2], 0.0, forward[0]];
    let direction = unit(add(forward, right.map(|x| x * spread)));
    let position = add(
        add(muzzle, direction.map(|x| x * (width * 0.7).max(1.2))),
        [0.0, -3.0, 0.0],
    );
    (position, direction)
}

fn step_spine(world: World<'_>, mob: Entity<'_>, shot: &mut Shot) -> bool {
    let end = add(shot.pos, shot.velocity);
    let block = collider_entry(world, shot.pos, shot.velocity);
    let poison_active = !venom_neutralized(mob);
    let mut closest = None;
    if let Some(entities) = ENTITIES.get() {
        let min = std::array::from_fn(|i| shot.pos[i].min(end[i]) - 0.3);
        let max = std::array::from_fn(|i| shot.pos[i].max(end[i]) + 0.3);
        for id in entities.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING,
        ) {
            entities.with_entity(world, id, |target| {
                if !enemy(world, mob, target)
                    || !spine_impact(shot.kind, poison_active, poison_immune(target))
                {
                    return;
                }
                let Some(body) = target.body() else { return };
                if let Some(t) = segment_entry(
                    shot.pos,
                    shot.velocity,
                    body.min.map(|x| x - 0.3),
                    body.max.map(|x| x + 0.3),
                ) && block.is_none_or(|b| t <= b)
                    && closest.is_none_or(|(previous, _)| t < previous)
                {
                    closest = Some((t, id));
                }
            });
        }
        if let Some((_, id)) = closest {
            let consumed = entities
                .with_entity(world, id, |target| {
                    if shot.kind == ShotKind::DashSpine {
                        target.hurt_by(
                            mob.id(),
                            "minecraft:mob_attack",
                            bonuses(world, mob).physical_hit(target, shot.spine_damage),
                        );
                        if poison_active {
                            target.add_effect("minecraft:poison", 100, 0, false, true);
                        }
                    }
                    true
                })
                .unwrap_or(false);
            if consumed {
                return false;
            }
        }
    }
    if let Some(t) = block {
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                world,
                add(shot.pos, shot.velocity.map(|x| x * t)),
                "minecraft:entity.arrow.hit",
                SOUND_NEUTRAL,
                1.0,
                1.2 / (0.9 + crate::ai::random(1000) as f32 * 0.0002),
            );
        }
        return false;
    }
    if shot.age >= 40 {
        return false;
    }
    crate::vfx::projectile(
        world,
        &mut shot.display,
        crate::vfx::SPINE,
        end,
        shot.velocity,
        1.0,
    );
    shot.pos = end;
    let wet = world
        .fluid_id(cell(end))
        .is_some_and(|id| id.ends_with("water"));
    shot.velocity = spine_motion(shot.kind, shot.velocity, wet);
    true
}

struct BreathTick<'a> {
    now: i64,
    hits: &'a mut HashMap<[u8; 16], i64>,
    attempted: HashSet<[u8; 16]>,
    terrain: breath::TerrainCache,
    water_contacts: HashSet<Pos>,
}

/// VolitansBreathStream owns gameplay; the legacy WaterBreathEntity is visual only.
fn step_shot(
    world: World<'_>,
    mob: Entity<'_>,
    shot: &mut Shot,
    tick: &mut BreathTick<'_>,
) -> bool {
    shot.age += 1;
    if matches!(shot.kind, ShotKind::Spine | ShotKind::DashSpine) {
        let alive = step_spine(world, mob, shot);
        if !alive && let Some(display) = shot.display.take() {
            crate::vfx::remove(world, display);
        }
        return alive;
    }
    if shot.age >= breath::LIFETIME || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
        return false;
    }
    let (Some(stats), Some(section), Some(&fluid)) = (
        shot.breath_stats,
        shot.breath_section.as_mut(),
        crate::FLUID_GEOMETRY.get(),
    ) else {
        return false;
    };
    let water = shot.kind == ShotKind::Water;
    let Some((bounds, sweeps)) = section.advance(
        world,
        shot.pos,
        length_squared(shot.velocity).sqrt(),
        water,
        fluid,
        &mut tick.terrain,
    ) else {
        return false;
    };
    if let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) {
        for id in entities.entities_matching(
            world,
            bounds.min,
            bounds.max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING,
        ) {
            entities.with_entity(world, id, |target| {
                if !enemy(world, mob, target)
                    || crate::abilities::village_defender(target.type_id())
                {
                    return;
                }
                let (Some(uuid), Some(body)) = (mobs.uuid(target), target.body()) else {
                    return;
                };
                if tick.attempted.contains(&uuid) || tick.hits.contains_key(&uuid) {
                    return;
                }
                let Some(sweep) = sweeps.iter().find(|s| {
                    s.hits(CollisionBox {
                        min: body.min,
                        max: body.max,
                    })
                }) else {
                    return;
                };
                tick.attempted.insert(uuid);
                let poison_active = !venom_neutralized(mob);
                if !water && poison_active && poison_immune(target) {
                    learning::contact_token(mob, shot.learning_token, uuid, false);
                    return;
                }
                let damaged = stats.damage > 0.0
                    && MOB_AI
                        .get()
                        .is_some_and(|ai| ai.attack(world, mob, id, stats.damage));
                learning::contact_token(mob, shot.learning_token, uuid, damaged);
                if water {
                    if let Some(v) = target.view() {
                        let mut direction = offset(v.position, sweep.start);
                        if length_squared(direction) < 1e-6 {
                            direction = sweep.direction();
                        }
                        let d = unit(direction);
                        motion(target, add(v.motion, [d[0] * 0.14, 0.04, d[2] * 0.14]));
                    }
                } else if poison_active && stats.poison_ticks > 0 && stats.poison_amplifier >= 0 {
                    target.add_effect(
                        "minecraft:poison",
                        stats.poison_ticks,
                        stats.poison_amplifier as u8,
                        false,
                        true,
                    );
                }
                tick.hits.insert(uuid, tick.now + 2);
            });
        }
    }
    if sweeps.iter().any(breath::Sweep::blocked) {
        learning::terrain_contact_token(mob, shot.learning_token);
    }
    if water {
        for sweep in &sweeps {
            sweep.water_contacts(&mut tick.water_contacts);
        }
    }
    let next = add(shot.pos, shot.velocity);
    let visual = if water {
        "minecraft:splash"
    } else {
        "minecraft:witch"
    };
    particle(world, visual, next, 0.15, 2);
    if shot.age % 5 == 1 {
        let element = if water {
            crate::vfx::Element::Water
        } else {
            crate::vfx::Element::Poison
        };
        let radius = 0.8 + f64::from(shot.age) * 0.16;
        crate::vfx::breath(world, shot.pos, next, element, radius.min(3.0) as f32);
    }
    shot.pos = next;
    shot.velocity = shot.velocity.map(|x| x * breath::DRAG);
    !section.finished()
}
// VolitansAnimationHandler.java:176-185 selects movement from ground state or
// animation motion; RideableDragonBase.java:268-297 derives rider ground state
// from deadzoned forward and strafe input.
fn burrow_animation_moving(input: [f64; 3], moving: bool) -> bool {
    let deadzone = |raw: f64| {
        let value = raw.abs() as f32;
        if value > 0.02 { value } else { 0.0 }
    };
    moving || deadzone(input[0]) + deadzone(input[2]) > 0.05
}

fn burrow_shake(input: [f64; 3], motion: [f64; 3]) -> f32 {
    if (input[0] * 0.4).abs() > 0.03
        || (input[2] * if input[2] < 0.0 { 0.4 } else { 0.8 }).abs() > 0.03
        || motion[0] * motion[0] + motion[2] * motion[2] > 0.0016
    {
        0.12
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct VisualAnimation {
    pub clip: Option<&'static str>,
    movement_trigger: Option<&'static str>,
    layers: crate::visuals::AnimationLayers,
    aerial: bool,
    locked: bool,
}

impl VisualAnimation {
    pub(crate) fn layers(
        self,
        movement_override: Option<&'static str>,
        fallback: &'static str,
    ) -> crate::visuals::AnimationLayers {
        let mut layers = self.layers;
        layers.movement = self
            .movement_trigger
            .or(movement_override)
            .or(layers.movement);
        if !self.aerial && !self.locked {
            layers.movement = layers.movement.or(Some(fallback));
        }
        if matches!(movement_override, Some("stunned" | "underwater_stunned")) {
            layers.flight = None;
        } else if self.aerial {
            layers.flight = layers.flight.or(Some(fallback));
        }
        layers
    }
}

impl Runtime {
    fn visual_animation(
        &self,
        now: u64,
        moving: bool,
        sit: Option<&'static str>,
        flight: Option<&'static str>,
        airborne: bool,
    ) -> VisualAnimation {
        let active = self.rider.action.as_ref().or(self.action.as_ref());
        let ability = active.map(|action| action.animation_clip(now, moving));
        let breath_end = (now < self.breath_end_until).then_some("breath_end");
        let aerial = airborne || self.rider.movement.aerial() || flight.is_some();
        let locked = self.rider.movement.locked(now)
            || active.is_some_and(|action| rider_locked(action, now));
        let locomotion = self.rider.movement.clip;
        let movement_trigger = self.movement_animation.and_then(|clip| clip.active(now));
        let action_clip =
            |slot: usize| self.melee_animation[slot].and_then(|clip| clip.active(now));
        let burrow_move = ability.filter(|clip| matches!(*clip, "burrow_idle" | "burrow_move"));
        VisualAnimation {
            clip: ability
                .or(breath_end)
                .or_else(|| {
                    self.rider
                        .dash
                        .as_ref()
                        .filter(|dash| dash.active(now))
                        .map(|dash| DASH_CLIPS[dash.direction])
                })
                .or(locomotion)
                .or(sit)
                .or(flight),
            movement_trigger,
            layers: crate::visuals::AnimationLayers {
                movement: if locked || aerial {
                    locomotion.filter(|clip| *clip == "landed")
                } else {
                    sit.or(burrow_move).or(locomotion)
                },
                action: ability
                    .filter(|clip| {
                        matches!(
                            *clip,
                            "breath_start"
                                | "breathing"
                                | "poison_ball_ready"
                                | "poison_ball_hold"
                                | "poison_ball_shoot"
                                | "enter_burrow"
                                | "burrow_exit"
                        )
                    })
                    .or(breath_end)
                    .or_else(|| action_clip(0)),
                fast_action: action_clip(1),
                flight: ability
                    .filter(|clip| matches!(*clip, "slamming" | "slammed"))
                    .or_else(|| self.slam_impact_animation.and_then(|clip| clip.active(now)))
                    .or(flight)
                    .or_else(|| {
                        aerial
                            .then_some(locomotion)
                            .flatten()
                            .filter(|clip| *clip != "landed")
                    }),
                air_action: action_clip(2),
                interaction: None,
            },
            aerial,
            locked,
        }
    }
}

pub(crate) fn ambient(world: World<'_>, mob: Entity<'_>) -> VisualAnimation {
    if let Some(view) = mob.view() {
        let in_water = mob
            .water_contact()
            .map_or_else(|| wet(world, view.position), |(water, _, _)| water);
        with_runtime(mob, |rt| rt.water_preference.tick(in_water));
    }
    let mut state = saved(mob);
    let breathing = with_runtime(mob, |rt| {
        rt.rider
            .action
            .as_ref()
            .or(rt.action.as_ref())
            .is_some_and(|a| {
                a.kind == Attack::Breath && tick_count().saturating_sub(a.start) >= BREATH_STARTUP
            })
    });
    let regen = crate::dragon_config::extra("volitans", "breath_regen_per_tick", 0.0025) as f32;
    if advance_saved(&mut state, breathing, regen) {
        save(mob, &state);
    }
    learning::expire(mob);
    // Drop pressed keys and unfinished abilities when the controlling passenger leaves.
    let rider = MOBS.get().and_then(|m| m.passengers(mob).first().copied());
    let ordered = crate::taming::order_name(mob) == "stay";
    let wet = mob.water_contact().map_or_else(
        || {
            mob.view()
                .is_some_and(|v| medium(world, v) == Medium::Water)
        },
        |(water, eyes, _)| water || eyes,
    );
    let sit_clip = with_runtime(mob, |rt| rt.sitting.tick(ordered, wet, rider.is_some()));
    let stale = with_runtime(mob, |rt| rt.rider.id.is_some() && rt.rider.id != rider);
    if stale {
        let mut rt = with_runtime(mob, std::mem::take);
        finish_rider(world, mob, &mut rt);
        rt.rider = RiderRuntime::default();
        with_runtime(mob, |s| *s = rt);
    }
    let burrowing = is_burrowing(mob);
    let input = rider
        .and_then(|id| {
            ENTITIES
                .get()?
                .with_entity(world, id, |p| p.body().map(|b| b.input))
                .flatten()
        })
        .unwrap_or_default();
    let shake = if burrowing && crate::config::gameplay("screenShakeEnabled") {
        mob.view().map_or(0.0, |v| burrow_shake(input, v.motion))
    } else {
        0.0
    };
    let was_shaking = with_runtime(mob, |rt| {
        std::mem::replace(&mut rt.burrow_shaking, shake > 0.0)
    });
    if (shake > 0.0 || was_shaking)
        && let Some(effects) = EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 20.0, shake, 0, 0.0);
    }
    // Reactive ground movement is independent of the combat goal (including stay).
    if rider.is_none()
        && with_runtime(mob, |rt| rt.rider.dash.is_some())
        && let Some(view) = mob.view()
    {
        let mut rt = with_runtime(mob, std::mem::take);
        update_dash(world, mob, &mut rt, view, None);
        with_runtime(mob, |s| *s = rt);
    }
    let flight = crate::flight::autonomous_takeoff(mob.id()).then_some("takeoff");
    let has_motion = mob
        .view()
        .is_some_and(|v| v.motion[0].hypot(v.motion[2]) > 0.01);
    let moving = if burrowing {
        burrow_animation_moving(input, has_motion)
    } else {
        has_motion
    };
    let airborne = crate::flight::active(mob.id())
        || mob
            .view()
            .is_some_and(|v| !v.on_ground && !wet && v.motion[1] > 0.0);
    let (mut shots, mut hits, animation) = with_runtime(mob, |rt| {
        let animation = rt.visual_animation(
            tick_count(),
            moving,
            sit_clip,
            flight,
            airborne || rt.air.is_landing(),
        );
        (
            std::mem::take(&mut rt.shots),
            std::mem::take(&mut rt.breath_hits),
            animation,
        )
    });
    let time = now(world);
    hits.retain(|_, until| *until > time);
    let mut breath_tick = BreathTick {
        now: time,
        hits: &mut hits,
        attempted: HashSet::new(),
        terrain: breath::TerrainCache::default(),
        water_contacts: HashSet::new(),
    };
    shots.retain_mut(|shot| step_shot(world, mob, shot, &mut breath_tick));
    let mut extinguished = false;
    for pos in breath_tick.water_contacts {
        extinguished |= water_contact(world, pos);
    }
    if extinguished {
        award_fire_hydrant(world, mob);
    }
    with_runtime(mob, |rt| {
        rt.shots = shots;
        rt.breath_hits = hits;
    });
    animation
}

pub(crate) fn rig_meters(
    mob: Entity<'_>,
    owner: i32,
) -> Option<crate::visuals::mounted_meters::Meters> {
    use crate::visuals::mounted_meters::{Meters, Unit};
    let s = saved(mob);
    let now = tick_count();
    // Observing the HUD does not create, alter or extend an ability or its runtime.
    let active = RUNTIME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&mob.id()))
        .filter(|rt| rt.rider.id == Some(owner))
        .and_then(|rt| rt.rider.action.as_ref())
        .is_some_and(|a| {
            a.kind == Attack::Breath
                && a.rider
                && (BREATH_STARTUP..a.duration).contains(&now.saturating_sub(a.start))
        });
    Some(Meters::Volitans {
        energy: Unit::checked(s.energy)?,
        poison: s.breath_poison,
        active,
    })
}
