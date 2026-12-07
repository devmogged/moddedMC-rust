//! Ignivorus ground combat and Skyfall phase transition from 0.9.88.

use crate::combat_raevyx::learning;
use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, abilities, taming};
use moddedmc_api::{
    abi::SOUND_NEUTRAL,
    content::World,
    entities::{Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mob_ai::goal_phase,
    tick_count,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

mod air;
mod breath;
mod leap;
mod skyfall;

pub const TARGETING: u64 = 110;
pub const COMBAT: u64 = 111;
const DATA: &str = "saintsdragons:ignivorus_combat";
// Ignivorus.java expresses remaining breath as a fraction; the port stores used ticks.
const BREATH_CAPACITY: f32 = 240.0;
const BREATH_DEPLETED_USED: f32 = BREATH_CAPACITY * (1.0 - 0.01);
const BREATH_REARM_USED: f32 = BREATH_CAPACITY * (1.0 - 0.20);
const BULLDOZE_HEAD_FORWARD_FALLBACK: f64 = 0.5;
const BULLDOZE_TUNNEL_REACH: f64 = 2.5;
const BULLDOZE_TUNNEL_HALF_WIDTH: f64 = 7.0;
const BULLDOZE_TUNNEL_HEIGHT: i32 = 7;
const PHASE_TWO_RANGE_MODIFIER: &str = "saintsdragons:ignivorus_phase2_follow_range";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Attack {
    Bite,
    Slam,
    Stomp,
    Wing,
    Breath,
    Roar,
    Fireball,
    Skyfall,
    Leap,
}

impl Attack {
    fn clip(self) -> &'static str {
        match self {
            Self::Bite => "bite",
            Self::Slam => "body_slam",
            Self::Stomp => "stomp_right",
            Self::Wing => "wing_swipe_right",
            Self::Breath => "fire_breathing",
            Self::Roar => "roar",
            Self::Fireball => "fireball_level1_charge",
            Self::Skyfall => "skyfall",
            Self::Leap => "leap",
        }
    }
    fn startup_hitbox_clip(self, s: &State) -> Option<&'static str> {
        match self {
            Self::Wing if !s.wing_right => Some("wing_swipe_left"),
            Self::Stomp if !s.right => Some("stomp_left"),
            Self::Bite | Self::Roar | Self::Slam | Self::Stomp | Self::Wing => Some(self.clip()),
            Self::Breath | Self::Fireball | Self::Skyfall | Self::Leap => None,
        }
    }

    fn duration(self, charge: i32) -> i32 {
        match self {
            Self::Bite => 17,
            Self::Slam => 30,
            Self::Stomp => 29,
            Self::Wing => 25,
            Self::Breath => 249,
            Self::Roar => 60,
            Self::Fireball => charge + 15,
            Self::Skyfall => skyfall::DURATION,
            Self::Leap => 48,
        }
    }
    fn index(self) -> usize {
        self as usize
    }
    fn cooldown(self) -> i32 {
        match self {
            Self::Bite => 30,
            Self::Wing => 3,
            Self::Slam => 20,
            Self::Stomp => 6,
            Self::Breath => 400,
            Self::Roar => 320,
            Self::Fireball => 200,
            Self::Skyfall => 6000,
            Self::Leap => 140,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    sit: SitTransition,
    phase_two: bool,
    wild_phase_target: Option<i32>,
    ultimate_used: bool,
    attack: Option<Attack>,
    age: i32,
    target: i32,
    last_hurt: Option<i32>,
    last: Option<Attack>,
    previous: Option<Attack>,
    ready: [i64; 9],
    next_decision: i64,
    charge: i32,
    right: bool,
    wing_right: bool,
    wing_next_left: bool,
    hit: Vec<i32>,
    rider: Option<i32>,
    primary_since: Option<i64>,
    releasing: bool,
    fireball_alignment_ticks: i32,
    fireball_aligned_ticks: i32,
    fireball_needs_alignment: bool,
    fireball_lost_ticks: i32,
    fireball_air: bool,
    air_cadence_ready: i64,
    air_major_ready: i64,
    air_attack: Option<Attack>,
    fireball_direction: Option<[f64; 3]>,
    breath_used: f32,
    breath_depleted: bool,
    melee_mode: bool,
    flex_until: i64,
    flex_ready: i64,
    phase_ready: i64,
    locked_until: i64,
    phase_animation: Option<bool>,
    bulldoze: bool,
    bulldoze_ready: i64,
    bulldoze_hits: Vec<BulldozeHit>,
    descend: bool,
    ascend: bool,
    accelerate: bool,
    key_pitch: bool,
    movement_seen: [u64; 4],
    skyfall_offset: i32,
    skyfall_air: bool,
    skyfall_transition: bool,
    skyfall_wait_landing: bool,
    ranged_flight_deferred_until: i64,
    skyfall_idle_until: Option<i64>,
    leap: leap::State,
    roar_cosmetic: bool,
    breath_opening_emitted: bool,
    breath_visual_direction: Option<[f64; 3]>,
    breath_visual_tick: i64,
    fire_target: Option<[f64; 3]>,
    fire_time: i32,
    breath_aim_target: Option<i32>,
    breath_ai_ticks: i32,
    breath_firing_ticks: i32,
    breath_air_target: bool,
    breath_learned_offset: [f64; 3],
    breath_lost_ticks: i32,
    breath_alignment_ticks: i32,
    breath_blocked_ticks: i32,
    breath_grace_tick: Option<i64>,
}
#[derive(Default, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(default)]
struct SitTransition {
    progress: u8,
    remaining: u8,
    standing: bool,
}

impl SitTransition {
    fn tick(&mut self, ordered: bool, mounted: bool) -> bool {
        let previous = *self;
        self.remaining = self.remaining.saturating_sub(1);
        if ordered {
            if (self.progress == 0 || self.standing) && (self.remaining == 0 || self.standing) {
                self.remaining = 38;
                self.standing = false;
            }
            self.progress = (self.progress + 1).min(38);
        } else if mounted {
            *self = Self::default();
        } else if self.progress > 0 {
            if !self.standing {
                self.remaining = 38;
                self.standing = true;
            }
            self.progress -= 1;
        }
        *self != previous
    }

    fn clip(self) -> Option<&'static str> {
        if self.remaining > 0 {
            Some(if self.standing { "sit_up" } else { "sit_down" })
        } else if self.progress == 38 {
            Some("sit")
        } else {
            None
        }
    }
}

#[test]
fn ignivorus_sit_transitions_last_38_ticks_and_mount_cancels() {
    let mut sit = SitTransition::default();
    for _ in 0..38 {
        sit.tick(true, false);
        assert_eq!(sit.clip(), Some("sit_down"));
    }
    sit.tick(true, false);
    assert_eq!(sit.clip(), Some("sit"));
    for _ in 0..38 {
        sit.tick(false, false);
        assert_eq!(sit.clip(), Some("sit_up"));
    }
    sit.tick(false, false);
    assert_eq!(sit.clip(), None);
    sit.tick(true, false);
    sit.tick(false, true);
    assert_eq!(sit.clip(), None);
}

pub(crate) fn sit_clip(mob: Entity<'_>) -> Option<&'static str> {
    State::load(mob).sit.clip()
}
#[derive(Serialize, Deserialize)]
struct BulldozeHit {
    id: i32,
    until: i64,
}
impl State {
    fn clear_rider_input(&mut self) {
        self.ascend = false;
        self.descend = false;
        self.accelerate = false;
    }

    fn expire_rider_input(&mut self, now: u64) {
        let [ascend, descend, accelerate, pitch] = self
            .movement_seen
            .map(|seen| crate::rider_actions::held_recently(seen, now));
        self.ascend &= ascend;
        self.descend &= descend;
        self.accelerate &= accelerate;
        self.key_pitch &= pitch;
    }

    fn dismount_bulldoze(&mut self, tick: i64) {
        if self.bulldoze {
            self.bulldoze = false;
            self.bulldoze_ready = tick + 40;
            self.locked_until = 0;
            self.bulldoze_hits.clear();
            self.accelerate = false;
        }
    }

    fn follow_range(&self, tamed: bool) -> f64 {
        if !tamed
            && (self.phase_two
                || self.attack == Some(Attack::Skyfall)
                || self.skyfall_wait_landing
                || self.skyfall_idle_until.is_some())
        {
            160.0
        } else {
            128.0
        }
    }

    fn sync_follow_range(&self, mob: Entity<'_>) {
        if let Some(attributes) = crate::ATTRIBUTE_MODIFIERS.get() {
            let bonus = self.follow_range(taming::is_tamed(mob)) - 128.0;
            if bonus > 0.0 {
                attributes.set(
                    mob,
                    "minecraft:follow_range",
                    PHASE_TWO_RANGE_MODIFIER,
                    bonus,
                    moddedmc_api::mobs::AttributeOperation::AddValue,
                    false,
                );
            } else {
                attributes.remove(mob, "minecraft:follow_range", PHASE_TWO_RANGE_MODIFIER);
            }
        }
    }

    fn dismount_phase(&mut self, tick: i64) {
        if self.phase_two {
            self.phase_two = false;
            self.phase_ready = tick + 40;
            self.phase_animation = None;
            self.locked_until = 0;
        }
    }

    fn clear_wild_phase_for_taming(&mut self) {
        self.phase_two = false;
        self.phase_ready = 0;
        self.wild_phase_target = None;
        self.skyfall_wait_landing = false;
        self.ranged_flight_deferred_until = 0;
        self.skyfall_idle_until = None;
        self.skyfall_transition = false;
    }

    fn end_wild_phase(&mut self, tick: i64) {
        self.dismount_phase(tick);
        self.ultimate_used = false;
        self.wild_phase_target = None;
        self.skyfall_wait_landing = false;
        self.ranged_flight_deferred_until = 0;
        self.skyfall_idle_until = None;
    }

    fn step_height(&self, mounted: bool) -> f64 {
        if self.bulldoze && mounted { 0.0 } else { 1.5 }
    }

    fn can_start_ai_breath(&self) -> bool {
        !self.breath_depleted && self.breath_used <= 144.0
    }

    fn record_air_attack(&mut self, attack: Attack, tick: i64, favor: bool) {
        let (cadence, cooldown, major, repeat) = match attack {
            Attack::Fireball => (12, if favor { 240 } else { 400 }, 60, 80),
            Attack::Breath => (12, 0, 30, 0),
            Attack::Bite => (30, 30, 0, 24),
            Attack::Skyfall => (20, 140, 180, 100),
            _ => return,
        };
        self.air_cadence_ready = self.air_cadence_ready.max(tick + cadence);
        self.air_major_ready = self.air_major_ready.max(tick + major);
        self.air_attack = Some(attack);
        self.ready[attack.index()] = self.ready[attack.index()].max(tick + cooldown.max(repeat));
    }

    fn record_ground_melee(&mut self, attack: Attack, tick: i64) {
        // GroundCombatBehaviour records AI pacing when the ability starts.
        let cooldown = match attack {
            Attack::Wing => 30,
            Attack::Slam | Attack::Stomp => 35,
            _ => return,
        };
        self.ready[attack.index()] = self.ready[attack.index()].max(tick + cooldown);
        self.next_decision = self.next_decision.max(tick + cooldown);
    }

    fn finish_ai_cooldown(&mut self, attack: Attack, tick: i64) {
        let airborne = self.air_attack.take() == Some(attack);
        let cooldown = if airborne && matches!(attack, Attack::Bite | Attack::Fireball) {
            20
        } else {
            i64::from(attack.cooldown())
        };
        self.ready[attack.index()] = self.ready[attack.index()].max(tick + cooldown);
        if airborne {
            self.air_cadence_ready = self.air_cadence_ready.max(tick + 10);
        }
    }

    fn drain_breath(&mut self) -> bool {
        // IgnivorusFireBreathAbility.java:233-261 checks energy before draining;
        // the section that exhausts the gauge still emits a breath segment.
        if self.breath_depleted || self.breath_used >= BREATH_CAPACITY {
            return false;
        }
        self.breath_used = (self.breath_used
            + 240.0
                * crate::dragon_config::extra(
                    "ignivorus",
                    "fire_breath_drain_per_tick",
                    1.0 / 240.0,
                )
                .max(0.0) as f32)
            .min(240.0);
        // Starting requires >1% energy, but an active stream drains to 1e-5.
        if self.breath_used >= BREATH_CAPACITY * (1.0 - 1.0e-5) {
            self.breath_depleted = true;
            self.breath_used = 240.0;
        }
        true
    }

    fn binding_blocked(&self, tick: i64) -> bool {
        self.attack.is_some() || tick < self.locked_until
    }

    fn ranged_flight_ready(&self, tick: i64) -> bool {
        !self.skyfall_wait_landing
            && tick >= self.ranged_flight_deferred_until
            && tick >= self.air_cadence_ready
            && tick >= self.air_major_ready
            && tick >= self.locked_until
            && self.attack.is_none()
            && self.ready[Attack::Breath.index()] <= tick
            && self.can_start_ai_breath()
    }

    fn queue_phase_landing(&mut self, tick: i64) {
        self.skyfall_wait_landing = true;
        self.ranged_flight_deferred_until = tick + 200;
    }

    fn reset_fire_target(&mut self) {
        self.fire_target = None;
        self.fire_time = 0;
        self.breath_visual_direction = None;
    }

    fn reset_breath_trial(&mut self) {
        self.breath_ai_ticks = 80 + crate::ai::random(81) as i32;
        self.breath_firing_ticks = 0;
        self.breath_air_target = false;
        self.breath_learned_offset = [0.0; 3];
        self.breath_lost_ticks = 0;
        self.breath_alignment_ticks = 0;
        self.breath_blocked_ticks = 0;
        self.breath_grace_tick = None;
        self.breath_visual_direction = None;
        self.breath_aim_target = None;
        self.fire_target = None;
        self.fire_time = 0;
        self.breath_opening_emitted = false;
    }

    fn breath_grace(&mut self, aligned: bool, blocked: bool, tick: i64) -> bool {
        if self.breath_grace_tick != Some(tick) {
            self.breath_grace_tick = Some(tick);
            self.breath_lost_ticks = if aligned {
                0
            } else {
                self.breath_lost_ticks + 1
            };
            self.breath_alignment_ticks = if !aligned && !blocked {
                self.breath_alignment_ticks + 1
            } else {
                0
            };
            self.breath_blocked_ticks = if blocked {
                self.breath_blocked_ticks + 1
            } else {
                0
            };
        }
        self.breath_alignment_ticks < 20
            && self.breath_blocked_ticks < 12
            && self.breath_lost_ticks < 32
    }

    fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|v| fastnbt::from_bytes(&v).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) {
        if let Ok(nbt) = fastnbt::to_bytes(self) {
            mob.set_data(DATA, &nbt);
        }
    }
}

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let s = State::load(mob);
    let now = moddedmc_api::tick_count() as i64;
    let names = [
        "bite", "slam", "stomp", "wing", "breath", "roar", "fireball", "skyfall", "leap",
    ];
    let cooldowns: std::collections::BTreeMap<_, _> = names
        .into_iter()
        .zip(s.ready.map(|t| (t - now).max(0)))
        .collect();
    serde_json::json!({
        "ability":s.attack.map(Attack::clip),"age":s.age,"cooldowns":cooldowns,
        "decision":(s.next_decision-now).max(0),"last":s.last.map(Attack::clip),
        "phaseTwo":s.phase_two,"charge":s.charge,"breathUsed":s.breath_used
    })
}

fn now() -> i64 {
    tick_count() as i64
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    a.map(|v| v * k)
}
fn length(a: [f64; 3]) -> f64 {
    a.iter().map(|v| v * v).sum::<f64>().sqrt()
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    scale(a, 1.0 / length(a).max(0.00001))
}
fn forward(yaw: f32) -> [f64; 3] {
    let angle = f64::from(yaw).to_radians();
    [-angle.sin(), 0.0, angle.cos()]
}
fn look_direction(yaw: f32, pitch: f32) -> [f64; 3] {
    let p = f64::from(pitch).to_radians();
    let f = forward(yaw);
    [f[0] * p.cos(), -p.sin(), f[2] * p.cos()]
}

fn rider_aim(world: World<'_>, s: &State) -> Option<[f64; 3]> {
    ENTITIES.get()?.with_entity(world, s.rider?, |rider| {
        rider.view().map(|v| look_direction(v.yaw, v.pitch))
    })?
}

fn clamp_fire_direction(desired: [f64; 3], base_yaw: f32, base_pitch: f32) -> [f64; 3] {
    let horizontal = desired[0].hypot(desired[2]);
    let yaw = if horizontal < 0.0001 {
        base_yaw
    } else {
        (-desired[0]).atan2(desired[2]).to_degrees() as f32
    };
    let pitch = (-desired[1]).atan2(horizontal).to_degrees() as f32;
    let yaw_delta = (yaw - base_yaw + 180.0).rem_euclid(360.0) - 180.0;
    look_direction(
        base_yaw + yaw_delta.clamp(-70.0, 70.0),
        base_pitch + (pitch - base_pitch).clamp(-90.0, 90.0),
    )
}

fn turn_fire_direction(previous: [f64; 3], desired: [f64; 3]) -> [f64; 3] {
    let dot = previous
        .iter()
        .zip(desired)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        .clamp(-1.0, 1.0);
    let turn = 6.0_f64.to_radians();
    if dot.acos() <= turn {
        return desired;
    }
    let mut tangent = sub(desired, scale(previous, dot));
    if length(tangent) < 0.0001 {
        // DragonAimHelper.turnDirection chooses a perpendicular tangent for
        // opposite directions, including when the current aim is vertical.
        tangent = if previous[1].abs() < 0.9 {
            [-previous[2], 0.0, previous[0]]
        } else {
            [0.0, previous[2], -previous[1]]
        };
    }
    unit(add(
        scale(previous, turn.cos()),
        scale(unit(tangent), turn.sin()),
    ))
}

fn held_fire_direction(s: &State, now: i64, fallback: [f64; 3]) -> [f64; 3] {
    s.breath_visual_direction
        .filter(|_| now.saturating_sub(s.breath_visual_tick) <= 2)
        .unwrap_or(fallback)
}

fn rotate_fire_offset(offset: [f64; 3], body_yaw: f32) -> [f64; 3] {
    let (sin, cos) = f64::from(body_yaw).to_radians().sin_cos();
    [
        offset[0] * cos - offset[2] * sin,
        offset[1],
        offset[0] * sin + offset[2] * cos,
    ]
}

fn sweep_fire_target(origin: [f64; 3], previous: [f64; 3], tick: i64, yaw: f32) -> [f64; 3] {
    let offset = rotate_fire_offset([(tick as f32 * 0.1).sin() as f64 * 10.0, 0.0, 6.0], yaw);
    add(
        previous,
        scale(sub(add(origin, offset), previous), f64::from(0.1_f32)),
    )
}
pub(crate) fn collision_breath_aim(
    _world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> Option<[f64; 3]> {
    let s = State::load(mob);
    if s.attack != Some(Attack::Breath) || s.age < 9 {
        return None;
    }
    // Use the direction of the actual shot segment, as Java's synced start/end
    // pose does, rather than tracking the target again from the collision rig.
    Some(if now().saturating_sub(s.breath_visual_tick) <= 1 {
        s.breath_visual_direction
            .unwrap_or_else(|| look_direction(view.head_yaw, view.pitch))
    } else {
        look_direction(view.head_yaw, view.pitch)
    })
}

// DragonCombatAim.applyFacing: keep a moving airborne torso on its course.
fn breath_facing(view: EntityView, desired: [f64; 3], direction: [f64; 3]) -> (EntityChange, f32) {
    let yaw = |d: [f64; 3]| (-d[0]).atan2(d[2]).to_degrees() as f32;
    let difference = |to: f32, from: f32| (to - from + 180.0).rem_euclid(360.0) - 180.0;
    let steer_body = view.on_ground || view.motion[0].hypot(view.motion[2]) < 0.1;
    let body = if steer_body {
        let wanted = if view.on_ground { desired } else { direction };
        view.yaw + difference(yaw(wanted), view.yaw).clamp(-6.0, 6.0)
    } else {
        view.body_yaw
    };
    let head = if view.on_ground {
        body + difference(yaw(direction), body).clamp(-70.0, 70.0)
    } else {
        yaw(direction)
    };
    let pitch = (-direction[1])
        .atan2(direction[0].hypot(direction[2]))
        .to_degrees() as f32;
    (
        EntityChange {
            mask: SET_HEAD_YAW
                | if steer_body {
                    SET_YAW | SET_BODY_YAW
                } else {
                    0
                },
            yaw: body,
            body_yaw: body,
            head_yaw: head,
            ..EntityChange::default()
        },
        pitch,
    )
}

fn breath_direction(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    origin: [f64; 3],
) -> Option<[f64; 3]> {
    let view = mob.view()?;
    let desired = if s.rider.is_some() {
        rider_aim(world, s).unwrap_or_else(|| look_direction(view.head_yaw, view.pitch))
    } else if let Some(target) = learning::predict(mob, 1.0, 2.0) {
        let offset = if s.attack == Some(Attack::Breath) {
            s.breath_learned_offset
        } else {
            [0.0; 3]
        };
        unit(sub(add(target, offset), origin))
    } else if s.breath_aim_target.is_some() {
        // Lost sight of an AI target retains the last aim.
        return Some(held_fire_direction(
            s,
            now(),
            look_direction(view.head_yaw, view.pitch),
        ));
    } else {
        s.fire_time += 1;
        let previous = *s.fire_target.get_or_insert_with(|| {
            add(
                origin,
                rotate_fire_offset(
                    [
                        0.0,
                        if crate::ai::random(2) == 0 {
                            50.0
                        } else {
                            10.0
                        },
                        30.0,
                    ],
                    view.body_yaw,
                ),
            )
        });
        let target = sweep_fire_target(origin, previous, now(), view.body_yaw);
        s.fire_target = Some(target);
        let delta = sub(target, origin);
        if length(delta) > 0.001 {
            unit(delta)
        } else {
            look_direction(view.head_yaw, view.pitch)
        }
    };
    let (base_yaw, base_pitch) = if s.rider.is_some() || s.breath_aim_target.is_none() {
        (view.head_yaw, view.pitch)
    } else {
        (view.body_yaw, 0.0)
    };
    let reachable = if s.rider.is_none() && s.breath_aim_target.is_some() && !view.on_ground {
        desired
    } else {
        clamp_fire_direction(desired, base_yaw, base_pitch)
    };
    if s.rider.is_some() || s.breath_aim_target.is_none() {
        // The ability calls refreshFireAimDirection(origin, false) when it
        // emits a section. Rider tick smoothing must not lag the actual shot.
        return Some(reachable);
    }
    let previous = held_fire_direction(s, now(), look_direction(view.head_yaw, view.pitch));
    let direction = turn_fire_direction(previous, reachable);
    let (facing, pitch) = breath_facing(view, desired, direction);
    mob.change(&facing);
    mob.set_pitch(pitch);
    Some(direction)
}

fn finish_ai_breath(world: World<'_>, mob: Entity<'_>, s: &mut State, outcome: learning::Outcome) {
    let fired = s.breath_firing_ticks;
    let outcome = if matches!(outcome, learning::Outcome::Completed) && fired < 10 {
        learning::Outcome::ResponseOnly
    } else {
        outcome
    };
    if fired > 0 {
        learning::defer(mob, outcome, 41);
    } else {
        learning::finish(mob, outcome);
    }
    let cooldown = if fired == 0 {
        40
    } else if s.breath_air_target {
        120 + crate::ai::random(81) as i64
    } else {
        400 + crate::ai::random(201) as i64
    };
    s.ready[Attack::Breath.index()] = now() + cooldown;
    if s.air_attack.take() == Some(Attack::Breath) {
        s.air_cadence_ready = s.air_cadence_ready.max(now() + 10);
    }
    s.attack = None;
    s.reset_fire_target();
    s.hit.clear();
    crate::multipart::trigger(world, mob, "fire_breath_stop");
    if let Some(view) = mob.view() {
        tracked_sound(
            world,
            mob,
            view.position,
            "fire_breath_end",
            2.0,
            breath_pitch(),
            40,
        );
    }
}

fn ai_breath_outcome(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    view: EntityView,
    target: Option<(i32, ([f64; 3], f64))>,
    visible: bool,
) -> Option<learning::Outcome> {
    use learning::Outcome;
    let Some((id, (at, width))) = target.filter(|(id, _)| *id == s.target) else {
        return Some(Outcome::Cancelled);
    };
    if wet(world, mob) {
        return Some(Outcome::Cancelled);
    }
    if s.breath_depleted || s.breath_used >= 240.0 {
        return Some(Outcome::Completed);
    }
    let delta = sub(at, view.position);
    let own_width = mob.body().map_or(2.5, |b| b.max[0] - b.min[0]);
    let half_width = (own_width + width) * 0.5;
    if length(delta) - half_width <= 6.0
        || (view.on_ground && delta[0].hypot(delta[2]) - half_width <= 2.0)
        || s.age >= 9 + s.breath_ai_ticks.max(80)
    {
        return Some(Outcome::Completed);
    }
    if !view.on_ground
        && s.age >= 9
        && visible
        && let Some(predicted) = learning::predict(mob, 4.0, 6.0)
    {
        let horizontal = [delta[0], 0.0, delta[2]];
        let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        if length(horizontal) > 1.0
            && dot(unit(horizontal), forward(view.body_yaw)) < 110.0_f64.to_radians().cos()
        {
            return Some(Outcome::Completed);
        }
        let motion = [view.motion[0], 0.0, view.motion[2]];
        if length(motion) >= 0.1 {
            let course = unit(motion);
            let ahead = dot(horizontal, course);
            let future = sub(predicted, add(view.position, scale(motion, 4.0)));
            let future_ahead = dot(future, course);
            let lateral = (future[0] * course[2] - future[2] * course[0]).abs();
            let clearance = half_width + 3.0;
            if ahead < -2.0
                || (ahead > 0.0
                    && future_ahead < ahead - 0.2
                    && future_ahead < clearance
                    && lateral < clearance)
            {
                return Some(Outcome::Completed);
            }
        }
    }
    let shot = ai_breath_shot(world, mob, s, id, visible, 96.0)?;
    if s.breath_grace(shot.0, shot.1, now()) {
        None
    } else if shot.1 && !shot.2 {
        Some(Outcome::Blocked)
    } else {
        Some(Outcome::Completed)
    }
}

/// Readiness and active fire use the same expanding-square contact geometry.
fn breath_contact(
    origin: [f64; 3],
    direction: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
    range: f64,
) -> Option<(bool, [f64; 3])> {
    let closest = |point: [f64; 3]| std::array::from_fn(|i| point[i].clamp(min[i], max[i]));
    if length(sub(closest(origin), origin)) > range {
        return None;
    }
    let center = std::array::from_fn(|i| (min[i] + max[i]) * 0.5);
    let offset = sub(center, origin);
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let right = unit(cross(
        direction,
        if direction[1].abs() > 0.99 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        },
    ));
    let up = unit(cross(right, direction));
    let projected = |axis: [f64; 3]| {
        (0..3)
            .map(|i| axis[i].abs() * (max[i] - min[i]) * 0.5)
            .sum::<f64>()
    };
    let along = dot(offset, direction);
    let half = (0.6 + 0.3 * along.clamp(0., range)).min(8.);
    let aligned = along + projected(direction) >= 0.
        && along - projected(direction) <= range
        && dot(offset, right).abs() <= half + projected(right)
        && dot(offset, up).abs() <= half + projected(up);
    Some((
        aligned,
        if aligned {
            closest(add(origin, scale(direction, along.clamp(0., range))))
        } else {
            center
        },
    ))
}

fn ai_breath_shot(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    id: i32,
    visible: bool,
    range: f64,
) -> Option<(bool, bool, bool)> {
    if s.attack == Some(Attack::Fireball) {
        return None;
    }
    let view = mob.view()?;
    if s.breath_aim_target != Some(id) {
        s.breath_visual_direction = None;
        s.breath_aim_target = Some(id);
    }
    if !visible {
        // Keep the last aim during the source's sight-loss grace period.
        s.breath_visual_direction = Some(held_fire_direction(
            s,
            now(),
            look_direction(view.head_yaw, view.pitch),
        ));
        s.breath_visual_tick = now();
        return Some((false, true, false));
    }
    let cached = s
        .breath_visual_direction
        .filter(|_| s.breath_visual_tick == now());
    let mut origin = fire_origin(world, mob, s, view.position, view.yaw);
    let direction = if let Some(direction) = cached {
        direction
    } else {
        let direction = breath_direction(world, mob, s, origin)?;
        // getAiFireBreathShot samples the mouth again after the head turns.
        origin = fire_origin(world, mob, s, view.position, view.yaw);
        direction
    };
    s.breath_visual_direction = Some(direction);
    s.breath_visual_tick = now();
    ENTITIES.get()?.with_entity(world, id, |target| {
        let body = target.body()?;
        let Some((aligned, contact)) = breath_contact(origin, direction, body.min, body.max, range)
        else {
            return Some((false, true, true));
        };
        let blocked = !breath_line_clear(world, mob, origin, contact);
        Some((aligned && !blocked, blocked, false))
    })?
}

/// DragonCombatAim.clearLine allows a collider at the target contact itself.
fn breath_line_clear(
    world: World<'_>,
    mob: Entity<'_>,
    origin: [f64; 3],
    contact: [f64; 3],
) -> bool {
    let offset = sub(contact, origin);
    let distance_squared = crate::flight::length_squared(offset);
    if distance_squared < 1.0e-8 {
        return true;
    }
    let Some((block, _)) = world.raycast(origin, contact, Some(mob.id())) else {
        return false;
    };
    let Some(block) = block else {
        return true;
    };
    let distance = distance_squared.sqrt();
    let direction = scale(offset, distance.recip());
    let at = [block.x, block.y, block.z].map(f64::from);
    world
        .collision_shape(block)
        .into_iter()
        .flatten()
        .filter_map(|shape| {
            box_entry_distance(
                origin,
                direction,
                add(at, shape.min),
                add(at, shape.max),
                distance,
            )
        })
        .reduce(f64::min)
        .is_some_and(|hit| hit * hit + 1.0e-6 >= distance_squared)
}

fn breath_shot_ready(world: World<'_>, mob: Entity<'_>, s: &mut State, id: i32) -> bool {
    ai_breath_shot(world, mob, s, id, true, 96.0 * 0.85).is_some_and(|shot| shot.0)
}

fn fireball_entry(
    origin: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
    yaw: f32,
    pitch: f32,
    range: f64,
) -> Option<[f64; 3]> {
    let center = std::array::from_fn(|i| (min[i] + max[i]) * 0.5);
    let offset = sub(center, origin);
    let distance = length(offset);
    if distance < 0.001 || distance > range {
        return None;
    }
    let horizontal = offset[0].hypot(offset[2]);
    let desired_yaw = if horizontal / distance < 0.0001 {
        yaw
    } else {
        (-offset[0]).atan2(offset[2]).to_degrees() as f32
    };
    let desired_pitch = (-offset[1]).atan2(horizontal).to_degrees() as f32;
    let yaw_delta = (desired_yaw - yaw + 180.0).rem_euclid(360.0) - 180.0;
    let direction = look_direction(
        yaw + yaw_delta.clamp(-70.0, 70.0),
        pitch + (desired_pitch - pitch).clamp(-55.0, 55.0),
    );
    let reach = range.min(distance + max[0] - min[0] + 1.0);
    let near = box_entry_distance(
        origin,
        direction,
        min.map(|v| v - 1.0),
        max.map(|v| v + 1.0),
        reach,
    )?;
    Some(add(origin, scale(direction, near)))
}

fn box_entry_distance(
    origin: [f64; 3],
    direction: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
    reach: f64,
) -> Option<f64> {
    let mut near: f64 = 0.0;
    let mut far = reach;
    for i in 0..3 {
        let lo = min[i] - origin[i];
        let hi = max[i] - origin[i];
        if direction[i].abs() < 1e-9 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
        } else {
            let a = lo / direction[i];
            let b = hi / direction[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return None;
            }
        }
    }
    Some(near)
}

fn fireball_shot_ready(world: World<'_>, mob: Entity<'_>, s: &State, target: i32) -> bool {
    let Some(view) = mob.view() else { return false };
    let origin = fire_origin(world, mob, s, view.position, view.yaw);
    ENTITIES.get().and_then(|entities| {
        entities.with_entity(world, target, |e| {
            e.body()
                .and_then(|body| {
                    fireball_entry(origin, body.min, body.max, view.head_yaw, view.pitch, 64.0)
                })
                .is_some_and(|entry| {
                    length(sub(entry, origin)) < 1e-9
                        || world
                            .raycast(origin, entry, Some(mob.id()))
                            .is_some_and(|(block, _)| block.is_none())
                })
        })
    }) == Some(true)
}

fn fire_origin(world: World<'_>, mob: Entity<'_>, s: &State, at: [f64; 3], yaw: f32) -> [f64; 3] {
    if let Some(origin) = crate::multipart::fire_origin(world, mob) {
        return origin;
    }
    let view = mob.view();
    let yaw = f64::from(view.map_or(yaw, |v| v.head_yaw)).to_radians();
    let pitch = if view.is_some_and(|v| !v.on_ground) {
        s.rider
            .and_then(|id| {
                ENTITIES
                    .get()?
                    .with_entity(world, id, |r| r.view().map(|v| v.pitch))?
            })
            .map(|p| p.clamp(-20.0, 20.0))
    } else {
        None
    }
    .unwrap_or_else(|| view.map_or(0.0, |v| v.pitch));
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let (right, up, forward) = (-0.06603 / 16.0, 59.45 / 16.0, 245.05 / 16.0);
    let pitched_up = up * cp - forward * sp;
    let pitched_forward = up * sp + forward * cp;
    add(
        at,
        [
            right * cy - pitched_forward * sy,
            pitched_up,
            right * sy + pitched_forward * cy,
        ],
    )
}
fn target_at(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<([f64; 3], f64)> {
    ENTITIES.get()?.with_entity(world, id, |e| {
        if !abilities::enemy(world, mob, e) {
            return None;
        }
        let (view, body) = (e.view()?, e.body()?);
        Some((view.position, body.max[0] - body.min[0]))
    })?
}
fn eligible(mob: Entity<'_>) -> bool {
    !crate::eggs::is_juvenile(mob)
        && !crate::stun::ignivorus_stunned(mob)
        && taming::order_name(mob) != "stay"
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
}

pub(crate) fn can_bind(mob: Entity<'_>) -> bool {
    mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
        && !State::load(mob).binding_blocked(now())
}

fn bite_only_prey(world: World<'_>, mob: Entity<'_>, target: i32) -> bool {
    MOB_AI
        .get()
        .and_then(|ai| ai.last_hurt_by(mob))
        .is_none_or(|(attacker, _)| attacker != target)
        && ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, target, |e| {
                crate::hunt::prey_type("ignivorus", e.type_id())
            })
        }) == Some(true)
}

/// Taming stun interrupts flight and active abilities and clears phase two.
pub(crate) fn interrupt_for_stun(world: World<'_>, mob: Entity<'_>) {
    let mut s = State::load(mob);
    let phase_two = s.phase_two;
    let ultimate_used = s.ultimate_used;
    goal(goal_phase::STOP, world, mob);
    s = State::load(mob);
    finish_rider(world, mob, &mut s);
    s.clear_wild_phase_for_taming();
    s.ultimate_used = ultimate_used;
    s.phase_ready = 0;
    s.phase_animation = None;
    s.locked_until = 0;
    s.flex_until = 0;
    s.bulldoze = false;
    s.skyfall_wait_landing = false;
    s.skyfall_idle_until = None;
    s.save(mob);
    crate::combat::air::stop(mob);
    if phase_two {
        tracked_sound(
            world,
            mob,
            mob.view().map_or([0.0; 3], |v| v.position),
            "phase2_exit",
            1.0,
            1.0,
            38,
        );
    }
}

pub(crate) fn reset_after_failed_taming(mob: Entity<'_>) {
    let mut s = State::load(mob);
    s.clear_wild_phase_for_taming();
    s.ultimate_used = false;
    s.ready = [0; 9];
    s.next_decision = 0;
    s.last = None;
    s.previous = None;
    s.save(mob);
    learning::clear(mob);
}

fn stun_motion(on_ground: bool) -> [f64; 3] {
    if on_ground {
        [0.0; 3]
    } else {
        [0.0, -0.42, 0.0]
    }
}

pub(crate) fn ground_for_stun(mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let delta = stun_motion(view.on_ground);
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: delta,
        ..Default::default()
    });
    if !view.on_ground {
        mob.move_by(delta);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: stun_motion(mob.view().is_some_and(|v| v.on_ground)),
            ..Default::default()
        });
    }
}

pub(crate) fn pauses_vocal(mob: Entity<'_>) -> bool {
    let s = State::load(mob);
    s.attack.is_some()
        || now() < s.locked_until
        || s.bulldoze
        || crate::stun::ignivorus_stunned(mob)
}

#[test]
fn released_taming_stun_descent() {
    assert_eq!(stun_motion(false), [0.0, -0.42, 0.0]);
    assert_eq!(stun_motion(true), [0.0; 3]);
}

pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if !eligible(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        return false;
    }
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or_else(|| s.follow_range(taming::is_tamed(mob)));
    if ai.target(mob).is_some_and(|id| {
        target_at(world, mob, id).is_none_or(|(at, _)| length(sub(at, view.position)) > range)
    }) {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let valid = |id| {
        target_at(world, mob, id).is_some_and(|(at, _)| length(sub(at, view.position)) <= range)
    };
    if let Some(id) = crate::senses::owner_target(world, mob, true, valid)
        .or_else(|| crate::senses::owner_attack(world, mob, valid))
    {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
        return false;
    }
    if let Some(threat) = crate::family::defend(world, mob) {
        if let Some(id) = threat.filter(|id| valid(*id)) {
            crate::senses::set_combat_target(ai, world, mob, Some(id));
        }
        return false;
    }
    if let Some((attacker, stamp)) = ai.last_hurt_by(mob)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if target_at(world, mob, attacker).is_some() {
            crate::senses::set_combat_target(ai, world, mob, Some(attacker));
        }
        s.save(mob);
    }
    false
}

/// GroundCombatBehaviour.selectAbility: base suitability and repetition penalties.
#[allow(clippy::too_many_arguments)]
fn choose(
    s: &State,
    gap: f64,
    speed: f64,
    facing: f64,
    grounded: bool,
    time: i64,
    shots: [bool; 2],
    weights: [f64; 2],
) -> Option<Attack> {
    let mut best = None;
    let mut high = f64::NEG_INFINITY;
    let mut consider = |attack: Attack, score: f64, valid: bool| {
        if !valid || score < 50.0 || s.ready[attack.index()] > time {
            return;
        }
        let score = (score
            - if s.last == Some(attack) {
                28.0
            } else if s.previous == Some(attack) {
                12.0
            } else {
                0.0
            })
            * match attack {
                Attack::Breath => weights[0],
                Attack::Fireball => weights[1],
                _ => 1.0,
            };
        if score > high {
            high = score;
            best = Some(attack);
        }
    };
    consider(
        Attack::Bite,
        66.0 + gap * 2.0 - if gap <= 2.5 { 12.0 } else { 0.0 },
        !s.phase_two && gap <= 6.0,
    );
    consider(
        Attack::Slam,
        82.0 + (2.5 - gap) * 6.0,
        grounded && !s.phase_two && gap <= 2.5,
    );
    consider(
        Attack::Stomp,
        48.0 + if gap <= 4.0 {
            30.0
        } else if (7.0..=18.0).contains(&gap) {
            16.0
        } else {
            0.0
        },
        grounded && s.phase_two && gap <= 18.0,
    );
    consider(
        Attack::Wing,
        50.0 + if gap <= 6.0 { 22.0 } else { 0.0 }
            + if (5.0..=20.0).contains(&gap) {
                10.0
            } else {
                0.0
            }
            + if facing < 0.75 { 12.0 } else { 0.0 },
        grounded && s.phase_two && gap <= 22.0,
    );
    consider(
        Attack::Fireball,
        54.0 + ((gap - 12.0) * 0.9).clamp(0.0, 24.0) + if speed < 0.22 { 10.0 } else { 0.0 },
        shots[1] && s.phase_two && (8.0..=48.0).contains(&gap),
    );
    consider(
        Attack::Leap,
        58.0 + ((gap - 24.0) * 1.3).clamp(0.0, 30.0),
        s.phase_two && (24.0..=56.0).contains(&gap),
    );
    consider(
        Attack::Breath,
        52.0 + if (10.0..=20.0).contains(&gap) {
            14.0
        } else {
            0.0
        } + if speed < 0.18 { 8.0 } else { 0.0 },
        shots[0] && s.can_start_ai_breath() && (10.0..=24.0).contains(&gap),
    );
    consider(
        Attack::Roar,
        52.0 + ((gap - 16.0) * 0.75).clamp(0.0, 20.0)
            + if speed < 0.25 { 10.0 } else { 0.0 }
            + facing * 8.0,
        (16.0..=48.0).contains(&gap) && facing >= 0.45,
    );
    best
}

fn sound(world: World<'_>, at: [f64; 3], clip: &str) {
    if let Some(effects) = EFFECTS.get() {
        let id = if cfg!(feature = "original-assets") {
            format!("saintsdragons:ignivorus_{clip}")
        } else {
            "minecraft:entity.ender_dragon.growl".into()
        };
        let (volume, pitch) = if clip == "flex" && cfg!(feature = "original-assets") {
            (
                2.0,
                0.95 + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 0.05,
            )
        } else {
            (1.0, 1.0)
        };
        effects.play_sound(world, at, &id, SOUND_NEUTRAL, volume, pitch);
    }
}
fn ability_sound(world: World<'_>, mob: Entity<'_>, at: [f64; 3], clip: &str) {
    if cfg!(feature = "original-assets") {
        crate::audio::moving(
            world,
            mob,
            &format!("saintsdragons:ignivorus_{clip}"),
            1.0,
            1.0,
        );
    } else {
        sound(world, at, clip);
    }
}

fn breath_pitch() -> f32 {
    0.92 + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 0.15
}

fn tracked_sound(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    clip: &str,
    volume: f32,
    pitch: f32,
    duration: u32,
) {
    if let Some(effects) = EFFECTS.get() {
        if cfg!(feature = "original-assets") {
            effects.start_entity_audio(
                world,
                mob.id(),
                &format!("saintsdragons:ignivorus_{clip}"),
                SOUND_NEUTRAL,
                volume,
                pitch,
                duration,
                false,
            );
        } else {
            effects.play_sound(
                world,
                at,
                "minecraft:entity.ender_dragon.growl",
                SOUND_NEUTRAL,
                volume,
                pitch,
            );
        }
    }
}

fn start_ability_sound(world: World<'_>, mob: Entity<'_>, at: [f64; 3], attack: Attack, cue: &str) {
    match attack {
        Attack::Roar | Attack::Fireball => {}
        Attack::Stomp => tracked_sound(world, mob, at, cue, 1.0, 1.0, 68),
        Attack::Wing => tracked_sound(world, mob, at, cue, 1.0, 1.0, 55),
        Attack::Leap => tracked_sound(world, mob, at, cue, 1.0, 1.0, 58),
        Attack::Breath => {
            let pitch = breath_pitch();
            tracked_sound(world, mob, at, cue, 2.0, pitch, 1200);
            dovahkiin_sound(world, mob, at, "yol", pitch);
        }
        _ => ability_sound(world, mob, at, cue),
    }
}

fn slam_rings(radius: f64) -> [(i32, i32, u32, u32); 3] {
    let outer = radius.ceil() as i32;
    let middle = outer * 2 / 3;
    let inner = outer / 3;
    [
        (inner, (f64::from(inner) * 1.5) as i32, 10, 30),
        (
            (f64::from(middle) * 0.6) as i32,
            (f64::from(middle) * 1.2) as i32,
            15,
            40,
        ),
        ((f64::from(outer) * 0.8) as i32, outer, 20, 50),
    ]
}

fn slam_terrain(world: World<'_>, at: [f64; 3], radius: f64) {
    let rings = slam_rings(radius);
    terrain(
        world,
        at,
        rings.map(|(lo, hi, blocks, _)| (lo, hi, blocks)),
        rings.map(|(lo, hi, _, bursts)| (lo, hi, bursts)),
        false,
    );
}

const STOMP_BLOCK_RINGS: [(i32, i32, u32); 3] = [(12, 16, 20), (8, 11, 15), (4, 7, 10)];
const STOMP_PARTICLE_RINGS: [(i32, i32, u32); 3] = [(4, 8, 30), (8, 12, 50), (12, 18, 70)];

fn terrain(
    world: World<'_>,
    at: [f64; 3],
    block_rings: [(i32, i32, u32); 3],
    particle_rings: [(i32, i32, u32); 3],
    stomp: bool,
) {
    use moddedmc_api::{Pos, effects::ParticleOption};
    let (Some(content), Some(effects)) = (crate::CONTENT.get(), EFFECTS.get()) else {
        return;
    };
    let Some(dirt) = content.state("minecraft:dirt") else {
        return;
    };
    let bedrock = content.state("minecraft:bedrock");
    let random = || crate::ai::random(1 << 24) as f64 / (1 << 24) as f64;
    let min_y = moddedmc_api::worldgen_lookup::require()
        .ok()
        .and_then(|lookup| lookup.height_bounds(world))
        .map_or(-64, |bounds| bounds.0);
    let center = crate::flight::cell(at);
    let ground = |x, z| {
        for y in (min_y + 1..=center.y).rev() {
            let pos = Pos { x, y, z };
            let mut states = [moddedmc_api::content::UNLOADED_STATE];
            if !world.read(&[pos], &mut states)
                || states[0] == moddedmc_api::content::UNLOADED_STATE
            {
                return None;
            }
            if world.block_solid(pos) == Some(true)
                && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
            {
                return Some((pos, states[0]));
            }
        }
        None
    };
    let offset = |lo, hi| {
        let angle = random() * std::f64::consts::TAU;
        let distance = f64::from(lo) + random() * f64::from(hi - lo);
        [angle.cos() * distance, angle.sin() * distance]
    };
    for (lo, hi, blocks) in block_rings {
        for _ in 0..blocks {
            let [x, z] = offset(lo, hi);
            if let Some((pos, state)) =
                ground(center.x + x.round() as i32, center.z + z.round() as i32)
                && Some(state) != bedrock
            {
                crate::combat_volitans::timed_slam_debris(
                    world,
                    state,
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ],
                    [
                        0.0,
                        if stomp {
                            0.5 + random() * 0.7
                        } else {
                            0.4 + random() * 0.6
                        },
                        0.0,
                    ],
                    if stomp { 200 } else { 48 },
                );
            }
        }
    }
    for (lo, hi, bursts) in particle_rings {
        for _ in 0..bursts {
            let [x, z] = offset(lo, hi);
            let (x, z) = (at[0] + x, at[2] + z);
            if let Some((pos, _)) = ground(x as i32, z as i32) {
                for _ in 0..if stomp { 6 } else { 5 } {
                    effects.particles_with_options(
                        world,
                        "minecraft:block",
                        [x, f64::from(pos.y) + 1.02, z],
                        [
                            (random() - 0.5) * if stomp { 0.9 } else { 0.8 },
                            if stomp {
                                0.25 + random() * 0.85
                            } else {
                                0.2 + random() * 0.7
                            },
                            (random() - 0.5) * if stomp { 0.9 } else { 0.8 },
                        ],
                        1.0,
                        0,
                        ParticleOption::Block(dirt),
                        None,
                    );
                }
            }
        }
    }
}
fn dovahkiin_sound(world: World<'_>, mob: Entity<'_>, at: [f64; 3], clip: &str, pitch: f32) {
    if cfg!(feature = "original-assets")
        && crate::dragon_config::extra_bool("ignivorus", "dovahkiin_ignivorus", false)
    {
        tracked_sound(world, mob, at, clip, 2.0, pitch, 1200);
    }
}
fn particles(world: World<'_>, at: [f64; 3], radius: f64, kind: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.particles(world, kind, at, [radius, 0.5, radius], 0.03, 12);
    }
}
#[derive(Clone, Copy)]
struct Hit {
    damage: f32,
    fire: u32,
    push: f64,
    lift: f64,
    melee: bool,
    learn: bool,
}
fn strike(world: World<'_>, mob: Entity<'_>, id: i32, center: [f64; 3], hit: Hit) -> bool {
    strike_with_direction(world, mob, id, center, hit, None)
}

fn strike_with_direction(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    center: [f64; 3],
    hit: Hit,
    direction: Option<[f64; 3]>,
) -> bool {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    entities
        .with_entity(world, id, |e| {
            if !abilities::enemy(world, mob, e) || (hit.melee && e.is_attackable() != Some(true)) {
                return false;
            }
            if !hit.melee
                && hit.fire > 0
                && crate::TAGS.get().is_some_and(|tags| {
                    let kind = mobs.kind(e).unwrap_or_else(|| e.type_id());
                    tags.contains("entity_type", "saintsdragons:immune_to/fire", kind)
                })
            {
                return false;
            }
            let Some(view) = e.view() else {
                return false;
            };
            let amount = hit.damage
                * if hit.melee {
                    crate::hunger::melee_multiplier(mob)
                } else {
                    1.0
                };
            let damaged = ai.attack(world, mob, id, amount);
            if hit.learn
                && let Some(uuid) = mobs.uuid(e)
            {
                learning::contact(mob, uuid, damaged);
            }
            if hit.fire > 0 {
                mobs.set_on_fire(e, hit.fire);
            }
            let dir = direction.unwrap_or_else(|| unit(sub(view.position, center)));
            e.change(&EntityChange {
                mask: SET_MOTION,
                motion: add(
                    e.view().map_or(view.motion, |v| v.motion),
                    [dir[0] * hit.push, hit.lift, dir[2] * hit.push],
                ),
                ..Default::default()
            });
            true
        })
        .unwrap_or(false)
}
fn radial_melee_targets(
    world: World<'_>,
    mob: Entity<'_>,
    center: [f64; 3],
    radius: f64,
    side: Option<(f32, bool)>,
) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for id in entities.entities_in(
        world,
        sub(center, [radius; 3]),
        add(center, [radius; 3]),
        mob.id(),
    ) {
        if let Some(Some(distance)) = entities.with_entity(world, id, |e| {
            if !abilities::enemy(world, mob, e) || e.is_attackable() != Some(true) {
                return None;
            }
            let body = e.body()?;
            let delta = sub(scale(add(body.min, body.max), 0.5), center);
            let distance = length(delta);
            if distance > radius {
                return None;
            }
            if let Some((yaw, right)) = side {
                let look = forward(yaw);
                let angle = (delta[2].atan2(delta[0]) - look[2].atan2(look[0])
                    + std::f64::consts::PI)
                    .rem_euclid(std::f64::consts::TAU)
                    - std::f64::consts::PI;
                if !wing_angle_matches(angle, right) {
                    return None;
                }
            }
            Some(distance)
        }) {
            targets.push((id, distance));
        }
    }
    targets.sort_by(|a, b| a.1.total_cmp(&b.1));
    targets.into_iter().map(|(id, _)| id).collect()
}

fn wing_angle_matches(angle: f64, right: bool) -> bool {
    if right {
        (-2.356..=2.356).contains(&angle)
    } else {
        angle >= -0.785 || angle <= 2.356
    }
}

// IgnivorusWingSwipeAbility.java:59-65 and IgnivorusStompAbility.java:70-76
// both consume the same shouldUseRightWingSwipe/toggleWingSwipeSide selector.
fn next_swipe_side(s: &mut State) -> bool {
    let right = !s.wing_next_left;
    s.wing_next_left = !s.wing_next_left;
    right
}

fn start_wing(s: &mut State, tick: i64) {
    s.wing_right = next_swipe_side(s);
    s.locked_until = tick + 25;
    s.phase_animation = None;
}

fn start_stomp(s: &mut State) {
    s.right = next_swipe_side(s);
}

pub fn clip(mob: Entity<'_>) -> Option<&'static str> {
    let s = State::load(mob);
    if now() < s.leap.recovery_until || (s.attack == Some(Attack::Leap) && s.leap.impact) {
        return Some("leap_impact");
    }
    if now() < s.flex_until {
        return Some("flex");
    }
    if now() < s.locked_until
        && let Some(enter) = s.phase_animation
    {
        return Some(if enter { "phase2_enter" } else { "phase2_exit" });
    }
    if s.attack == Some(Attack::Fireball) {
        return fireball_animation(&s);
    }
    s.attack.map(|a| match a {
        Attack::Breath if s.age < 9 => "fire_breath_start",
        Attack::Skyfall => skyfall::animation(&s),
        Attack::Wing if !s.wing_right => "wing_swipe_left",
        Attack::Stomp if !s.right => "stomp_left",
        _ => a.clip(),
    })
}

// IgnivorusFireballAbility displays the charge only from tick three.
// The shot keeps the charge level captured at release.
fn fireball_animation(s: &State) -> Option<&'static str> {
    if s.releasing {
        Some(match charge_multiplier(s.charge) {
            2.0 => "fireball_level3_shoot",
            1.5 => "fireball_level2_shoot",
            _ => "fireball_level1_shoot",
        })
    } else {
        match s.age.min(s.charge) {
            0..=2 => None,
            3..=24 => Some("fireball_level1_charge"),
            25..=49 => Some("fireball_level2_charge"),
            _ => Some("fireball_level3_charge"),
        }
    }
}

fn fireball_collision_clip(mob: Entity<'_>, view: EntityView, s: &State) -> Option<&'static str> {
    let clip = fireball_animation(s)?;
    let airborne = air::active(mob)
        || crate::flight::active(mob.id())
        || crate::rider_flight::airborne(mob.id(), tick_count());
    Some(fireball_hitbox_variant(
        clip,
        !s.phase_two && view.on_ground && !airborne,
    ))
}

fn fireball_hitbox_variant(clip: &'static str, grounded: bool) -> &'static str {
    if !grounded {
        return clip;
    }
    match clip {
        "fireball_level1_charge" => "fireball_level1_charge_ground",
        "fireball_level2_charge" => "fireball_level2_charge_ground",
        "fireball_level3_charge" => "fireball_level3_charge_ground",
        "fireball_level1_shoot" => "fireball_level1_shoots_ground",
        "fireball_level2_shoot" => "fireball_level2_shoots_ground",
        "fireball_level3_shoot" => "fireball_level3_shoots_ground",
        _ => clip,
    }
}

fn trigger_fireball_pose(world: World<'_>, mob: Entity<'_>, view: EntityView, s: &State) {
    if let Some(clip) = fireball_collision_clip(mob, view, s) {
        crate::multipart::trigger(world, mob, clip);
    }
}

#[test]
fn fireball_hitbox_variant_preserves_the_stage_and_released_suffix() {
    assert_eq!(
        fireball_hitbox_variant("fireball_level2_charge", true),
        "fireball_level2_charge_ground"
    );
    assert_eq!(
        fireball_hitbox_variant("fireball_level2_shoot", true),
        "fireball_level2_shoots_ground"
    );
    assert_eq!(
        fireball_hitbox_variant("fireball_level2_shoot", false),
        "fireball_level2_shoot"
    );
}

/// IgnivorusCollisionState.selectBase, independent of the current action.
/// Collision pose uses the actual flight controllers, including a takeoff
/// before ground contact is lost. A jump or unsupported fall is not flight.
#[derive(Clone, Copy)]
pub(crate) struct CollisionFlight {
    pub(crate) aerial: bool,
    pub(crate) takeoff: bool,
    pub(crate) landing: bool,
}

pub(crate) fn collision_flight(mob: Entity<'_>) -> CollisionFlight {
    let id = mob.id();
    let tick = tick_count();
    let (combat_air, combat_takeoff, combat_landing) = air::collision_phase(mob);
    let autonomous = crate::flight::landing(id);
    let rider = crate::rider_flight::visual_clip(id, tick);
    CollisionFlight {
        aerial: combat_air
            || autonomous.is_some()
            || crate::senses::rescue_active(id)
            || crate::rider_flight::airborne(id, tick),
        takeoff: combat_takeoff
            || crate::flight::autonomous_takeoff(id)
            || rider == Some("takeoff"),
        landing: combat_landing || autonomous == Some(true) || rider == Some("landing"),
    }
}

pub(crate) fn collision_clips(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    wet: bool,
    selected: &'static str,
    rider_moving: Option<(bool, bool)>,
    flight: CollisionFlight,
) -> (&'static str, Option<&'static str>, bool) {
    let s = State::load(mob);
    let action = if s.attack == Some(Attack::Fireball) {
        fireball_collision_clip(mob, view, &s)
    } else {
        clip(mob).filter(|&clip| {
            clip != "leap_impact"
                && !clip.starts_with("skyfall")
                && s.attack.and_then(|attack| attack.startup_hitbox_clip(&s)) != Some(clip)
        })
    };
    let speed = view.motion[0].hypot(view.motion[2]);
    let (moving, running) = rider_moving.unwrap_or((speed > 0.035, s.accelerate || speed > 0.32));
    let base = if crate::stun::goal(goal_phase::CAN_START, world, mob) {
        "stunned"
    } else if s.skyfall_idle_until.is_some()
        || (s.attack == Some(Attack::Skyfall) && view.on_ground)
    {
        "idle"
    } else if crate::roost::sleep_clip(mob.id()) == Some("sleep") {
        "sleep"
    } else if taming::order_name(mob) == "stay" && view.on_ground {
        "sit"
    } else if matches!(
        selected,
        "sleep" | "sit" | "stunned" | "investigating" | "die"
    ) {
        selected
    } else if s.attack == Some(Attack::Leap) {
        "ignivorus_leap"
    } else if flight.takeoff {
        if s.phase_two {
            "phase2_takeoff"
        } else {
            "take_off"
        }
    } else if flight.aerial && !wet {
        // The released collision selector maps the visual LANDING state to
        // ordinary glide (or flap during climb), never the render-only blend.
        if flight.landing {
            if view.motion[1] > 0.08 {
                "flap"
            } else {
                "glide"
            }
        } else if speed > 1.6 && view.motion[1] >= -0.15 {
            "sprint_flap"
        } else if view.motion[1] > 0.1 {
            "flap"
        } else if speed < 0.13 {
            "fly_idle"
        } else {
            "glide"
        }
    } else if wet {
        "swim"
    } else if s.bulldoze {
        if moving {
            "bulldozing"
        } else {
            "bulldozer_idle"
        }
    } else {
        match (s.phase_two, moving, running) {
            (true, true, true) => "phase2_run",
            (true, true, false) => "phase2_walk",
            (true, false, _) => "phase2_idle",
            (false, true, true) => "run",
            (false, true, false) => "walk",
            _ => "idle",
        }
    };
    (
        base,
        action
            .or_else(|| movement_trigger(selected))
            .filter(|_| !matches!(base, "stunned" | "die")),
        s.phase_two,
    )
}
fn movement_trigger(selected: &'static str) -> Option<&'static str> {
    matches!(selected, "sit_down" | "sit_up" | "drinking").then_some(selected)
}

#[test]
fn melee_hitbox_triggers_use_the_committed_side() {
    let state = State::default();
    assert_eq!(
        Attack::Wing.startup_hitbox_clip(&state),
        Some("wing_swipe_left")
    );
    assert_eq!(
        Attack::Stomp.startup_hitbox_clip(&state),
        Some("stomp_left")
    );
    assert_eq!(Attack::Bite.startup_hitbox_clip(&state), Some("bite"));
    assert_eq!(Attack::Leap.startup_hitbox_clip(&state), None);
    assert_eq!(Attack::Fireball.startup_hitbox_clip(&state), None);
}

#[test]
fn drinking_triggers_and_releases_collision_animation() {
    assert_eq!(movement_trigger("drinking"), Some("drinking"));
    assert_eq!(movement_trigger("idle"), None);
}

pub(crate) fn fire_immune(damage_type: &str) -> bool {
    matches!(
        damage_type,
        "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava" | "minecraft:hot_floor"
    )
}

pub fn immune(mob: Entity<'_>, damage_type: &str) -> bool {
    fire_immune(damage_type)
        || (!crate::combat::damage_tag(damage_type, "minecraft:bypasses_invulnerability")
            && State::load(mob).attack == Some(Attack::Skyfall))
}

pub(crate) fn phase_two(mob: Entity<'_>) -> bool {
    State::load(mob).phase_two
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let target = ai
        .target(mob)
        .and_then(|id| target_at(world, mob, id).map(|at| (id, at)));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            return eligible(mob)
                && (target.is_some()
                    || s.attack == Some(Attack::Skyfall)
                    || s.skyfall_wait_landing
                    || s.skyfall_idle_until.is_some());
        }
        goal_phase::STOP => {
            air::reset(mob);
            if s.rider.is_some() {
                return false;
            }
            if s.attack == Some(Attack::Skyfall) {
                skyfall::interrupt(world, mob, &mut s);
            }
            leap::cancel(mob, &mut s);
            s.skyfall_transition = false;
            s.skyfall_wait_landing = false;
            s.skyfall_idle_until = None;
            if s.attack == Some(Attack::Breath) {
                finish_ai_breath(world, mob, &mut s, learning::Outcome::Cancelled);
            } else {
                s.attack = None;
                learning::finish(mob, learning::Outcome::Cancelled);
            }
            if !eligible(mob) {
                learning::clear(mob);
            } else {
                learning::observe(mob, None, !view.on_ground);
            }
            if !eligible(mob) || taming::is_tamed(mob) {
                s.phase_two = false;
                s.ultimate_used = false;
                s.wild_phase_target = None;
            }
            s.save(mob);
            ai.stop(mob);
        }
        goal_phase::TICK => {
            if s.attack == Some(Attack::Leap) {
                s.age += 1;
                if leap::tick(world, mob, &mut s, view) {
                    s.attack = None;
                    s.ready[Attack::Leap.index()] = now() + 140;
                }
                s.save(mob);
                return false;
            }
            if now() < s.leap.recovery_until {
                ai.stop(mob);
                return false;
            }
            if skyfall::advance_transition(world, mob, &mut s, view) {
                s.save(mob);
                return false;
            }
            let observation = target
                .and_then(|(id, _)| {
                    ENTITIES
                        .get()?
                        .with_entity(world, id, learning::Observation::from_entity)
                        .flatten()
                })
                .filter(|o| {
                    world
                        .raycast(
                            add(view.position, [0.0, 3.0, 0.0]),
                            o.center,
                            Some(mob.id()),
                        )
                        .is_some_and(|(block, _)| block.is_none())
                });
            let expectation = learning::observe(mob, observation, !view.on_ground);
            if s.attack == Some(Attack::Breath)
                && let Some(outcome) =
                    ai_breath_outcome(world, mob, &mut s, view, target, observation.is_some())
            {
                finish_ai_breath(world, mob, &mut s, outcome);
                s.save(mob);
                return false;
            }
            let air_tick = target.map_or(air::Tick::Ground, |(id, (at, width))| {
                if s.attack.is_some() && s.target != id {
                    air::Tick::Ground
                } else {
                    air::tick(
                        world,
                        mob,
                        view,
                        &mut s,
                        id,
                        at,
                        width,
                        observation.is_some(),
                        expectation,
                    )
                }
            });
            if slam_interrupted(s.attack, || {
                air::active(mob) || crate::flight::released_active(mob.id())
            }) {
                s.attack = None;
                s.finish_ai_cooldown(Attack::Slam, now());
                s.save(mob);
                return false;
            }
            if matches!(air_tick, air::Tick::Moved) {
                s.save(mob);
                return false;
            }
            if let Some(attack) = s.attack {
                if attack == Attack::Fireball
                    && !advance_ai_fireball(world, mob, &mut s, view, target, observation.is_some())
                {
                    s.attack = None;
                    s.finish_ai_cooldown(attack, now());
                    s.save(mob);
                    return false;
                }
                if matches!(air_tick, air::Tick::Ground) {
                    ai.stop(mob);
                }
                if attack == Attack::Skyfall {
                    skyfall::freeze(mob, s.skyfall_air);
                }
                if attack != Attack::Fireball {
                    s.age += 1;
                }
                tick_attack(world, mob, &mut s, attack, view.position, view.yaw);
                if s.age >= attack.duration(s.charge) && (attack != Attack::Fireball || s.releasing)
                {
                    if attack == Attack::Breath {
                        finish_ai_breath(world, mob, &mut s, learning::Outcome::Completed);
                    } else if attack == Attack::Fireball {
                        learning::finish(mob, learning::Outcome::Cancelled);
                    }
                    if attack != Attack::Breath {
                        if attack == Attack::Skyfall {
                            skyfall::finish_ai(mob, &mut s);
                        }
                        s.attack = None;
                        s.finish_ai_cooldown(attack, now());
                    }
                    s.hit.clear();
                }
                s.save(mob);
                return false;
            }
            let Some((id, (at, width))) = target else {
                return false;
            };
            let prey = bite_only_prey(world, mob, id);
            let delta = sub(at, view.position);
            let own_width = mob.body().map_or(2.5, |b| b.max[0] - b.min[0]);
            let gap = (length(delta) - (own_width + width) * 0.5).max(0.0);
            ai.look_at(mob, at);
            let yaw = delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0;
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW,
                yaw,
                body_yaw: yaw,
                ..Default::default()
            });
            let breath_ready = !prey
                && observation.is_some()
                && now() >= s.air_major_ready
                && s.can_start_ai_breath()
                && s.ready[Attack::Breath.index()] <= now();
            let fireball_ready = !prey
                && observation.is_some()
                && now() >= s.air_major_ready
                && s.phase_two
                && s.ready[Attack::Fireball.index()] <= now()
                && fireball_shot_ready(world, mob, &s, id);
            let stop_gap = if breath_ready || fireball_ready {
                22.0 + if breath_ready {
                    expectation.spacing() * 0.75
                } else {
                    0.0
                }
            } else {
                6.0
            };
            let (anchor, anchor_width) = crate::swim_route::ground_anchor(world, id, at, width);
            let movement_gap =
                (length(sub(anchor, view.position)) - (own_width + anchor_width) * 0.5).max(0.0);
            if movement_gap > stop_gap || observation.is_none() {
                if now() % 5 == 0 || !ai.navigating(mob) {
                    ai.walk_to(mob, anchor, 1.75);
                }
            } else {
                ai.stop(mob);
            }
            if now() < s.next_decision || now() < s.air_cadence_ready {
                if breath_ready {
                    breath_shot_ready(world, mob, &mut s, id);
                    s.save(mob);
                }
                return false;
            }
            s.next_decision = now() + 8;
            let speed = ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, id, |t| t.view().map(|v| length(v.motion))))
                .flatten()
                .unwrap_or(0.0);
            let ultimate = !prey && now() >= s.air_major_ready && skyfall::wild_ready(mob, &s);
            let breath_shot = breath_ready && breath_shot_ready(world, mob, &mut s, id);
            if let Some(attack) = if ultimate {
                Some(Attack::Skyfall)
            } else if prey {
                (observation.is_some() && gap <= 6.0 && s.ready[Attack::Bite.index()] <= now())
                    .then_some(Attack::Bite)
            } else {
                observation.and_then(|_| {
                    choose(
                        &s,
                        gap,
                        speed,
                        1.0,
                        abilities::grounded_for_action(world, mob, false),
                        now(),
                        [
                            breath_shot
                                && gap >= 10.0 + expectation.spacing()
                                && crate::ai::random(100) < 65,
                            fireball_ready,
                        ],
                        [
                            expectation.weight(),
                            learning::projectile_expectation(mob, !view.on_ground).weight(),
                        ],
                    )
                    .filter(|a| {
                        *a != Attack::Leap
                            || (!taming::is_tamed(mob)
                                && view.on_ground
                                && !s.bulldoze
                                && now() >= s.locked_until
                                && now() >= s.leap.recovery_until
                                && leap::horizontal_direction(delta).is_some())
                    })
                })
            } {
                begin_ai_attack(
                    world,
                    mob,
                    &mut s,
                    attack,
                    id,
                    view,
                    gap,
                    speed,
                    expectation,
                    false,
                );
                ai.stop(mob);
            }
            s.save(mob);
        }
        _ => {}
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn begin_ai_attack(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    attack: Attack,
    id: i32,
    view: moddedmc_api::entities::EntityView,
    gap: f64,
    speed: f64,
    expectation: learning::Expectation,
    aerial: bool,
) {
    s.previous = s.last;
    s.last = Some(attack);
    s.air_attack = None;
    s.record_ground_melee(attack, now());
    s.attack = Some(attack);
    s.target = id;
    s.age = 0;
    s.hit.clear();
    if attack == Attack::Leap {
        let direction = target_at(world, mob, id)
            .and_then(|(at, _)| leap::horizontal_direction(sub(at, view.position)))
            .unwrap_or_else(|| forward(view.yaw));
        let yaw = direction[2].atan2(direction[0]).to_degrees() as f32 - 90.0;
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | moddedmc_api::entities::SET_HEAD_YAW | SET_MOTION,
            yaw,
            body_yaw: yaw,
            head_yaw: yaw,
            motion: [0.0; 3],
            ..Default::default()
        });
        leap::start(s, direction);
    }
    if attack == Attack::Breath {
        let ready_aim = s
            .breath_visual_direction
            .filter(|_| s.breath_aim_target == Some(id) && s.breath_visual_tick == now());
        s.reset_breath_trial();
        s.breath_aim_target = Some(id);
        s.breath_visual_direction = ready_aim;
        if let Some((target, _)) = target_at(world, mob, id) {
            let delta = sub(target, view.position);
            let direction = unit([delta[0], 0.0, delta[2]]);
            s.breath_learned_offset = scale(
                [-direction[2], 0.0, direction[0]],
                expectation.air_side() * 0.5,
            );
        }
        crate::multipart::trigger(world, mob, "fire_breath_start");
        learning::begin(mob, view.position, !view.on_ground);
    } else if attack == Attack::Fireball {
        learning::begin_projectile(mob, view.position, !view.on_ground);
        s.releasing = false;
        s.fireball_alignment_ticks = 0;
        s.fireball_aligned_ticks = 0;
        s.fireball_needs_alignment = false;
        s.fireball_lost_ticks = 0;
        s.fireball_air = !view.on_ground;
        s.fireball_direction = None;
    } else if matches!(attack, Attack::Slam | Attack::Stomp) {
        s.locked_until = now() + 29;
        s.phase_animation = None;
    }
    if attack == Attack::Wing {
        start_wing(s, now());
    } else if attack == Attack::Stomp {
        start_stomp(s);
    }
    if let Some(clip) = attack.startup_hitbox_clip(s) {
        crate::multipart::trigger(world, mob, clip);
    }
    s.charge = if gap >= 30.0 && speed < 0.22 {
        50
    } else if gap >= 18.0 {
        25
    } else {
        3
    };
    if attack == Attack::Fireball && s.fireball_air {
        s.charge = 25 + crate::ai::random(21) as i32;
    }
    if attack == Attack::Skyfall {
        skyfall::begin(world, mob, s, view, aerial);
    }
    let cue = match attack {
        Attack::Breath => "fire_breath_start",
        Attack::Fireball => "level1_charge",
        Attack::Wing => "wing_swipe",
        Attack::Stomp => "stomp",
        _ => attack.clip(),
    };
    if attack != Attack::Skyfall {
        start_ability_sound(world, mob, view.position, attack, cue);
    }
    if attack == Attack::Roar {
        s.roar_cosmetic = !view.on_ground;
    }
    if attack == Attack::Roar
        && let Some(effects) = EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 30.0, 1.8, 0, 0.025);
    }
}

// IgnivorusBiteAbility.tickUsing falls back to the current living target
// when the mounted sweep finds no valid enemies.
fn bite_targets(
    mounted: bool,
    ai_target: Option<i32>,
    sweep: impl FnOnce() -> Vec<i32>,
) -> Vec<i32> {
    if mounted {
        let targets = sweep();
        if !targets.is_empty() {
            return targets;
        }
    }
    ai_target.into_iter().collect()
}

// IgnivorusBiteAbility.java:99-100,112-115: flight state, rather than
// ground contact, determines the bite impulse and additional reach.
fn bite_profile(rider_flight: Option<bool>, autonomous_flight: bool) -> (f64, f64, f64) {
    if rider_flight.unwrap_or(autonomous_flight) {
        (8.0, 0.4, 0.2)
    } else {
        (6.0, 0.25, 0.08)
    }
}

// IgnivorusBodySlamAbility.java:86-90: interrupt on flight, not loss of ground contact.
fn slam_interrupted(attack: Option<Attack>, flying: impl FnOnce() -> bool) -> bool {
    attack == Some(Attack::Slam) && flying()
}

fn tick_attack(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    a: Attack,
    at: [f64; 3],
    yaw: f32,
) {
    let age = s.age;
    let f = forward(yaw);
    let melee = |damage, fire, push, lift| Hit {
        damage,
        fire,
        push,
        lift,
        melee: true,
        learn: false,
    };
    match a {
        Attack::Bite if age == 6 => {
            let Some(view) = mob.view() else { return };
            let (range, push, lift) = bite_profile(
                s.rider
                    .map(|_| crate::rider_flight::airborne(mob.id(), tick_count())),
                air::active(mob) || crate::flight::active(mob.id()),
            );
            let direction = look_direction(view.yaw, view.pitch);
            let hit = melee(
                crate::dragon_config::damage("ignivorus", "bite", 50.0) + 5.0,
                60,
                push,
                lift,
            );
            let ai_target = MOB_AI
                .get()
                .and_then(|ai| ai.target(mob))
                .or_else(|| (s.rider.is_none() && s.target >= 0).then_some(s.target));
            let sweep = mob.body().map(|body| {
                let body_forward = forward(view.body_yaw);
                let origin = add(
                    add(at, [0.0, (body.max[1] - body.min[1]) * 0.52, 0.0]),
                    scale(body_forward, (body.max[0] - body.min[0]) * 0.35 + 5.0),
                );
                let end = add(origin, scale(body_forward, range));
                let min = std::array::from_fn(|i| origin[i].min(end[i]) - range);
                let max = std::array::from_fn(|i| origin[i].max(end[i]) + range);
                crate::debug::ability_box(world, mob, min, max, 0xFF6A22);
                (origin, min, max)
            });
            let targets = bite_targets(s.rider.is_some(), ai_target, || {
                if let (Some((origin, min, max)), Some(entities)) = (sweep, ENTITIES.get()) {
                    // The release visits targets nearest the attack origin first,
                    // measuring to the closest point of each target's bounding box.
                    let mut targets = Vec::new();
                    for id in entities.entities_in(world, min, max, mob.id()) {
                        if let Some(Some(distance)) = entities.with_entity(world, id, |e| {
                            if !abilities::enemy(world, mob, e) || e.is_attackable() != Some(true) {
                                return None;
                            }
                            let b = e.body()?;
                            Some(
                                (0..3)
                                    .map(|i| {
                                        let d = (b.min[i] - origin[i])
                                            .max(origin[i] - b.max[i])
                                            .max(0.0);
                                        d * d
                                    })
                                    .sum::<f64>(),
                            )
                        }) {
                            targets.push((id, distance));
                        }
                    }
                    targets.sort_by(|a, b| a.1.total_cmp(&b.1));
                    return targets.into_iter().map(|(id, _)| id).collect();
                }
                Vec::new()
            });
            for id in targets {
                strike_with_direction(world, mob, id, at, hit, Some(direction));
            }
        }
        Attack::Slam if age == 15 => {
            let (Some(body), Some(entities)) = (mob.body(), ENTITIES.get()) else {
                return;
            };
            let width = body.max[0] - body.min[0];
            let height = body.max[1] - body.min[1];
            let inflate = [
                width.max(1.5) * 1.75,
                (height * 1.75).max(1.5),
                width.max(1.5) * 1.75,
            ];
            let min = sub(body.min, inflate);
            let max = add(body.max, inflate);
            let hit = melee(
                crate::dragon_config::damage("ignivorus", "body_slam", 40.0),
                0,
                1.1 + width * 0.15,
                0.6,
            );
            for id in entities.entities_in(world, min, max, mob.id()) {
                let direction = entities
                    .with_entity(world, id, |e| {
                        e.view().map(|v| {
                            let delta = sub(v.position, at);
                            if length(delta) < 0.01 {
                                [0.0, 0.0, 1.0]
                            } else {
                                unit(delta)
                            }
                        })
                    })
                    .flatten();
                strike_with_direction(world, mob, id, at, hit, direction);
            }
            slam_terrain(world, at, inflate[0]);
        }
        Attack::Stomp if age == 20 => {
            for id in radial_melee_targets(world, mob, at, 18.0, None) {
                strike(
                    world,
                    mob,
                    id,
                    at,
                    melee(
                        crate::dragon_config::damage("ignivorus", "stomp", 18.0),
                        0,
                        0.0,
                        0.75,
                    ),
                );
            }
            terrain(world, at, STOMP_BLOCK_RINGS, STOMP_PARTICLE_RINGS, true);
        }
        Attack::Wing if age == 12 => {
            let height = mob.body().map_or(0.0, |b| b.max[1] - b.min[1]);
            let center = add(at, [0.0, height * 0.5, 0.0]);
            for id in radial_melee_targets(world, mob, center, 22.0, Some((yaw, s.wing_right))) {
                strike(
                    world,
                    mob,
                    id,
                    at,
                    melee(
                        crate::dragon_config::damage("ignivorus", "wing_swipe", 15.0),
                        0,
                        4.0,
                        0.5,
                    ),
                );
            }
        }
        Attack::Breath if (9..249).contains(&age) => {
            if age == 9 {
                crate::multipart::trigger(world, mob, "fire_breathing");
            }
            if age == 9 {
                dovahkiin_sound(world, mob, at, "toor_shul", 1.0);
            }
            if age == 9 && s.rider.is_none() {
                learning::release(mob);
            }
            if !s.drain_breath() {
                return;
            }
            let origin = fire_origin(world, mob, s, at, yaw);
            let tracked = s.rider.is_none() && s.breath_visual_tick == now();
            let direction = if tracked {
                s.breath_visual_direction
            } else {
                breath_direction(world, mob, s, origin)
            };
            s.breath_visual_direction = None;
            s.breath_visual_tick = now();
            if let Some(dir) = direction {
                let origin = if !tracked && s.rider.is_none() && s.breath_aim_target.is_some() {
                    fire_origin(world, mob, s, at, yaw)
                } else {
                    origin
                };
                let token = if s.rider.is_none() {
                    learning::token(mob)
                } else {
                    0
                };
                breath::emit(world, mob, origin, dir, token, age >= 129);
                s.breath_firing_ticks += 1;
                if !s.breath_opening_emitted {
                    s.breath_opening_emitted = true;
                    particles(world, origin, 0.5, "minecraft:flame");
                }
                // Particle fallback for the stock client; collision is advanced
                // independently by the traveling sections in ambient().
                let mut end = origin;
                for step in 1..=96 {
                    let p = add(origin, scale(dir, f64::from(step)));
                    if world
                        .collision_shape(crate::flight::cell(p))
                        .is_none_or(|shape| !shape.is_empty())
                    {
                        break;
                    }
                    end = p;
                    if age % 5 == 0 {
                        particles(world, p, 0.5, "minecraft:flame");
                    }
                }
                if age % 5 == 0 {
                    crate::vfx::breath(world, origin, end, crate::vfx::Element::Fire, 1.0);
                }
                s.breath_visual_direction = Some(unit(dir));
            }
        }
        Attack::Roar if age == 4 => {
            let pitch = 0.94 + crate::ai::random(1 << 24) as f32 / (1 << 24) as f32 * 0.12;
            tracked_sound(world, mob, at, "roar", 1.8, pitch, 89);
        }
        Attack::Roar if matches!(age, 10 | 16 | 22) && !s.roar_cosmetic => {
            crate::pillars::magma_wave(world, mob, at, f, ((age - 10) / 6) as u32);
        }
        Attack::Fireball if s.releasing && age == s.charge + 15 => {
            let origin = fire_origin(world, mob, s, at, yaw);
            let launch = if s.rider.is_some() {
                rider_aim(world, s).map(|direction| (direction, 0.0))
            } else {
                let solution = fireball_solution(origin, charge_multiplier(s.charge), |ticks| {
                    learning::predict(mob, ticks, 12.0)
                });
                solution.and_then(|solution| {
                    if !fireball_aligned(s.fireball_direction?, solution.direction) {
                        learning::finish(mob, learning::Outcome::ResponseOnly);
                        return None;
                    }
                    if !clear_fireball(world, mob, origin, &solution, charge_multiplier(s.charge)) {
                        learning::finish(mob, learning::Outcome::Blocked);
                        return None;
                    }
                    Some((solution.direction, solution.distance))
                })
            };
            if let Some((dir, expected_distance)) = launch {
                let velocity = scale(dir, 5.0);
                let token = if s.rider.is_none() {
                    learning::token(mob)
                } else {
                    0
                };
                if crate::effect_actors::charged::ignivorus(
                    world,
                    mob,
                    origin,
                    velocity,
                    charge_multiplier(s.charge),
                    token,
                    expected_distance,
                ) && s.rider.is_none()
                {
                    learning::release(mob);
                    learning::defer(mob, learning::Outcome::Cancelled, 202);
                }
            }
        }
        Attack::Skyfall => skyfall::tick(world, mob, s, at, yaw),
        _ => {}
    }
}
fn charge_multiplier(charge: i32) -> f32 {
    if charge >= 50 {
        2.0
    } else if charge >= 25 {
        1.5
    } else {
        1.0
    }
}

fn fireball_charge_sound(charge: i32) -> &'static str {
    match charge_multiplier(charge) {
        2.0 => "level3_charge",
        1.5 => "level2_charge",
        _ => "level1_charge",
    }
}

fn fireball_shoot_sound(charge: i32) -> &'static str {
    match charge_multiplier(charge) {
        2.0 => "level3_shoots",
        1.5 => "level2_shoots",
        _ => "level1_shoots",
    }
}

struct FireballSolution {
    direction: [f64; 3],
    ticks: f64,
    distance: f64,
}

fn fireball_steps(
    direction: [f64; 3],
    ticks: f64,
    multiplier: f32,
) -> impl Iterator<Item = [f64; 3]> {
    let mut motion = scale(direction, 5.0);
    let mut travelled = 0.0;
    (0..ticks.ceil() as i32).map(move |tick| {
        motion = shot_motion(motion, travelled, multiplier);
        let step = scale(motion, (ticks - f64::from(tick)).min(1.0));
        travelled += length(step);
        step
    })
}

fn fireball_solution(
    origin: [f64; 3],
    multiplier: f32,
    predict: impl Fn(f64) -> Option<[f64; 3]>,
) -> Option<FireballSolution> {
    let mut predicted = predict(0.0)?;
    let mut aim = predicted;
    let travel = |at| {
        let ticks = length(sub(at, origin)) / 5.0;
        (ticks.is_finite() && (0.0001..=32.0).contains(&ticks)).then_some(ticks)
    };
    for _ in 0..4 {
        let ticks = travel(aim)?;
        predicted = predict(ticks)?;
        let direction = unit(sub(aim, origin));
        let dy = fireball_steps(direction, ticks, multiplier)
            .map(|step| step[1])
            .sum::<f64>();
        aim = add(predicted, [0.0, direction[1] * 5.0 * ticks - dy, 0.0]);
    }
    Some(FireballSolution {
        direction: unit(sub(aim, origin)),
        ticks: travel(aim)?,
        distance: length(sub(predicted, origin)),
    })
}

fn fireball_aligned(current: [f64; 3], wanted: [f64; 3]) -> bool {
    current.iter().zip(wanted).map(|(a, b)| a * b).sum::<f64>() >= 5.0_f64.to_radians().cos()
}

fn clear_fireball(
    world: World<'_>,
    mob: Entity<'_>,
    mut origin: [f64; 3],
    solution: &FireballSolution,
    multiplier: f32,
) -> bool {
    for step in fireball_steps(solution.direction, solution.ticks, multiplier) {
        let end = add(origin, step);
        if !world
            .raycast(origin, end, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
        {
            return false;
        }
        origin = end;
    }
    true
}

fn advance_ai_fireball(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    view: EntityView,
    target: Option<(i32, ([f64; 3], f64))>,
    visible: bool,
) -> bool {
    let cancel = |outcome| {
        learning::finish(mob, outcome);
        false
    };
    let Some((_, (at, width))) = target.filter(|(id, _)| *id == s.target) else {
        return cancel(learning::Outcome::Cancelled);
    };
    if wet(world, mob) {
        return cancel(learning::Outcome::Cancelled);
    }
    s.fireball_lost_ticks = if visible {
        0
    } else {
        s.fireball_lost_ticks + 1
    };
    let own_width = mob.body().map_or(2.5, |body| body.max[0] - body.min[0]);
    if s.fireball_air
        && (view.on_ground
            || length(sub(at, view.position)) - (own_width + width) * 0.5 <= 6.0
            || s.fireball_lost_ticks >= 12)
    {
        return cancel(learning::Outcome::Cancelled);
    }
    let multiplier = charge_multiplier(s.age.min(s.charge));
    let origin = fire_origin(world, mob, s, view.position, view.yaw);
    let mut solution = visible
        .then(|| {
            fireball_solution(origin, multiplier, |ticks| {
                learning::predict(mob, ticks, 12.0)
            })
        })
        .flatten();
    let mut aligned = false;
    if let Some(wanted) = &solution {
        let previous = s
            .fireball_direction
            .unwrap_or_else(|| look_direction(view.head_yaw, view.pitch));
        let yaw = (-wanted.direction[0])
            .atan2(wanted.direction[2])
            .to_degrees() as f32;
        let pitch = (-wanted.direction[1])
            .atan2(wanted.direction[0].hypot(wanted.direction[2]))
            .to_degrees() as f32;
        let yaw_error = (yaw - view.body_yaw + 180.0).rem_euclid(360.0) - 180.0;
        let reachable = look_direction(
            view.body_yaw + yaw_error.clamp(-70.0, 70.0),
            pitch.clamp(-55.0, 55.0),
        );
        let turn = if s.fireball_air { 3.0_f64 } else { 6.0_f64 }.to_radians();
        let angle = previous
            .iter()
            .zip(reachable)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .clamp(-1.0, 1.0)
            .acos();
        let direction = if angle <= turn {
            reachable
        } else if angle.sin().abs() < 1e-6 {
            look_direction(view.head_yaw + 3.0, view.pitch)
        } else {
            unit(add(
                scale(previous, (angle - turn).sin() / angle.sin()),
                scale(reachable, turn.sin() / angle.sin()),
            ))
        };
        s.fireball_direction = Some(direction);
        let head_yaw = (-direction[0]).atan2(direction[2]).to_degrees() as f32;
        let head_pitch = (-direction[1])
            .atan2(direction[0].hypot(direction[2]))
            .to_degrees() as f32;
        let body_yaw = view.body_yaw + yaw_error.clamp(-6.0, 6.0);
        mob.change(&EntityChange {
            mask: moddedmc_api::entities::SET_HEAD_YAW
                | if s.fireball_air {
                    0
                } else {
                    SET_YAW | SET_BODY_YAW
                },
            head_yaw,
            yaw: body_yaw,
            body_yaw,
            ..Default::default()
        });
        mob.set_pitch(head_pitch);
        let aimed_origin = fire_origin(world, mob, s, view.position, view.yaw);
        if length(sub(aimed_origin, origin)) > 0.0001 {
            solution = fireball_solution(aimed_origin, multiplier, |ticks| {
                learning::predict(mob, ticks, 12.0)
            });
        }
        aligned = solution
            .as_ref()
            .is_some_and(|wanted| fireball_aligned(direction, wanted.direction));
    }
    s.fireball_needs_alignment = solution.is_some() && !aligned;
    s.fireball_aligned_ticks = if aligned {
        s.fireball_aligned_ticks + 1
    } else {
        0
    };
    if s.releasing {
        s.age += 1;
    } else if s.age < s.charge {
        s.age += 1;
        if matches!(s.age, 3 | 25 | 50) {
            trigger_fireball_pose(world, mob, view, s);
            ability_sound(world, mob, view.position, fireball_charge_sound(s.age));
        }
    } else {
        s.fireball_alignment_ticks += 1;
        if s.fireball_aligned_ticks >= 2 {
            let origin = fire_origin(world, mob, s, view.position, view.yaw);
            if !solution
                .as_ref()
                .is_some_and(|shot| clear_fireball(world, mob, origin, shot, multiplier))
            {
                return cancel(learning::Outcome::Blocked);
            }
            s.releasing = true;
            s.age += 1;
            trigger_fireball_pose(world, mob, view, s);
            ability_sound(world, mob, view.position, fireball_shoot_sound(s.charge));
        } else if s.fireball_alignment_ticks >= 30 {
            return cancel(learning::Outcome::Cancelled);
        }
    }
    true
}

fn rider_cooldown(a: Attack) -> i64 {
    match a {
        Attack::Bite | Attack::Slam | Attack::Fireball => 20,
        Attack::Wing => 3,
        Attack::Stomp => 6,
        Attack::Breath => 40,
        Attack::Roar => 50,
        Attack::Skyfall => 0,
        Attack::Leap => 0,
    }
}

fn rider_ability_blocked(s: &State, a: Attack) -> bool {
    (s.phase_two && a == Attack::Slam)
        || (s.bulldoze
            && matches!(
                a,
                Attack::Bite | Attack::Slam | Attack::Wing | Attack::Stomp
            ))
}

// IgnivorusRoarAbility.java:153-171: flight permits only a cosmetic roar;
// otherwise the dragon must be grounded for action.
fn rider_roar_mode(flying: bool, grounded: impl FnOnce() -> bool) -> Option<bool> {
    if flying {
        Some(true)
    } else if grounded() {
        Some(false)
    } else {
        None
    }
}

// Ignivorus.java:1573-1583: flex requires ground contact and no active
// flight, takeoff or landing state.
fn rider_flex_grounded(on_ground: bool, flying: bool, clip: Option<&str>) -> bool {
    on_ground && !flying && !matches!(clip, Some("takeoff" | "landing" | "landed"))
}

fn mounted_melee(phase_two: bool, secondary: bool, flying: bool) -> Attack {
    match (phase_two, secondary, flying) {
        (_, _, true) | (false, false, false) => Attack::Bite,
        (false, true, false) => Attack::Slam,
        (true, false, false) => Attack::Wing,
        (true, true, false) => Attack::Stomp,
    }
}

pub(crate) fn enforce_primary_melee_for_flight(mob: Entity<'_>) {
    let mut s = State::load(mob);
    if s.melee_mode {
        s.melee_mode = false;
        s.save(mob);
    }
}

fn begin_rider(world: World<'_>, mob: Entity<'_>, s: &mut State, a: Attack) -> bool {
    if s.attack.is_some()
        || now() < s.locked_until
        || rider_ability_blocked(s, a)
        || now() < s.ready[a.index()]
    {
        return false;
    }
    let Some(v) = mob.view() else {
        return false;
    };
    if a == Attack::Roar {
        if crate::eggs::is_juvenile(mob) {
            return false;
        }
        let Some(cosmetic) = rider_roar_mode(
            crate::rider_flight::airborne(mob.id(), tick_count()),
            || abilities::grounded_for_action(world, mob, false),
        ) else {
            return false;
        };
        s.roar_cosmetic = cosmetic;
    }
    if matches!(a, Attack::Wing | Attack::Stomp) && !s.phase_two {
        return false;
    }
    if matches!(a, Attack::Wing | Attack::Slam | Attack::Stomp)
        && !abilities::grounded_for_action(world, mob, false)
    {
        return false;
    }
    if matches!(a, Attack::Slam | Attack::Stomp) {
        s.locked_until = now() + 29;
        s.phase_animation = None;
    }
    s.attack = Some(a);
    s.age = 0;
    if a == Attack::Leap {
        let direction = leap::initial_direction(rider_aim(world, s), v.yaw);
        leap::start(s, direction);
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
    }
    if a == Attack::Breath {
        s.reset_breath_trial();
        crate::multipart::trigger(world, mob, "fire_breath_start");
    }
    s.charge = 0;
    s.releasing = false;
    s.target = -1;
    if a == Attack::Wing {
        start_wing(s, now());
    } else if a == Attack::Stomp {
        start_stomp(s);
    }
    s.hit.clear();
    if let Some(clip) = a.startup_hitbox_clip(s) {
        crate::multipart::trigger(world, mob, clip);
    }
    if a == Attack::Skyfall {
        skyfall::begin(
            world,
            mob,
            s,
            v,
            crate::rider_flight::airborne(mob.id(), tick_count()),
        );
    }
    let cue = match a {
        Attack::Breath => "fire_breath_start",
        Attack::Fireball => "level1_charge",
        Attack::Wing => "wing_swipe",
        Attack::Stomp => "stomp",
        Attack::Skyfall => skyfall::animation(s),
        _ => a.clip(),
    };
    if a != Attack::Skyfall {
        start_ability_sound(world, mob, v.position, a, cue);
    }
    if a == Attack::Roar
        && let Some(effects) = EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 30.0, 1.8, 0, 0.025);
    }
    true
}

fn finish_rider(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    if s.attack == Some(Attack::Leap) {
        leap::cancel(mob, s);
    }
    if let Some(a) = s.attack.take() {
        s.ready[a.index()] = now() + rider_cooldown(a);
        if a == Attack::Breath {
            crate::multipart::trigger(world, mob, "fire_breath_stop");
            s.reset_fire_target();
        }
        if a == Attack::Breath
            && let Some(v) = mob.view()
        {
            tracked_sound(
                world,
                mob,
                v.position,
                "fire_breath_end",
                2.0,
                breath_pitch(),
                40,
            );
        }
        if a == Attack::Skyfall {
            skyfall::unlock(mob, s);
        }
    }
    s.releasing = false;
    s.hit.clear();
}

pub(crate) fn wet(world: World<'_>, mob: Entity<'_>) -> bool {
    wet_contact(mob.water_contact(), || {
        mob.view().is_some_and(|v| {
            matches!(
                world.fluid_id(crate::flight::cell(v.position)).as_deref(),
                Some(
                    "minecraft:water"
                        | "minecraft:flowing_water"
                        | "minecraft:lava"
                        | "minecraft:flowing_lava"
                )
            )
        })
    })
}

fn wet_contact(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    contact.map_or_else(fallback, |(water, submerged, lava)| {
        water || submerged || lava
    })
}

#[test]
fn ignivorus_fluid_contact_includes_lava_and_uses_native_body_contact() {
    assert!(wet_contact(Some((true, false, false)), || false));
    assert!(wet_contact(Some((false, false, true)), || false));
    assert!(!wet_contact(Some((false, false, false)), || true));
    assert!(wet_contact(None, || true));
}

fn primary_is_hold(elapsed: i64) -> bool {
    // 180 ms on a 20 Hz server; companion sends held every four client ticks.
    elapsed >= 4
}

/// Ignivorus.getPrimaryRiderDualAbility and the released rider bindings.
pub fn rider_action(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>, action: &str, phase: u8) {
    use moddedmc_api::player_actions::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED};
    let Some(mobs) = MOBS.get() else {
        return;
    };
    if mobs.passengers(mob).first() != Some(&rider.id())
        || !taming::is_owner(mob, rider)
        || crate::eggs::is_juvenile(mob)
    {
        return;
    }
    let Some(v) = mob.view() else {
        return;
    };
    let mut s = State::load(mob);
    if s.rider != Some(rider.id()) {
        if s.attack == Some(Attack::Breath) && s.rider.is_none() {
            finish_ai_breath(world, mob, &mut s, learning::Outcome::Cancelled);
        } else if s.attack == Some(Attack::Skyfall) {
            skyfall::interrupt(world, mob, &mut s);
        }
        s.attack = None;
        s.primary_since = None;
        s.rider = Some(rider.id());
        s.ascend = false;
        s.descend = false;
        s.accelerate = false;
        s.key_pitch = false;
    }
    let pressed = phase == ACTION_PRESSED;
    let released = phase == ACTION_RELEASED;
    let previous_lock = s.locked_until;
    let locked =
        now() < s.locked_until || crate::rider_flight::landing_locked(mob.id(), tick_count());
    if locked && !released {
        s.save(mob);
        return;
    }
    if custom_action_blocked(&s, action) {
        s.save(mob);
        return;
    }
    if let Some(slot) = crate::rider_actions::movement_slot(action) {
        s.movement_seen[slot] = tick_count();
    }
    match action {
        "moddedmc:mounted_use" => s.key_pitch = !released,
        "saintsdragons:ascend" => s.ascend = !released,
        "saintsdragons:descend" => s.descend = !released,
        "saintsdragons:accelerate" => {
            s.accelerate = !released;
        }
        "saintsdragons:ability_primary" => {
            if pressed && s.attack.is_none() && now() >= s.locked_until {
                s.primary_since = Some(now());
            } else if phase == ACTION_HELD
                && s.primary_since
                    .is_some_and(|start| primary_is_hold(now() - start))
                && !wet(world, mob)
            {
                begin_rider(world, mob, &mut s, Attack::Fireball);
                s.primary_since = None;
            } else if released {
                if let Some(start) = s.primary_since.take() {
                    let hold = primary_is_hold(now() - start);
                    if hold && !wet(world, mob) {
                        begin_rider(world, mob, &mut s, Attack::Fireball);
                    } else if !hold {
                        begin_rider(world, mob, &mut s, Attack::Roar);
                    }
                }
                if s.attack == Some(Attack::Fireball) && !s.releasing {
                    s.releasing = true;
                    s.charge = s.age.clamp(1, 95);
                    s.age = s.charge;
                    trigger_fireball_pose(world, mob, v, &s);
                    let cue = match charge_multiplier(s.charge) {
                        2.0 => "level3_shoots",
                        1.5 => "level2_shoots",
                        _ => "level1_shoots",
                    };
                    ability_sound(world, mob, v.position, cue);
                }
            }
        }
        "saintsdragons:ability_tertiary" => {
            if released && s.attack == Some(Attack::Breath) {
                finish_rider(world, mob, &mut s);
            } else if pressed
                && !s.breath_depleted
                && s.breath_used < BREATH_DEPLETED_USED
                && !wet(world, mob)
            {
                begin_rider(world, mob, &mut s, Attack::Breath);
            }
        }
        "saintsdragons:ability_secondary" if pressed => {
            if let Some((hp, max)) = mobs.health(mob) {
                let penalty_health =
                    crate::dragon_config::extra("ignivorus", "ultimate_penalty_health", 50.0)
                        .max(0.0) as f32;
                if hp < max {
                    mobs.message(
                        rider,
                        "Ignivorus must be at full health to unleash its cataclysm.",
                        true,
                    );
                } else if begin_rider(world, mob, &mut s, Attack::Skyfall) && hp > penalty_health {
                    if let Some(health) = crate::MOB_HEALTH.get() {
                        health.set(mob, penalty_health);
                    }
                    mobs.message(
                        rider,
                        "Ignivorus sacrifices its vitality to fuel the inferno!",
                        true,
                    );
                }
            }
        }
        "saintsdragons:toggle_melee" if pressed && now() >= s.locked_until && !s.bulldoze => {
            if !v.on_ground {
                mobs.message(
                    rider,
                    "Ignivorus can only body slam while on the ground.",
                    true,
                );
            } else {
                s.melee_mode = !s.melee_mode;
                mobs.message(
                    rider,
                    if s.melee_mode {
                        "Secondary Melee"
                    } else {
                        "Primary Melee"
                    },
                    true,
                );
            }
        }
        "saintsdragons:flex"
            if pressed
                && rider_flex_grounded(
                    v.on_ground,
                    crate::rider_flight::airborne(mob.id(), tick_count()),
                    crate::rider_flight::visual_clip(mob.id(), tick_count()),
                )
                && !s.phase_two
                && !wet(world, mob)
                && s.attack.is_none()
                && !s.bulldoze
                && now() >= s.locked_until
                && now() >= s.flex_ready =>
        {
            s.flex_until = now() + 170;
            s.flex_ready = now() + 200;
            s.locked_until = s.flex_until;
            s.phase_animation = None;
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
            sound(world, v.position, "flex");
        }
        "moddedmc:mounted_attack" if pressed => {
            let a = mounted_melee(
                s.phase_two,
                s.melee_mode,
                crate::rider_flight::airborne(mob.id(), tick_count()),
            );
            begin_rider(world, mob, &mut s, a);
        }
        "moddedmc:double_tap/back"
            if pressed
                && v.on_ground
                && !s.bulldoze
                && s.attack != Some(Attack::Leap)
                && now() >= s.locked_until
                && now() >= s.phase_ready =>
        {
            s.phase_two = !s.phase_two;
            s.phase_animation = Some(s.phase_two);
            s.locked_until = now() + 13;
            if !s.phase_two {
                s.phase_ready = now() + 40;
            }
            crate::multipart::trigger(
                world,
                mob,
                if s.phase_two {
                    "phase2_enter"
                } else {
                    "phase2_exit"
                },
            );
            tracked_sound(
                world,
                mob,
                v.position,
                if s.phase_two {
                    "phase2_enter"
                } else {
                    "phase2_exit"
                },
                1.0,
                1.0,
                if s.phase_two { 47 } else { 38 },
            );
        }
        "moddedmc:double_tap/forward" if pressed && v.on_ground && now() >= s.locked_until => {
            if s.phase_two {
                begin_rider(world, mob, &mut s, Attack::Leap);
            } else if s.attack.is_none() && now() >= s.bulldoze_ready {
                s.bulldoze = !s.bulldoze;
                s.accelerate = s.bulldoze;
                s.locked_until = now() + if s.bulldoze { 25 } else { 20 };
                s.phase_animation = None;
                if !s.bulldoze {
                    s.bulldoze_ready = now() + 40;
                    s.bulldoze_hits.clear();
                }
                crate::multipart::trigger(
                    world,
                    mob,
                    if s.bulldoze {
                        "bulldozer_enter"
                    } else {
                        "bulldozer_exit"
                    },
                );
                tracked_sound(
                    world,
                    mob,
                    v.position,
                    if s.bulldoze {
                        "bulldozer_enter"
                    } else {
                        "bulldozer_exit"
                    },
                    1.0,
                    1.0,
                    if s.bulldoze { 80 } else { 45 },
                );
            }
        }
        _ => {}
    }
    if s.locked_until > previous_lock && s.locked_until > now() {
        s.clear_rider_input();
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
            crate::senses::set_combat_target(ai, world, mob, None);
        }
    }
    s.save(mob);
}

fn custom_action_blocked(s: &State, action: &str) -> bool {
    (s.bulldoze || s.attack == Some(Attack::Leap))
        && !matches!(
            action,
            "saintsdragons:accelerate" | "moddedmc:double_tap/forward" | "moddedmc:double_tap/back"
        )
}

/// Rider ability clocks run from the ambient goal, independently of the mounted movement goal.
fn tick_rider(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let Some(id) = s.rider else {
        if s.breath_used > 0.0 && (s.attack != Some(Attack::Breath) || s.age < 9) {
            s.breath_used = (s.breath_used
                - 240.0
                    * crate::dragon_config::extra("ignivorus", "fire_breath_regen_per_tick", 0.0025)
                        .max(0.0) as f32)
                .max(0.0);
            if s.breath_used <= BREATH_REARM_USED {
                s.breath_depleted = false;
            }
            return true;
        }
        return false;
    };
    if !MOBS
        .get()
        .is_some_and(|m| m.passengers(mob).first() == Some(&id))
        || ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, id, |rider| taming::is_owner(mob, rider))
        }) != Some(true)
    {
        if s.attack == Some(Attack::Skyfall) {
            crate::multipart::stop(world, mob, skyfall::animation(s));
        }
        finish_rider(world, mob, s);
        leap::cancel(mob, s);
        s.dismount_phase(now());
        s.rider = None;
        s.primary_since = None;
        s.dismount_bulldoze(now());
        s.clear_rider_input();
        s.key_pitch = false;
        return true;
    }
    let Some(v) = mob.view() else {
        return false;
    };
    s.expire_rider_input(tick_count());
    if now() < s.locked_until || s.attack == Some(Attack::Skyfall) {
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
    }
    if s.attack != Some(Attack::Breath) || s.age < 9 {
        s.breath_used = (s.breath_used
            - 240.0
                * crate::dragon_config::extra("ignivorus", "fire_breath_regen_per_tick", 0.0025)
                    .max(0.0) as f32)
            .max(0.0);
        if s.breath_used <= BREATH_REARM_USED {
            s.breath_depleted = false;
        }
    }
    if let Some(a) = s.attack {
        if a == Attack::Leap {
            s.age += 1;
            if leap::tick(world, mob, s, v) {
                s.attack = None;
            }
            return true;
        }
        if slam_interrupted(Some(a), || {
            crate::rider_flight::airborne(mob.id(), tick_count())
        }) {
            finish_rider(world, mob, s);
            return true;
        }
        if (matches!(a, Attack::Breath | Attack::Fireball) && wet(world, mob))
            || (a == Attack::Breath && s.breath_depleted)
        {
            finish_rider(world, mob, s);
            return true;
        }
        if a == Attack::Fireball && !s.releasing {
            s.age = (s.age + 1).min(95);
            s.charge = s.age;
            if matches!(s.age, 3 | 25 | 50) {
                trigger_fireball_pose(world, mob, v, s);
                ability_sound(world, mob, v.position, fireball_charge_sound(s.age));
            }
            return true;
        }
        s.age += 1;
        tick_attack(world, mob, s, a, v.position, v.yaw);
        if s.age >= a.duration(s.charge) {
            finish_rider(world, mob, s);
        }
    }
    if s.bulldoze {
        s.accelerate = true;
        s.bulldoze_hits.retain(|hit| hit.until > now());
        let rider = ENTITIES
            .get()
            .and_then(|e| e.with_entity(world, id, |r| r.view()).flatten());
        let f = bulldoze_direction(v, rider);
        bulldoze_damage(world, mob, s, f);
        bulldoze_tunnel(world, mob, f);
    }
    true
}

fn bulldoze_direction(v: EntityView, rider: Option<EntityView>) -> [f64; 3] {
    let look = rider.unwrap_or(v);
    let pitch = f64::from(look.pitch).to_radians().cos();
    if pitch * pitch >= 1.0e-6 {
        return scale(forward(look.yaw), pitch.signum());
    }
    let horizontal = [v.motion[0], 0.0, v.motion[2]];
    if length(horizontal) >= 0.001 {
        unit(horizontal)
    } else {
        forward(v.yaw)
    }
}

fn bulldoze_damage(world: World<'_>, mob: Entity<'_>, s: &mut State, f: [f64; 3]) {
    let (Some(body), Some(entities), Some(view)) = (mob.body(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let center: [f64; 3] = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let ahead = add(center, scale(f, 4.5));
    let inflate = [7.0, 2.5, 7.0];
    let min = std::array::from_fn(|i| body.min[i].min(ahead[i]) - inflate[i]);
    let max = std::array::from_fn(|i| body.max[i].max(ahead[i]) + inflate[i]);
    s.bulldoze_hits.retain(|hit| hit.until > now());
    for id in entities.entities_in(world, min, max, mob.id()) {
        if s.bulldoze_hits.iter().any(|hit| hit.id == id) {
            continue;
        }
        if entities.with_entity(world, id, |e| {
            if !abilities::enemy(world, mob, e) {
                return false;
            }
            let Some(target) = e.view() else { return false };
            e.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                crate::dragon_config::damage("ignivorus", "bulldoze", 10.0),
            );
            let d = sub(target.position, view.position);
            let horizontal = [d[0], 0.0, d[2]];
            let dir = if length(horizontal) > 1.0e-6 {
                unit(horizontal)
            } else {
                f
            };
            let strength = 2.0
                * (1.0
                    - e.attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.0))
                .clamp(0.0, 1.0);
            if strength > 0.0 {
                let motion = e.view().map_or(target.motion, |v| v.motion);
                e.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [
                        motion[0] * 0.5 + dir[0] * strength,
                        if target.on_ground {
                            (motion[1] * 0.5 + strength).min(0.4)
                        } else {
                            motion[1]
                        },
                        motion[2] * 0.5 + dir[2] * strength,
                    ],
                    ..Default::default()
                });
            }
            true
        }) == Some(true)
        {
            s.bulldoze_hits.push(BulldozeHit {
                id,
                until: now() + 5,
            });
        }
    }
}

/// Ignivorus.clearBulldozeTunnel: head samples followed by the swept body,
/// sharing the released 60-block budget and preserving the floor.
fn bulldoze_tunnel(world: World<'_>, mob: Entity<'_>, f: [f64; 3]) {
    if !terrain_griefing(world) {
        return;
    }
    let Some(body) = mob.body() else {
        return;
    };
    clear_terrain_cells(
        world,
        mob,
        bulldoze_cells(
            body,
            f,
            crate::multipart::bone_origin(world, mob, "headController"),
        ),
        60,
    );
}

fn terrain_griefing(world: World<'_>) -> bool {
    crate::config::gameplay("dragonGriefingEnabled")
        && MOBS
            .get()
            .is_some_and(|m| m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true))
}

fn clear_terrain_cells(
    world: World<'_>,
    mob: Entity<'_>,
    cells: Vec<moddedmc_api::Pos>,
    limit: usize,
) {
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let mut visited = HashSet::new();
    let mut broken = 0;
    for pos in cells {
        if broken >= limit {
            break;
        }
        if !visited.insert(pos) {
            continue;
        }
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        if !world.read(&[pos], &mut state)
            || state[0] == moddedmc_api::content::UNLOADED_STATE
            || !content.describe_state(state[0]).is_some_and(|id| {
                !matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
            || world.fluid_id(pos).as_deref() != Some("minecraft:empty")
            || !world
                .destroy_speed(pos)
                .is_some_and(|h| (0.0..=5.0).contains(&h))
            || world.block_entity(pos).is_some()
        {
            continue;
        }
        world.break_block_as_entity(mob, pos, state[0], true);
        broken += 1;
    }
}

fn terrain_clearance(
    body: moddedmc_api::abi::EntityBody,
    motion: [f64; 3],
    mounted: bool,
    tick: u64,
    stationary_chase: impl FnOnce() -> bool,
) -> Option<(Vec<moddedmc_api::Pos>, usize)> {
    let planar = [motion[0], 0.0, motion[2]];
    let speed_squared = planar[0].powi(2) + planar[2].powi(2);
    if !mounted && (!tick.is_multiple_of(3) || (speed_squared < 0.01 && !stationary_chase())) {
        return None;
    }
    let probe = if mounted && speed_squared > 0.0004 {
        scale(unit(planar), 1.1)
    } else {
        [0.0; 3]
    };
    let low = |axis: usize| (body.min[axis] - 0.1 + probe[axis].min(0.0)).floor() as i32;
    let high = |axis: usize| (body.max[axis] + 0.1 + probe[axis].max(0.0)).floor() as i32;
    let floor = body.min[1].floor() as i32 + 1;
    let mut cells = Vec::new();
    for x in low(0)..=high(0) {
        for y in floor..=high(1) {
            for z in low(2)..=high(2) {
                cells.push(moddedmc_api::Pos { x, y, z });
            }
        }
    }
    Some((cells, if mounted { 24 } else { 8 }))
}

#[test]
fn ordinary_terrain_clearance_respects_cadence_budget_and_floor() {
    let body = moddedmc_api::abi::EntityBody {
        min: [-2.0, 64.0, -2.0],
        max: [2.0, 70.0, 2.0],
        ..Default::default()
    };
    assert!(terrain_clearance(body, [0.0; 3], false, 3, || false).is_none());
    assert!(terrain_clearance(body, [0.2, 0.0, 0.0], false, 2, || false).is_none());
    let (wild, budget) = terrain_clearance(body, [0.2, 0.0, 0.0], false, 3, || false).unwrap();
    assert_eq!(budget, 8);
    let (ridden, budget) = terrain_clearance(body, [0.2, 0.0, 0.0], true, 2, || false).unwrap();
    assert_eq!(budget, 24);
    assert!(ridden.iter().all(|p| p.y >= 65));
    assert!(ridden.iter().any(|p| p.x == 3));
    assert!(!wild.iter().any(|p| p.x == 3));
}

#[test]
fn stationary_terrain_clearance_requires_stuck_target_chase_and_cadence() {
    let body = moddedmc_api::abi::EntityBody {
        min: [-2.0, 64.0, -2.0],
        max: [2.0, 70.0, 2.0],
        ..Default::default()
    };
    assert!(terrain_clearance(body, [0.0; 3], false, 3, || false).is_none());
    assert!(terrain_clearance(body, [0.0; 3], false, 2, || true).is_none());
    let (cells, budget) = terrain_clearance(body, [0.0; 3], false, 3, || true).unwrap();
    assert_eq!(budget, 8);
    assert!(cells.iter().all(|p| p.y >= 65));
    assert!(terrain_clearance(body, [0.0; 3], true, 2, || unreachable!()).is_some());
}

fn stationary_collision_chase(world: World<'_>, mob: Entity<'_>) -> bool {
    if mob.horizontal_collision() != Some(true) && mob.in_wall() != Some(true) {
        return false;
    }
    MOB_AI
        .get()
        .and_then(|ai| ai.target(mob))
        .is_some_and(|id| {
            ENTITIES.get().and_then(|entities| {
                entities.with_entity(world, id, |target| {
                    target.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                })
            }) == Some(true)
        })
}

fn bulldoze_cells(
    body: moddedmc_api::abi::EntityBody,
    f: [f64; 3],
    head: Option<[f64; 3]>,
) -> Vec<moddedmc_api::Pos> {
    let center: [f64; 3] = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    let right = [-f[2], 0.0, f[0]];
    let origin = add(
        head.unwrap_or_else(|| {
            add(
                center,
                scale(
                    f,
                    (body.max[0] - body.min[0]) * BULLDOZE_HEAD_FORWARD_FALLBACK,
                ),
            )
        }),
        scale(f, 0.35),
    );
    let floor = body.min[1].floor() as i32 + 1;
    let min_y = floor.max((origin[1] - f64::from(BULLDOZE_TUNNEL_HEIGHT) * 0.45).floor() as i32);
    let mut cells = Vec::new();
    for step in 0..=((BULLDOZE_TUNNEL_REACH - 0.5) / 0.75).floor() as i32 {
        let p = add(origin, scale(f, 0.5 + f64::from(step) * 0.75));
        for side in 0..=((2.0 * BULLDOZE_TUNNEL_HALF_WIDTH) / 0.75).floor() as i32 {
            let sample = add(
                p,
                scale(right, -BULLDOZE_TUNNEL_HALF_WIDTH + f64::from(side) * 0.75),
            );
            for y in min_y..min_y + BULLDOZE_TUNNEL_HEIGHT {
                cells.push(moddedmc_api::Pos {
                    x: sample[0].floor() as i32,
                    y,
                    z: sample[2].floor() as i32,
                });
            }
        }
    }
    let min_x = (body.min[0] - 0.15 + (f[0] * 8.0).min(0.0)).floor() as i32;
    let max_x = (body.max[0] + 0.15 + (f[0] * 8.0).max(0.0)).floor() as i32;
    let min_z = (body.min[2] - 0.15 + (f[2] * 8.0).min(0.0)).floor() as i32;
    let max_z = (body.max[2] + 0.15 + (f[2] * 8.0).max(0.0)).floor() as i32;
    let max_y = (body.max[1] + 0.05).floor() as i32;
    for x in min_x..=max_x {
        for y in floor..=max_y {
            for z in min_z..=max_z {
                cells.push(moddedmc_api::Pos { x, y, z });
            }
        }
    }
    cells
}

#[test]
fn bulldoze_sweep_preserves_floor_and_reaches_eight_blocks_ahead() {
    let body = moddedmc_api::abi::EntityBody {
        min: [-2.0, 64.0, -2.0],
        max: [2.0, 70.0, 2.0],
        ..Default::default()
    };
    let cells = bulldoze_cells(body, [0.0, 0.0, 1.0], None);
    assert!(cells.iter().all(|p| p.y >= 65));
    assert!(cells.contains(&moddedmc_api::Pos { x: 0, y: 65, z: 10 }));
    assert!(cells.contains(&moddedmc_api::Pos { x: 7, y: 71, z: 4 }));
    assert!(cells.contains(&moddedmc_api::Pos { x: -7, y: 71, z: 4 }));
    assert!(!cells.iter().any(|p| p.y == 71 && p.z >= 5));
    assert!(!cells.iter().any(|p| p.z > 10));
}

#[test]
fn bulldoze_uses_animated_head_and_unclamped_java_samples() {
    let body = moddedmc_api::abi::EntityBody {
        min: [-2.0, 64.0, -2.0],
        max: [2.0, 70.0, 2.0],
        ..Default::default()
    };
    let cells = bulldoze_cells(body, [0.0, 0.0, 1.0], Some([0.0, 73.0, 10.0]));
    assert!(cells.contains(&moddedmc_api::Pos { x: 7, y: 75, z: 12 }));
    assert!(!cells.iter().any(|p| p.y == 75 && p.z >= 13));
    assert!(!cells.iter().any(|p| p.y == 75 && p.x < -7));
}

pub(crate) fn rescue_blocked(mob: Entity<'_>) -> bool {
    rescue_state(mob).0
}

pub(crate) fn rescue_state(mob: Entity<'_>) -> (bool, bool) {
    let s = State::load(mob);
    let blocked = s.attack.is_some()
        || now() < s.flex_until
        || now() < s.locked_until
        || s.skyfall_wait_landing
        || s.skyfall_transition
        || s.skyfall_idle_until.is_some();
    (blocked, air::active(mob))
}

/// Mounted movement state used by taming's shared rider goal.
pub fn rider_movement(mob: Entity<'_>, sprint: bool) -> (bool, bool, bool, bool, f64) {
    let mut s = State::load(mob);
    s.expire_rider_input(tick_count());
    let locked = now() < s.locked_until || matches!(s.attack, Some(Attack::Skyfall | Attack::Leap));
    let moving = mob
        .view()
        .is_some_and(|v| v.motion[0].powi(2) + v.motion[2].powi(2) > 0.0001);
    let speed = ridden_ground_speed(s.phase_two, sprint || s.accelerate, s.bulldoze, moving);
    let multiplier = crate::hunger::speed_multiplier(taming::happiness(mob).unwrap_or(100));
    (
        locked,
        s.ascend,
        s.descend,
        s.accelerate || s.bulldoze,
        speed * multiplier,
    )
}

fn ridden_ground_speed(phase_two: bool, accelerating: bool, bulldozing: bool, moving: bool) -> f64 {
    if bulldozing {
        return 0.55;
    }
    match (phase_two, accelerating && moving) {
        (false, false) => 0.25,
        (false, true) => 0.55,
        (true, false) => 0.15,
        (true, true) => 0.32,
    }
}

pub(crate) fn rider_key_pitch(mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    s.expire_rider_input(tick_count());
    s.key_pitch
}

pub(crate) fn clear_taming_cooldown(mob: Entity<'_>) {
    let mut s = State::load(mob);
    s.ready[Attack::Skyfall.index()] = 0;
    s.ultimate_used = false;
    s.save(mob);
}

/// IgnivorusFireballEntity.motionForTick: delayed gravity by charge stage.
pub(crate) fn shot_motion(velocity: [f64; 3], travelled: f64, multiplier: f32) -> [f64; 3] {
    let straight = if multiplier >= 2.0 {
        85.0
    } else if multiplier >= 1.5 {
        50.0
    } else {
        25.0
    };
    if travelled >= straight {
        add(velocity, [0.0, -0.01, 0.0])
    } else {
        velocity
    }
}

/// Tick the rider controls; fireballs have their own saved actor tick.
pub fn ambient(world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
        death(world, mob);
        return;
    }
    learning::expire(mob);
    let mut s = State::load(mob);
    let phase_changed = tick_wild_phase(world, mob, &mut s);
    let rider_changed = tick_rider(world, mob, &mut s);
    let mounted = MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
    let sit_changed = s.sit.tick(
        !mounted && taming::order_name(mob) == "stay" && mob.view().is_some_and(|v| v.on_ground),
        mounted,
    );
    if rider_changed || phase_changed || sit_changed {
        s.save(mob);
    }
    if !crate::eggs::is_juvenile(mob)
        && !(mounted && s.bulldoze)
        && terrain_griefing(world)
        && let (Some(body), Some(view)) = (mob.body(), mob.view())
        && let Some((cells, limit)) = terrain_clearance(
            body,
            view.motion,
            mounted,
            crate::visuals::display_tick(world),
            || stationary_collision_chase(world, mob),
        )
    {
        clear_terrain_cells(world, mob, cells, limit);
    }
    let step = s.step_height(mounted);
    if mob.step_height().is_some_and(|old| old != step) {
        mob.set_step_height(step);
    }
    s.sync_follow_range(mob);
    breath::tick(world, mob);
}

fn tick_wild_phase(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if taming::is_tamed(mob)
        || !(s.skyfall_wait_landing
            || s.skyfall_idle_until.is_some()
            || (s.phase_two && s.ultimate_used))
    {
        return false;
    }
    let current = MOB_AI.get().and_then(|ai| ai.target(mob));
    let dead = |id| {
        ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, id, |e| {
                e.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
            })
        }) == Some(true)
    };
    if s.wild_phase_target.is_some_and(dead) || current.is_some_and(dead) {
        if s.phase_two {
            crate::multipart::trigger(world, mob, "phase2_exit");
            tracked_sound(
                world,
                mob,
                mob.view().map_or([0.0; 3], |v| v.position),
                "phase2_exit",
                1.0,
                1.0,
                38,
            );
        }
        s.end_wild_phase(now());
        return true;
    }
    if current.is_some() && current != s.wild_phase_target {
        s.wild_phase_target = current;
        return true;
    }
    false
}

/// Stop custom motion, pending attacks and traveling fire when death starts.
pub(crate) fn death(world: World<'_>, mob: Entity<'_>) {
    air::reset(mob);
    crate::combat::air::stop(mob);
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    if let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, false);
    }
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
    mob.set_step_height(1.5);
    let s = State::default();
    s.sync_follow_range(mob);
    s.save(mob);
    breath::clear(world, mob);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mounted_bite_miss_falls_back_to_current_target() {
        assert!(bite_targets(true, None, Vec::new).is_empty());
        assert_eq!(bite_targets(true, Some(42), Vec::new), vec![42]);
        assert_eq!(bite_targets(true, Some(42), || vec![7, 9]), vec![7, 9]);
        assert_eq!(
            bite_targets(false, Some(42), || panic!("AI must not sweep")),
            vec![42]
        );
    }

    #[test]
    fn body_slam_only_interrupts_when_flight_begins() {
        assert!(!slam_interrupted(Some(Attack::Slam), || false));
        assert!(slam_interrupted(Some(Attack::Slam), || true));
        assert!(!slam_interrupted(Some(Attack::Bite), || panic!(
            "not a slam"
        )));
        assert!(!slam_interrupted(None, || panic!("no active ability")));
    }

    #[test]
    fn bite_flight_profile_matches_release() {
        // IgnivorusBiteAbility.java:99-100,112-115.
        assert_eq!(bite_profile(None, false), (6.0, 0.25, 0.08));
        assert_eq!(bite_profile(None, true), (8.0, 0.4, 0.2));
        // Mounting changes which flight controller is authoritative.
        assert_eq!(bite_profile(Some(false), true), (6.0, 0.25, 0.08));
        assert_eq!(bite_profile(Some(true), false), (8.0, 0.4, 0.2));
    }

    #[test]
    fn bulldoze_dismount_restores_step_height_and_clears_hit_and_control_locks() {
        let mut s = State {
            bulldoze: true,
            accelerate: true,
            locked_until: 120,
            bulldoze_hits: vec![BulldozeHit { id: 8, until: 130 }],
            ..Default::default()
        };
        assert_eq!(s.step_height(true), 0.0);
        assert_eq!(s.step_height(false), 1.5);
        s.dismount_bulldoze(100);
        assert_eq!(s.bulldoze_ready, 140);
        assert_eq!(s.locked_until, 0);
        assert!(s.bulldoze_hits.is_empty());
        assert!(!s.accelerate);
        assert_eq!(s.step_height(true), 1.5);
        s.dismount_bulldoze(101);
        assert_eq!(s.bulldoze_ready, 140);
    }

    #[test]
    fn phase_two_adds_thirty_two_to_follow_range() {
        let mut s = State::default();
        assert_eq!(s.follow_range(false), 128.0);
        s.attack = Some(Attack::Skyfall);
        assert_eq!(s.follow_range(false), 160.0);
        s.attack = None;
        s.skyfall_wait_landing = true;
        assert_eq!(s.follow_range(false), 160.0);
        s.skyfall_wait_landing = false;
        s.skyfall_idle_until = Some(10);
        assert_eq!(s.follow_range(false), 160.0);
        s.skyfall_idle_until = None;
        s.phase_two = true;
        assert_eq!(s.follow_range(false), 160.0);
        assert_eq!(s.follow_range(true), 128.0);
    }

    #[test]
    fn dismount_ends_phase_with_forty_tick_cooldown() {
        let mut s = State {
            phase_two: true,
            locked_until: 130,
            ..Default::default()
        };
        s.dismount_phase(100);
        assert!(!s.phase_two);
        assert_eq!(s.phase_ready, 140);
        assert_eq!(s.locked_until, 0);
    }

    #[test]
    fn wild_phase_end_clears_pending_transition_and_rearms_ultimate() {
        let mut s = State {
            phase_two: true,
            ultimate_used: true,
            wild_phase_target: Some(5),
            skyfall_wait_landing: true,
            skyfall_idle_until: Some(110),
            ..Default::default()
        };
        s.end_wild_phase(100);
        assert!(!s.phase_two && !s.ultimate_used && !s.skyfall_wait_landing);
        assert!(s.wild_phase_target.is_none() && s.skyfall_idle_until.is_none());
    }

    #[test]
    fn phase_and_bulldoze_filter_rider_actions() {
        let mut s = State {
            phase_two: true,
            ..Default::default()
        };
        assert!(rider_ability_blocked(&s, Attack::Slam));
        assert!(!rider_ability_blocked(&s, Attack::Bite));
        s.bulldoze = true;
        assert!(rider_ability_blocked(&s, Attack::Bite));
        assert!(rider_ability_blocked(&s, Attack::Wing));
        assert!(rider_ability_blocked(&s, Attack::Stomp));
        assert!(!rider_ability_blocked(&s, Attack::Roar));
        assert!(custom_action_blocked(&s, "saintsdragons:ascend"));
        assert!(!custom_action_blocked(&s, "saintsdragons:accelerate"));
        s.bulldoze = false;
        s.attack = Some(Attack::Leap);
        assert!(custom_action_blocked(&s, "saintsdragons:flex"));
        assert_eq!(rider_cooldown(Attack::Leap), 0);
    }

    #[test]
    fn mounted_roar_distinguishes_flight_from_unsupported_falling() {
        assert_eq!(rider_roar_mode(false, || true), Some(false));
        assert_eq!(rider_roar_mode(false, || false), None);
        assert_eq!(
            rider_roar_mode(true, || panic!("flight needs no ground probe")),
            Some(true)
        );
    }

    #[test]
    fn mounted_flex_rejects_flight_even_with_ground_contact() {
        assert!(rider_flex_grounded(true, false, None));
        assert!(!rider_flex_grounded(true, true, None));
        assert!(!rider_flex_grounded(false, false, None));
        for clip in ["takeoff", "landing", "landed"] {
            assert!(!rider_flex_grounded(true, false, Some(clip)));
        }
    }

    #[test]
    fn rider_melee_binding_matches_phase_and_flight() {
        assert_eq!(mounted_melee(false, false, false), Attack::Bite);
        assert_eq!(mounted_melee(false, true, false), Attack::Slam);
        assert_eq!(mounted_melee(true, false, false), Attack::Wing);
        assert_eq!(mounted_melee(true, true, false), Attack::Stomp);
        assert_eq!(mounted_melee(true, true, true), Attack::Bite);
    }

    #[test]
    fn ignivorus_flight_uses_primary_melee_even_with_stale_mode() {
        assert_eq!(mounted_melee(false, true, true), Attack::Bite);
    }

    #[test]
    fn taming_clears_pending_phase_without_consuming_ultimate_history() {
        let mut s = State {
            phase_two: true,
            phase_ready: 55,
            ultimate_used: true,
            wild_phase_target: Some(4),
            skyfall_wait_landing: true,
            skyfall_idle_until: Some(100),
            skyfall_transition: true,
            ..Default::default()
        };
        s.clear_wild_phase_for_taming();
        assert!(!s.phase_two && s.ultimate_used && !s.skyfall_transition);
        assert!(!s.skyfall_wait_landing && s.skyfall_idle_until.is_none());
        assert!(s.wild_phase_target.is_none());
        assert_eq!(s.phase_ready, 0);
    }

    #[test]
    fn rider_lock_discards_latched_vertical_and_acceleration_inputs() {
        let mut s = State {
            ascend: true,
            descend: true,
            accelerate: true,
            ..Default::default()
        };
        s.clear_rider_input();
        assert!(!s.ascend && !s.descend && !s.accelerate);
    }

    #[test]
    fn ignivorus_fire_immunity_excludes_fall_damage() {
        for damage in [
            "minecraft:in_fire",
            "minecraft:on_fire",
            "minecraft:lava",
            "minecraft:hot_floor",
        ] {
            assert!(fire_immune(damage));
        }
        assert!(!fire_immune("minecraft:fall"));
        assert!(!fire_immune("minecraft:generic_kill"));
    }
    #[test]
    fn released_entity_breath_thresholds_and_leap_clock() {
        assert!((BREATH_DEPLETED_USED - 237.6).abs() < 0.001);
        assert!((BREATH_REARM_USED - 192.0).abs() < 0.001);
        assert_eq!(Attack::Leap.duration(0), 48);
        assert_eq!(Attack::Leap.cooldown(), 140);
    }
    #[test]
    fn breath_emits_on_exhaustion_tick_but_not_afterward() {
        let mut s = State {
            breath_used: 236.0,
            ..Default::default()
        };
        assert!(s.drain_breath());
        assert!(!s.breath_depleted);
        assert!(s.drain_breath());
        assert!(!s.breath_depleted);
        assert!(s.drain_breath());
        assert!(s.drain_breath());
        assert!(s.breath_depleted);
        assert!(!s.drain_breath());
        assert!((s.breath_used - 240.0).abs() < 0.001);
        s.breath_used = 239.0;
        assert!(!s.drain_breath());
        assert!((s.breath_used - 239.0).abs() < 0.001);
    }
    #[test]
    fn binding_requires_idle_unlocked_dragon() {
        let mut s = State::default();
        assert!(!s.binding_blocked(10));
        s.attack = Some(Attack::Breath);
        assert!(s.binding_blocked(10));
        s.attack = Some(Attack::Bite);
        assert!(s.binding_blocked(10));
        s.attack = None;
        s.locked_until = 20;
        assert!(s.binding_blocked(19));
        assert!(!s.binding_blocked(20));
    }
    #[test]
    fn queued_landing_defers_ranged_flight_for_two_hundred_ticks() {
        let mut s = State::default();
        assert!(s.ranged_flight_ready(10));
        s.queue_phase_landing(10);
        assert!(!s.ranged_flight_ready(210));
        s.skyfall_wait_landing = false;
        assert!(!s.ranged_flight_ready(209));
        assert!(s.ranged_flight_ready(210));
        s.breath_depleted = true;
        assert!(!s.ranged_flight_ready(210));
    }
    #[test]
    fn breath_steers_the_head_without_turning_a_moving_airborne_body() {
        let direction = look_direction(90.0, -30.0);
        let mut view = EntityView {
            on_ground: true,
            ..EntityView::default()
        };
        let (ground, pitch) = breath_facing(view, direction, direction);
        assert_eq!(ground.body_yaw, 6.0);
        assert_eq!(ground.head_yaw, 76.0);
        assert!((pitch + 30.0).abs() < 1e-4);
        view.on_ground = false;
        view.motion[2] = 0.2;
        let (air, _) = breath_facing(view, direction, direction);
        assert_eq!(air.mask, SET_HEAD_YAW);
        assert_eq!(air.head_yaw, 90.0);
    }

    #[test]
    fn mounted_fire_aim_uses_current_clamped_direction() {
        let desired = look_direction(45.0, -30.0);
        assert!(length(sub(clamp_fire_direction(desired, 0.0, 0.0), desired)) < 1e-6);
        let beyond_arc = look_direction(120.0, 0.0);
        assert!(
            length(sub(
                clamp_fire_direction(beyond_arc, 0.0, 0.0),
                forward(70.0)
            )) < 1e-6
        );
    }
    #[test]
    fn opposite_fire_aim_turns_sideways_like_upstream() {
        let result = turn_fire_direction([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
        assert!(length(sub(result, forward(6.0))) < 1e-9);
        let result = turn_fire_direction([0.0, 1.0, 0.0], [0.0, -1.0, 0.0]);
        assert!(
            length(sub(
                result,
                [0.0, 6.0_f64.to_radians().cos(), -6.0_f64.to_radians().sin()]
            )) < 1e-9
        );
    }
    #[test]
    fn lost_fire_shot_holds_recent_aim_until_tracking_expires() {
        let s = State {
            breath_visual_direction: Some([1.0, 0.0, 0.0]),
            breath_visual_tick: 10,
            ..Default::default()
        };
        assert_eq!(
            held_fire_direction(&s, 12, [0.0, 0.0, 1.0]),
            [1.0, 0.0, 0.0]
        );
        assert_eq!(
            held_fire_direction(&s, 13, [0.0, 0.0, 1.0]),
            [0.0, 0.0, 1.0]
        );
    }
    #[test]
    fn untargeted_fire_sweeps_and_resets() {
        let target = sweep_fire_target([0.0; 3], [0.0, 10.0, 30.0], 0, 90.0);
        assert!(length(sub(target, [-0.6, 9.0, 27.0])) < 1e-6);
        let mut s = State {
            fire_target: Some(target),
            fire_time: 2,
            breath_visual_direction: Some([0.0, 0.0, 1.0]),
            ..Default::default()
        };
        s.reset_fire_target();
        assert!(s.fire_target.is_none() && s.breath_visual_direction.is_none());
        assert_eq!(s.fire_time, 0);
    }
    #[test]
    fn fireball_readiness_clamps_aim_and_inflates_target_box() {
        let entry = fireball_entry(
            [0.0; 3],
            [-0.5, -0.5, 9.5],
            [0.5, 0.5, 10.5],
            0.0,
            0.0,
            64.0,
        )
        .unwrap();
        assert!(length(sub(entry, [0.0, 0.0, 8.5])) < 1e-9);
        assert!(
            fireball_entry(
                [0.0; 3],
                [-0.5, -0.5, -10.5],
                [0.5, 0.5, -9.5],
                0.0,
                0.0,
                64.0
            )
            .is_none()
        );
        assert!(
            fireball_entry(
                [0.0; 3],
                [-0.5, -0.5, 64.5],
                [0.5, 0.5, 65.5],
                0.0,
                0.0,
                64.0
            )
            .is_none()
        );
    }
    #[test]
    fn breath_contact_can_coincide_with_the_collider_surface() {
        let origin = [0.75, 0.25, 0.0];
        let direction = [0.0, 0.0, 1.0];
        let max = [1.0, 0.5, 11.0];
        let endpoint = box_entry_distance(origin, direction, [0.0, 0.0, 10.0], max, 10.0).unwrap();
        let early = box_entry_distance(origin, direction, [0.0, 0.0, 9.99], max, 10.0).unwrap();
        assert!(endpoint * endpoint + 1.0e-6 >= 100.0);
        assert!(early * early + 1.0e-6 < 100.0);
        assert!(
            box_entry_distance(origin, direction, [0.0, 0.5, 9.99], [1.0, 1.0, 11.0], 10.0)
                .is_none()
        );
    }
    #[test]
    fn ridden_ground_speed_requires_existing_motion_and_bulldoze_overrides_phase() {
        assert_eq!(ridden_ground_speed(false, true, false, false), 0.25);
        assert_eq!(ridden_ground_speed(false, true, false, true), 0.55);
        assert_eq!(ridden_ground_speed(true, true, false, false), 0.15);
        assert_eq!(ridden_ground_speed(true, true, false, true), 0.32);
        assert_eq!(ridden_ground_speed(true, false, true, false), 0.55);
    }
    #[test]
    fn wing_swipe_and_stomp_share_alternation_and_wing_uses_source_arc() {
        let mut s = State::default();
        start_wing(&mut s, 100);
        assert!(s.wing_right);
        assert_eq!(s.locked_until, 125);
        start_stomp(&mut s);
        assert!(!s.right);
        start_wing(&mut s, 130);
        assert!(s.wing_right);
        start_wing(&mut s, 160);
        assert!(!s.wing_right);
        start_stomp(&mut s);
        assert!(s.right);
        start_stomp(&mut s);
        assert!(!s.right);
        assert!(wing_angle_matches(2.356, true));
        assert!(!wing_angle_matches(2.357, true));
        assert!(wing_angle_matches(-3.0, false));
        assert!(wing_angle_matches(3.0, false));
        assert_eq!(Attack::Wing.cooldown(), 3);
        assert_eq!(Attack::Wing.duration(0), 25);
    }
    #[test]
    fn breath_energy_and_shot_grace_bound_ai_attacks() {
        let mut s = State {
            breath_used: 144.0,
            ..Default::default()
        };
        assert!(s.can_start_ai_breath());
        s.breath_used = 144.1;
        assert!(!s.can_start_ai_breath());
        s.breath_used = 0.0;
        for tick in 0..11 {
            assert!(s.breath_grace(false, true, tick));
        }
        assert!(!s.breath_grace(false, true, 11));
        assert!(s.breath_grace(true, false, 12));
        for tick in 13..32 {
            assert!(s.breath_grace(false, false, tick));
        }
        assert!(!s.breath_grace(false, false, 32));
        assert!(s.breath_grace(true, false, 33));
        for tick in 34..65 {
            assert!(s.breath_grace(false, s.breath_lost_ticks % 2 == 0, tick));
        }
        assert!(!s.breath_grace(false, true, 65));
    }

    #[test]
    fn repeated_breath_assessments_only_consume_grace_once_per_tick() {
        let mut s = State::default();
        for tick in 0..11 {
            assert!(s.breath_grace(false, true, tick));
            assert!(s.breath_grace(false, false, tick));
            assert!(s.breath_grace(true, false, tick));
        }
        assert_eq!(s.breath_blocked_ticks, 11);
        assert_eq!(s.breath_alignment_ticks, 0);
        assert!(!s.breath_grace(false, true, 11));
        assert!(!s.breath_grace(true, false, 11));
        assert!(s.breath_grace(true, false, 12));
    }
    #[test]
    fn breath_readiness_uses_mouth_range_and_covered_target_edge() {
        let origin = [0., 0., 0.];
        let direction = [0., 0., 1.];
        let (aligned, contact) =
            breath_contact(origin, direction, [7., -1., 30.], [10., 1., 32.], 81.6).unwrap();
        assert!(aligned);
        assert_eq!(contact, [7., 0., 31.]);
        assert!(
            !breath_contact(origin, direction, [9., -1., 30.], [10., 1., 32.], 81.6)
                .unwrap()
                .0
        );
        assert!(breath_contact(origin, direction, [-1., -1., 81.7], [1., 1., 83.], 81.6).is_none());
        assert!(
            breath_contact(origin, direction, [-1., -1., 81.7], [1., 1., 83.], 96.)
                .unwrap()
                .0
        );
        assert!(
            !breath_contact(origin, direction, [-1., -1., -10.], [1., 1., -8.], 96.)
                .unwrap()
                .0
        );
    }
    #[test]
    fn phase_gates_melee_and_charge() {
        let mut s = State::default();
        assert_eq!(
            choose(&s, 1.0, 0.0, 1.0, true, 0, [false; 2], [1.0; 2]),
            Some(Attack::Slam)
        );
        assert_eq!(
            choose(&s, 5.0, 0.0, 1.0, true, 0, [false; 2], [1.0; 2]),
            Some(Attack::Bite)
        );
        s.phase_two = true;
        assert_eq!(
            choose(&s, 1.0, 0.0, 1.0, true, 0, [false; 2], [1.0; 2]),
            Some(Attack::Stomp)
        );
        assert_eq!(charge_multiplier(24), 1.0);
        assert_eq!(charge_multiplier(25), 1.5);
        assert_eq!(charge_multiplier(50), 2.0);
    }

    #[test]
    fn ground_sweeps_require_ground_and_combine_ai_and_ability_cooldowns() {
        let mut s = State::default();
        assert_eq!(
            choose(&s, 1.0, 0.0, 1.0, false, 0, [false; 2], [1.0; 2]),
            Some(Attack::Bite)
        );
        s.phase_two = true;
        assert_eq!(
            choose(&s, 1.0, 0.0, 1.0, false, 0, [false; 2], [1.0; 2]),
            None
        );
        for (attack, cadence, ready) in [
            (Attack::Wing, 30, 130),
            (Attack::Stomp, 35, 135),
            (Attack::Slam, 35, 150),
        ] {
            let mut state = State::default();
            state.record_ground_melee(attack, 100);
            assert_eq!(state.next_decision, 100 + cadence);
            state.finish_ai_cooldown(attack, 100 + i64::from(attack.duration(0)));
            assert_eq!(state.ready[attack.index()], ready);
            assert_eq!(i64::from(attack.cooldown()), rider_cooldown(attack));
        }
    }

    #[test]
    fn combat_state_round_trips() {
        let state = State {
            attack: Some(Attack::Skyfall),
            last: Some(Attack::Skyfall),
            age: 125,
            hit: vec![42],
            ..Default::default()
        };
        let decoded: State = fastnbt::from_bytes(&fastnbt::to_bytes(&state).unwrap()).unwrap();
        assert_eq!(decoded.attack, state.attack);
        assert_eq!(decoded.age, 125);
        assert_eq!(decoded.hit, vec![42]);
        assert_eq!(decoded.previous, None);
        let _: State = fastnbt::from_bytes(&fastnbt::to_bytes(&State::default()).unwrap()).unwrap();
    }

    #[test]
    fn rider_charge_and_cooldowns() {
        assert!(!primary_is_hold(3));
        assert!(primary_is_hold(4));
        assert_eq!(charge_multiplier(1), 1.0);
        assert_eq!(charge_multiplier(25), 1.5);
        assert_eq!(charge_multiplier(50), 2.0);
        assert_eq!(Attack::Fireball.duration(95), 110);
        assert_eq!(rider_cooldown(Attack::Fireball), 20);
        assert_eq!(rider_cooldown(Attack::Breath), 40);
        assert_eq!(rider_cooldown(Attack::Skyfall), 0);
        let s = State {
            rider: Some(23),
            primary_since: Some(42),
            attack: Some(Attack::Fireball),
            releasing: true,
            charge: 50,
            breath_used: 15.0,
            phase_two: true,
            bulldoze_hits: vec![BulldozeHit { id: 19, until: 300 }],
            ..Default::default()
        };
        let back: State = fastnbt::from_bytes(&fastnbt::to_bytes(&s).unwrap()).unwrap();
        assert_eq!(back.rider, Some(23));
        assert_eq!(back.primary_since, Some(42));
        assert!(back.releasing);
        assert_eq!(back.charge, 50);
        assert!(back.phase_two);
        assert_eq!(back.bulldoze_hits[0].until, 300);
        let aim = look_direction(90.0, -30.0);
        assert!((aim[0] + 3.0_f64.sqrt() / 2.0).abs() < 1e-6);
        assert!((aim[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn fireball_animation_waits_for_charge_and_preserves_release_level() {
        let mut s = State {
            charge: 95,
            ..Default::default()
        };
        for (age, expected) in [
            (0, None),
            (2, None),
            (3, Some("fireball_level1_charge")),
            (24, Some("fireball_level1_charge")),
            (25, Some("fireball_level2_charge")),
            (49, Some("fireball_level2_charge")),
            (50, Some("fireball_level3_charge")),
        ] {
            s.age = age;
            assert_eq!(fireball_animation(&s), expected);
        }
        s.charge = 24;
        s.age = 39;
        s.releasing = true;
        assert_eq!(fireball_animation(&s), Some("fireball_level1_shoot"));
    }

    #[test]
    fn charged_fireball_delays_gravity_by_distance() {
        let velocity = [5.0, 0.0, 0.0];
        for (multiplier, distance) in [(1.0, 25.0), (1.5, 50.0), (2.0, 85.0)] {
            assert_eq!(shot_motion(velocity, distance - 0.1, multiplier), velocity);
            assert_eq!(
                shot_motion(velocity, distance, multiplier),
                [5.0, -0.01, 0.0]
            );
        }
    }

    #[test]
    fn fireball_prediction_compensates_for_delayed_gravity_and_motion() {
        let shot =
            fireball_solution([0.0; 3], 1.0, |ticks| Some([100.0, 0.0, ticks * 0.2])).unwrap();
        let displacement = fireball_steps(shot.direction, shot.ticks, 1.0).fold([0.0; 3], add);
        assert!(shot.direction[1] > 0.0);
        assert!((displacement[1]).abs() < 0.02);
        assert!((displacement[2] - shot.ticks * 0.2).abs() < 0.02);
        assert!(fireball_solution([0.0; 3], 1.0, |_| Some([200.0, 0.0, 0.0])).is_none());
        assert!(fireball_solution([0.0; 3], 1.0, |_| None).is_none());
        assert!(fireball_aligned([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!fireball_aligned([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    }

    #[test]
    fn slam_terrain_ring_counts_match_source() {
        let rings = slam_rings(15.2);
        assert_eq!(rings, [(5, 7, 10, 30), (6, 12, 15, 40), (12, 16, 20, 50)]);
        assert_eq!(rings.iter().map(|r| r.2).sum::<u32>(), 45);
        assert_eq!(rings.iter().map(|r| r.3 * 5).sum::<u32>(), 600);
    }

    #[test]
    fn stomp_terrain_ring_counts_match_source() {
        assert_eq!(STOMP_BLOCK_RINGS, [(12, 16, 20), (8, 11, 15), (4, 7, 10)]);
        assert_eq!(
            STOMP_PARTICLE_RINGS,
            [(4, 8, 30), (8, 12, 50), (12, 18, 70)]
        );
        assert_eq!(STOMP_BLOCK_RINGS.iter().map(|r| r.2).sum::<u32>(), 45);
        assert_eq!(
            STOMP_PARTICLE_RINGS.iter().map(|r| r.2 * 6).sum::<u32>(),
            900
        );
    }
}
