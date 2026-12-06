//! Varasuchus combat tracks and brain from Saint's Dragons 0.9.88.
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, EntityView, SET_BODY_YAW,
        SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::goal_phase,
    mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    player_actions::{ACTION_PRESSED, ACTION_RELEASED},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, abilities, flight, hunger, taming};

pub const TARGET: u64 = 150;
pub const COMBAT: u64 = 151;
const KIND: &str = "saintsdragons:varasuchus";
const DATA: &str = "saintsdragons:varasuchus_combat";
const CADENCE: u64 = 30;
const BARRAGE_HITS: &[u64] = &[2, 8, 14, 20, 24, 30, 36, 41, 46, 51, 61, 71, 78, 82];

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    #[serde(rename = "PhaseTwo")]
    phase_two: bool,
    #[serde(rename = "MeleeMode")]
    horn_mode: bool,
    #[serde(rename = "FeedingCooldownTicks")]
    feeding_cooldown: i32,
}

impl Saved {
    fn start_feeding(&mut self, ticks: u64) -> bool {
        if self.feeding_cooldown > 0 {
            return false;
        }
        self.feeding_cooldown = ticks.min(i32::MAX as u64) as i32;
        true
    }

    fn tick_feeding(&mut self) -> bool {
        if self.feeding_cooldown > 0 {
            self.feeding_cooldown -= 1;
            true
        } else {
            false
        }
    }
}

pub(crate) fn start_eating(mob: Entity<'_>, ticks: u64) -> bool {
    let mut saved = Saved::load(mob);
    if !saved.start_feeding(ticks) {
        return false;
    }
    if ticks > 0 {
        saved.save(mob);
    }
    true
}

#[test]
fn feeding_cooldown_survives_reload_and_advances_on_entity_ticks() {
    let mut saved = Saved::default();
    assert!(saved.start_feeding(50));
    for _ in 0..12 {
        assert!(saved.tick_feeding());
    }
    let mut loaded: Saved = fastnbt::from_bytes(&fastnbt::to_bytes(&saved).unwrap()).unwrap();
    assert_eq!(loaded.feeding_cooldown, 38);
    assert!(!loaded.start_feeding(50));
    for _ in 0..38 {
        assert!(loaded.tick_feeding());
    }
    assert!(loaded.start_feeding(50));
}
impl Saved {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }
    fn save(self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(&self) {
            mob.set_data(DATA, &bytes);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attack {
    Bite,
    Bite2,
    Horn,
    Claw,
    Tail,
    Barrage,
    Shift,
}
impl Attack {
    fn duration(self, wet: bool) -> u64 {
        match self {
            Self::Bite | Self::Bite2 | Self::Horn => 17,
            Self::Claw => 5,
            Self::Tail => 29,
            Self::Barrage => 93,
            Self::Shift => {
                if wet {
                    33
                } else {
                    21
                }
            }
        }
    }
    fn cooldown(self) -> u64 {
        match self {
            Self::Bite | Self::Bite2 => 15,
            Self::Horn | Self::Claw => 3,
            Self::Tail => 5,
            Self::Barrage => 16,
            Self::Shift => 0,
        }
    }
    fn hit(self, tick: u64) -> bool {
        match self {
            Self::Bite | Self::Bite2 => tick == 5,
            Self::Horn => (5..11).contains(&tick),
            Self::Claw => tick == 1,
            Self::Tail => tick == 12,
            Self::Barrage => BARRAGE_HITS.contains(&tick),
            Self::Shift => false,
        }
    }
    fn moving_sound_ticks(self) -> Option<u32> {
        match self {
            Self::Bite | Self::Bite2 | Self::Horn => Some(24),
            Self::Claw => Some(30),
            Self::Tail => Some(50),
            Self::Barrage => Some(140),
            _ => None,
        }
    }
    fn ridden_dimensions(self) -> Option<(f64, f64, f64, f64)> {
        Some(match self {
            Self::Bite => (5.0, 3.0, 1.35, 2.5),
            Self::Bite2 => (6.0, 2.4, 1.55, 2.75),
            Self::Horn => (5.0, 5.0, 5.0, 3.0),
            Self::Claw | Self::Barrage => (6.5, 3.0, 4.0, 2.6),
            Self::Tail => (9.8, 4.0, 7.0, 3.92),
            Self::Shift => return None,
        })
    }
    fn filters_impact_allies(self, ridden: bool) -> bool {
        matches!(self, Self::Bite | Self::Bite2 | Self::Claw | Self::Tail)
            || (self == Self::Barrage && ridden)
    }
    fn damage(self, phase_two: bool) -> f32 {
        match self {
            Self::Bite => crate::dragon_config::damage("varasuchus", "bite_phase1", 15.0),
            Self::Bite2 => crate::dragon_config::damage("varasuchus", "bite_phase2", 25.0),
            Self::Horn => {
                if phase_two {
                    crate::dragon_config::damage("varasuchus", "horn_gore_phase2", 15.8)
                } else {
                    crate::dragon_config::damage("varasuchus", "horn_gore_phase1", 8.0)
                }
            }
            Self::Claw => 12.0,
            Self::Tail => crate::dragon_config::damage("varasuchus", "tail_attack", 8.0),
            Self::Barrage => 15.0,
            Self::Shift => 0.0,
        }
    }
    /// Bite, horn and claw abilities scale from the live attack attribute.
    fn scaled_damage(self, phase_two: bool, hunger: f32, attribute: Option<f64>) -> f32 {
        let mut damage = self.damage(phase_two);
        if let Some(value) = attribute.filter(|v| *v > 0.0) {
            match self {
                Self::Bite | Self::Bite2 | Self::Horn => damage *= (value / 10.0) as f32,
                Self::Claw => damage = (value * 1.2) as f32,
                _ => {}
            }
        }
        damage * hunger
    }
    fn clip(self, phase_two: bool, wet: bool, left: bool) -> &'static str {
        match self {
            Self::Bite => "bite",
            Self::Bite2 => "bite2",
            Self::Horn => "horn_gore",
            Self::Claw => {
                if left {
                    "claw_left"
                } else {
                    "claw_right"
                }
            }
            Self::Tail => {
                if left {
                    "tail_attack_left"
                } else {
                    "tail_attack_right"
                }
            }
            Self::Barrage => "slash_barrage",
            Self::Shift => match (phase_two, wet) {
                (true, true) => "phase2_underwater",
                (true, false) => "phase2",
                (false, true) => "phase1_underwater",
                (false, false) => "phase1",
            },
        }
    }
    fn sound(self, phase_two: bool, wet: bool) -> &'static str {
        match self {
            Self::Bite => "saintsdragons:varasuchus_bite1",
            Self::Bite2 => "saintsdragons:varasuchus_bite2",
            Self::Horn => "saintsdragons:varasuchus_horngore",
            Self::Claw => "saintsdragons:varasuchus_claw",
            Self::Tail => "saintsdragons:varasuchus_tail_attack",
            Self::Barrage => "saintsdragons:varasuchus_slash_barrage",
            Self::Shift => match (phase_two, wet) {
                (true, true) => "saintsdragons:varasuchus_phase2_underwater",
                (true, false) => "saintsdragons:varasuchus_phase2",
                (false, true) => "saintsdragons:varasuchus_phase1_underwater",
                (false, false) => "saintsdragons:varasuchus_phase1",
            },
        }
    }
}
#[derive(Clone, Copy)]
struct Running {
    attack: Attack,
    start: u64,
    end: u64,
    clip: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    Startup(u64),
    Hold(u64),
    Cancel(u64),
    Parry(u64),
}
impl Guard {
    fn can_parry(self, now: u64) -> bool {
        matches!(self, Self::Hold(end) if now < end)
    }
    fn cooldown(self) -> u64 {
        if matches!(self, Self::Parry(_)) {
            300
        } else {
            40
        }
    }
    fn release(self, now: u64) -> Self {
        match self {
            Self::Startup(_) | Self::Hold(_) => Self::Cancel(now + 8),
            _ => self,
        }
    }
    fn advance(self, now: u64) -> Option<Self> {
        match self {
            Self::Startup(end) if now >= end => Some(Self::Hold(end + 383)),
            Self::Hold(end) if now >= end => Some(Self::Cancel(now + 8)),
            Self::Cancel(end) | Self::Parry(end) if now >= end => None,
            _ => Some(self),
        }
    }
    fn clip(self) -> &'static str {
        match self {
            Self::Startup(_) => "tailguard",
            Self::Hold(_) => "tailguard_hold",
            Self::Cancel(_) => "tailguard_cancel",
            Self::Parry(_) => "tailguard_parry",
        }
    }
}
#[derive(Clone, Default)]
struct State {
    active: Option<Running>,
    claw: Option<Running>,
    fast_animation: Option<(&'static str, u64)>,
    horn_hits: Vec<i32>,
    tail_hit_applied: bool,
    barrage_hits_applied: usize,
    bite_recovery_until: u64,
    next: u64,
    ready: [u64; 7],
    last_hurt: Option<i32>,
    next_roost_poll: u64,
    linger: u16,
    water_history: WaterHistory,
    left_claw: bool,
    left_tail: bool,
    committed: bool,
    baby_protection_target: Option<[u8; 16]>,
    rider: Option<i32>,
    guard: Option<Guard>,
    guard_ready: u64,
    flex_end: u64,
    flex_ready: u64,
    ascend: bool,
    descend: bool,
    accelerate: bool,
    key_pitch: bool,
    last_forward: f64,
    last_strafe: f64,
    jump: GroundJump,
    dash: Option<Dash>,
    dash_ready: u64,
    right_dash: bool,
    swim_visual: SwimVisual,
    swimming: bool,
    sitting: SitTransition,
}

#[derive(Clone, Copy, Default)]
struct SitTransition {
    progress: u8,
    transition: Option<(&'static str, u8)>,
}

impl SitTransition {
    fn tick(&mut self, ordered: bool, wet: bool, mounted: bool) {
        if wet || mounted {
            *self = Self::default();
            return;
        }
        if let Some((clip, remaining)) = self.transition {
            self.transition = (remaining > 1).then(|| (clip, remaining - 1));
        }
        if ordered {
            if (self.progress == 0 || self.transition.is_some_and(|(c, _)| c == "sit_up"))
                && !self.transition.is_some_and(|(c, _)| c == "sit_down")
            {
                self.transition = Some(("sit_down", 22));
            }
            self.progress = (self.progress + 1).min(22);
        } else if self.progress > 0 {
            if (self.progress == 22 || self.transition.is_some_and(|(c, _)| c == "sit_down"))
                && !self.transition.is_some_and(|(c, _)| c == "sit_up")
            {
                self.transition = Some(("sit_up", 22));
            }
            self.progress -= 1;
        }
    }

    fn clip(self) -> Option<&'static str> {
        self.transition
            .map(|(clip, _)| clip)
            .or((self.progress > 0).then_some("sit"))
    }
}

pub(crate) fn sit_clip(mob: Entity<'_>) -> Option<&'static str> {
    snapshot(mob)
        .sitting
        .clip()
        .map(|clip| phase_sit_clip(clip, Saved::load(mob).phase_two))
}

fn phase_sit_clip(clip: &'static str, phase_two: bool) -> &'static str {
    match (clip, phase_two) {
        ("sit_down", true) => "sit_down2",
        ("sit_up", true) => "sit_up2",
        _ => clip,
    }
}

#[test]
fn varasuchus_phase_two_sit_animation() {
    assert_eq!(phase_sit_clip("sit_down", true), "sit_down2");
    assert_eq!(phase_sit_clip("sit_up", true), "sit_up2");
    assert_eq!(phase_sit_clip("sit", true), "sit");
    assert_eq!(phase_sit_clip("sit_down", false), "sit_down");
}

pub(crate) fn sitting_transition(mob: Entity<'_>) -> bool {
    snapshot(mob).sitting.transition.is_some()
}

pub(crate) fn seated(mob: Entity<'_>) -> bool {
    snapshot(mob).sitting.progress >= 22
}

pub(crate) fn finish_sleep_sit_up(mob: Entity<'_>) {
    state(mob, |s| s.sitting = SitTransition::default());
}

#[test]
fn varasuchus_sit_transitions_clear_on_water_or_mount() {
    let mut sit = SitTransition::default();
    for _ in 0..22 {
        sit.tick(true, false, false);
        assert_eq!(sit.clip(), Some("sit_down"));
    }
    sit.tick(true, false, false);
    assert_eq!(sit.clip(), Some("sit"));
    for _ in 0..22 {
        sit.tick(false, false, false);
        assert_eq!(sit.clip(), Some("sit_up"));
    }
    sit.tick(false, false, false);
    assert_eq!(sit.clip(), None);
    for (wet, mounted) in [(true, false), (false, true)] {
        sit.tick(true, false, false);
        sit.tick(true, wet, mounted);
        assert_eq!(sit.clip(), None);
        assert_eq!(sit.progress, 0);
    }
}

#[derive(Clone, Copy, Default)]
struct SwimVisual {
    yaw: Option<f32>,
    smooth_yaw: f32,
    turn: i8,
    pitch_state: i8,
    pitch_ticks: u8,
    roll: f32,
    pitch: f32,
    rider_pitch: f32,
}

impl SwimVisual {
    fn rider_pitch(&mut self, raw: f32) {
        self.rider_pitch = if raw == 0.0 {
            0.0
        } else {
            self.rider_pitch * 0.65 + raw * 0.35
        };
        let target = self
            .rider_pitch
            .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        self.pitch += (target - self.pitch) * 0.35;
    }

    fn orientation(
        &mut self,
        yaw: f32,
        swimming: bool,
        locked: bool,
        rider: bool,
        up: bool,
        down: bool,
    ) {
        let previous = self.yaw.replace(yaw).unwrap_or(yaw);
        let delta = (yaw - previous + 180.0).rem_euclid(360.0) - 180.0;
        if !swimming {
            *self = Self {
                yaw: Some(yaw),
                ..Self::default()
            };
            return;
        }
        if rider {
            self.smooth_yaw = self.smooth_yaw * 0.6 + delta * 0.4;
            if self.smooth_yaw > 0.35 {
                self.turn = -1;
            } else if self.smooth_yaw < -0.35 {
                self.turn = 1;
            } else if self.smooth_yaw.abs() < 0.12 {
                self.turn = 0;
            }
            if up || down {
                self.pitch_state = if up { -1 } else { 1 };
                self.pitch_ticks = 6;
            } else if self.pitch_state != 0 {
                if self.pitch_ticks > 0 {
                    self.pitch_ticks -= 1;
                } else {
                    self.pitch_state = 0;
                }
            }
        } else {
            self.smooth_yaw *= 0.5;
            if self.smooth_yaw.abs() < 0.05 {
                self.turn = 0;
            }
            if self.pitch_state != 0 {
                self.pitch_ticks += 1;
                if self.pitch_ticks > 4 {
                    self.pitch_state = 0;
                    self.pitch_ticks = 0;
                }
            } else {
                self.pitch_ticks = 0;
            }
        }
        if locked {
            self.smooth_yaw = 0.0;
            self.roll = 0.0;
            self.pitch = 0.0;
            self.rider_pitch = 0.0;
            return;
        }
        self.smooth_yaw = self.smooth_yaw * 0.6 + delta * 0.4;
        self.roll += ((self.smooth_yaw * 40.0).clamp(-60.0, 60.0) - self.roll) * 0.40;
        if self.roll.abs() < 0.01 {
            self.roll = 0.0;
        }
    }

    fn autonomous_pitch(&mut self, motion: [f64; 3]) {
        let horizontal = motion[0].hypot(motion[2]);
        let target = if horizontal > 0.05 {
            motion[1].atan2(horizontal) as f32
        } else {
            0.0
        };
        self.pitch += (target - self.pitch) * 0.35;
    }
}
#[derive(Clone, Copy, Default)]
struct WaterHistory {
    swim_ticks: u16,
    in_water: u16,
    out_of_water: u16,
}
impl WaterHistory {
    fn wants_water(
        self,
        burning: bool,
        wounded_with_target: bool,
        roll: impl FnOnce() -> u64,
    ) -> bool {
        burning || wounded_with_target || (self.out_of_water > 1000 && roll() < 8)
    }

    fn wants_land(self, owner_ashore: bool, roll: impl FnOnce() -> u64) -> bool {
        owner_ashore || (self.in_water > 1200 && roll() < 8)
    }

    fn tick(&mut self, wet: bool) {
        if wet {
            self.swim_ticks = (self.swim_ticks + 1).min(200);
            self.in_water = (self.in_water + 1).min(1200);
            self.out_of_water = 0;
        } else {
            self.swim_ticks = self.swim_ticks.saturating_sub(1);
            self.out_of_water = (self.out_of_water + 1).min(1200);
            self.in_water = 0;
        }
    }
}

pub(crate) fn prefers_water(mob: Entity<'_>, burning: bool, wounded_with_target: bool) -> bool {
    snapshot(mob)
        .water_history
        .wants_water(burning, wounded_with_target, || crate::ai::random(100))
}

pub(crate) fn prefers_land(mob: Entity<'_>, owner_ashore: bool) -> bool {
    snapshot(mob)
        .water_history
        .wants_land(owner_ashore, || crate::ai::random(100))
}

#[test]
fn water_preferences_match_strict_java_thresholds() {
    let mut history = WaterHistory {
        out_of_water: 1000,
        in_water: 1200,
        ..WaterHistory::default()
    };
    assert!(!history.wants_water(false, false, || 0));
    assert!(history.wants_water(true, false, || 99));
    assert!(history.wants_water(false, true, || 99));
    history.out_of_water += 1;
    assert!(history.wants_water(false, false, || 7));
    assert!(!history.wants_water(false, false, || 8));
    assert!(!history.wants_land(false, || 0));
    assert!(history.wants_land(true, || 99));
    history.in_water += 1;
    assert!(history.wants_land(false, || 7));
    assert!(!history.wants_land(false, || 8));
}
#[derive(Clone, Copy, Default)]
struct GroundJump {
    held: bool,
    started: Option<u64>,
    airborne: u8,
    landed_until: u64,
}
impl GroundJump {
    fn tick(&mut self, now: u64, grounded: bool, wet: bool, allowed: bool, pressed: bool) -> bool {
        if wet {
            *self = Self {
                held: pressed,
                ..Self::default()
            };
            return false;
        }
        if let Some(start) = self.started {
            if !grounded {
                self.airborne = self.airborne.saturating_add(1);
            } else if self.airborne > 0 || now.saturating_sub(start) > 8 {
                if self.airborne >= 2 {
                    // Both phase variants last 0.625 seconds.
                    self.landed_until = now + 13;
                }
                self.started = None;
                self.airborne = 0;
            }
        }
        let jump = pressed && !self.held && grounded && allowed;
        self.held = pressed;
        if jump {
            self.started = Some(now);
            self.airborne = 0;
            self.landed_until = 0;
        }
        jump
    }

    fn clip(self, now: u64, phase_two: bool) -> Option<&'static str> {
        if now < self.landed_until {
            Some(if phase_two {
                "jump_landed2"
            } else {
                "jump_landed"
            })
        } else if self.started.is_some() {
            Some(if phase_two { "jump2" } else { "jump" })
        } else {
            None
        }
    }
}
impl State {
    fn try_parry(&mut self, now: u64) -> bool {
        if self.guard.is_some_and(|g| g.can_parry(now)) {
            self.guard = Some(Guard::Parry(now + 17));
            self.clear_movement_input();
            true
        } else {
            false
        }
    }

    fn finish_guard(&mut self, now: u64) {
        if let Some(guard) = self.guard.take() {
            self.guard_ready = now + guard.cooldown();
        }
    }

    fn take_tail_hit(&mut self, age: u64) -> bool {
        if (12..14).contains(&age) && !self.tail_hit_applied {
            self.tail_hit_applied = true;
            true
        } else {
            false
        }
    }

    fn take_barrage_hits(&mut self, age: u64) -> usize {
        let due = BARRAGE_HITS.partition_point(|&tick| tick <= age);
        let count = due.saturating_sub(self.barrage_hits_applied);
        self.barrage_hits_applied += count;
        count
    }

    fn barrage_active(&self, now: u64) -> bool {
        self.active
            .is_some_and(|r| r.attack == Attack::Barrage && now < r.end)
    }

    fn take_horn_hit(&mut self, id: i32) -> bool {
        if self.horn_hits.contains(&id) {
            return false;
        }
        self.horn_hits.push(id);
        true
    }

    fn running_attack(&self, now: u64) -> Option<Running> {
        self.active
            .filter(|r| now < r.end)
            .or_else(|| self.claw.filter(|r| now < r.end))
    }

    fn movement_trigger(&self, now: u64, phase_two: bool) -> Option<&'static str> {
        self.jump
            .clip(now, phase_two)
            .or_else(|| self.guard.map(Guard::clip))
            .or_else(|| (now < self.flex_end).then_some(if phase_two { "flex2" } else { "flex" }))
            .or_else(|| self.dash.map(|dash| dash.clip))
    }

    fn animation_layers(
        &self,
        now: u64,
        phase_two: bool,
        movement: Option<&'static str>,
        wild_ride: bool,
    ) -> crate::visuals::AnimationLayers {
        let active = self.active.filter(|r| now < r.end);
        crate::visuals::AnimationLayers {
            movement: self
                .movement_trigger(now, phase_two)
                .or_else(|| active.filter(|r| r.attack == Attack::Shift).map(|r| r.clip))
                .or_else(|| {
                    (wild_ride || !self.controls_locked(now))
                        .then_some(movement)
                        .flatten()
                }),
            action: active
                .filter(|r| matches!(r.attack, Attack::Bite | Attack::Bite2 | Attack::Horn))
                .map(|r| r.clip),
            fast_action: self
                .fast_animation
                .filter(|&(_, end)| now < end)
                .map(|(clip, _)| clip),
            ..Default::default()
        }
    }

    fn can_start_attack(&self, attack: Attack, now: u64) -> bool {
        let slot = if attack == Attack::Claw {
            self.claw
        } else {
            self.active
        };
        !self.barrage_active(now)
            && slot.is_none_or(|r| now >= r.end)
            && now >= self.ready[attack as usize]
            && (self.active.is_some_and(|r| now < r.end) || now >= self.bite_recovery_until)
    }

    fn swim_transition(&mut self, swimming: bool, yaw: f32) -> bool {
        if self.swimming == swimming {
            return false;
        }
        self.swimming = swimming;
        if !swimming {
            self.swim_visual = SwimVisual {
                yaw: Some(yaw),
                ..SwimVisual::default()
            };
        }
        true
    }

    fn ambient_blocks(&self, now: u64, wild_ride: bool) -> (bool, bool) {
        (
            self.controls_locked(now) || wild_ride,
            self.running_attack(now).is_some(),
        )
    }

    fn controls_locked(&self, now: u64) -> bool {
        self.guard.is_some()
            || now < self.flex_end
            || self
                .active
                .is_some_and(|r| now < r.end && matches!(r.attack, Attack::Tail | Attack::Shift))
    }

    fn binder_blocked(&self, now: u64) -> bool {
        self.accelerate || self.controls_locked(now)
    }

    fn clear_movement_input(&mut self) {
        self.ascend = false;
        self.descend = false;
        self.accelerate = false;
        self.last_forward = 0.0;
        self.last_strafe = 0.0;
    }

    fn record_rider_input(&mut self, strafe: f64, forward: f64) {
        let deadzone = |v: f64| {
            let v = v.clamp(-1.0, 1.0);
            if v.abs() > 0.02 { v } else { 0.0 }
        };
        self.last_strafe = deadzone(strafe);
        self.last_forward = deadzone(forward);
    }

    fn vertical_input(&mut self, action: &str, down: bool, wet: bool, now: u64) {
        let enabled = down && wet && !self.controls_locked(now);
        match action {
            "ascend" => self.ascend = enabled,
            "descend" => self.descend = enabled,
            _ => {}
        }
    }
}

pub(crate) fn can_bind(mob: Entity<'_>) -> bool {
    mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
        && !snapshot(mob).binder_blocked(tick_count())
}

#[test]
fn varasuchus_binding_requires_unlocked_nonaccelerating_dragon() {
    let mut s = State::default();
    assert!(!s.binder_blocked(10));
    s.accelerate = true;
    assert!(s.binder_blocked(10));
    s.accelerate = false;
    s.flex_end = 11;
    assert!(s.binder_blocked(10));
    assert!(!s.binder_blocked(11));
    s.active = Some(Running {
        attack: Attack::Shift,
        start: 10,
        end: 31,
        clip: "shift",
    });
    assert!(s.binder_blocked(11));
    assert!(!s.binder_blocked(31));
}
#[derive(Clone, Copy)]
struct Dash {
    start: u64,
    end: u64,
    speed: f64,
    phase_two: bool,
    damage_applied: bool,
    clip: &'static str,
}
impl Dash {
    fn take_damage_tick(&mut self, now: u64, ridden: bool) -> bool {
        let due = self.start + if self.phase_two { 18 } else { 32 };
        if ridden && !self.damage_applied && now >= due && now < self.end {
            self.damage_applied = true;
            true
        } else {
            false
        }
    }

    fn horizontal_motion(self, now: u64, yaw: f64) -> [f64; 2] {
        let speed = self.speed * 0.92_f64.powi(now.saturating_sub(self.start) as i32);
        [-yaw.sin() * speed, yaw.cos() * speed]
    }
}
fn dash_steps(x: f64, z: f64, grounded: bool) -> (usize, [f64; 3]) {
    let count = (x.hypot(z) / 0.45).ceil().max(1.0) as usize;
    (
        count,
        [
            x / count as f64,
            if grounded { -0.0001 } else { 0.0 },
            z / count as f64,
        ],
    )
}
// Short-lived ability and targeting timers are kept outside the persisted state.
static STATES: Mutex<Option<HashMap<i32, State>>> = Mutex::new(None);
fn state(mob: Entity<'_>, f: impl FnOnce(&mut State)) {
    let mut all = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    f(all.get_or_insert_default().entry(mob.id()).or_default());
}
fn snapshot(mob: Entity<'_>) -> State {
    let mut copy = State::default();
    state(mob, |s| copy = s.clone());
    copy
}
pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let all = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(s) = all.as_ref().and_then(|all| all.get(&mob.id())) else {
        return serde_json::Value::Null;
    };
    let now = moddedmc_api::tick_count();
    let names = ["bite", "bite2", "horn", "claw", "tail", "barrage", "shift"];
    let cooldowns: std::collections::BTreeMap<_, _> = names
        .into_iter()
        .zip(s.ready.map(|t| t.saturating_sub(now)))
        .collect();
    serde_json::json!({
        "ability":s.running_attack(now).map(|a| a.clip),"age":s.running_attack(now).map(|a| now.saturating_sub(a.start)),
        "cooldowns":cooldowns,"decision":s.next.saturating_sub(now),"guard":s.guard.map(|g| format!("{g:?}")),
        "committed":s.committed,
        "swim_ticks":s.water_history.swim_ticks,"ticks_in_water":s.water_history.in_water,
        "ticks_out_of_water":s.water_history.out_of_water,
        "swim_turn":s.swim_visual.turn,"swim_pitch_state":s.swim_visual.pitch_state,
        "swim_pitch_rad":s.swim_visual.pitch,"swim_roll_deg":s.swim_visual.roll
    })
}
fn clear_shift_shake(world: World<'_>, mob: Entity<'_>, active: Option<Running>) {
    if active.is_some_and(|r| r.attack == Attack::Shift)
        && let Some(effects) = EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 18.0, 0.0, 0, 0.02);
    }
}
fn phase_shift_sound_ticks(phase_two: bool, wet: bool) -> u32 {
    match (phase_two, wet) {
        (true, _) => 60,
        (false, true) => 20,
        (false, false) => 21,
    }
}

fn phase_shift_support_box(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let inset = ((max[0] - min[0]) * 0.08).clamp(0.05, 0.5);
    (
        [min[0] + inset, min[1] - 0.35, min[2] + inset],
        [max[0] - inset, min[1] + 0.05, max[2] - inset],
    )
}

fn can_phase_shift(mob: Entity<'_>, view: EntityView, wet: bool) -> bool {
    wet || (!mob.water_contact().is_some_and(|(_, _, lava)| lava)
        && (view.on_ground
            || mob.body().is_some_and(|body| {
                let (min, max) = phase_shift_support_box(body.min, body.max);
                mob.collision_box_clear(view.position, min, max) == Some(false)
            })))
}
fn begin_ride(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    end_ride_if_changed(world, mob, Some(rider.id()));
    state(mob, |s| {
        if s.rider != Some(rider.id()) {
            s.finish_guard(tick_count());
            s.rider = Some(rider.id());
            s.clear_movement_input();
            s.key_pitch = false;
            s.dash = None;
            s.flex_end = 0;
            s.jump = GroundJump::default();
        }
    });
}
fn interrupt_rider_abilities(s: &mut State, now: u64) -> Option<Running> {
    let active = s.active.take();
    for running in [active, s.claw.take()].into_iter().flatten() {
        if now < running.end {
            s.ready[running.attack as usize] = now + running.attack.cooldown();
            if matches!(running.attack, Attack::Bite | Attack::Bite2) {
                s.bite_recovery_until = now + 10;
            }
        }
    }
    s.fast_animation = None;
    s.horn_hits.clear();
    active
}

fn end_ride_if_changed(world: World<'_>, mob: Entity<'_>, passenger: Option<i32>) {
    let now = tick_count();
    let mut interrupted = None;
    state(mob, |s| {
        if s.rider.is_some() && s.rider != passenger {
            s.rider = None;
            interrupted = interrupt_rider_abilities(s, now);
            s.finish_guard(now);
            s.dash = None;
            s.flex_end = 0;
            s.clear_movement_input();
            s.key_pitch = false;
            s.jump = GroundJump::default();
        }
    });
    clear_shift_shake(world, mob, interrupted);
}
fn sound(world: World<'_>, mob: Entity<'_>, name: &str, volume: f32) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let name = if cfg!(feature = "original-assets") {
            name
        } else {
            "entity.ender_dragon.growl"
        };
        effects.play_sound(world, view.position, name, SOUND_NEUTRAL, volume, 1.0);
    }
}
fn attack_for(action: &str, saved: Saved, in_water: bool) -> Option<Attack> {
    match action {
        "attack" => Some(if saved.horn_mode {
            Attack::Horn
        } else if saved.phase_two {
            Attack::Bite2
        } else {
            Attack::Bite
        }),
        "ability_primary" if saved.phase_two => Some(Attack::Barrage),
        "ability_secondary" => Some(Attack::Shift),
        "ability_tertiary" if saved.phase_two => Some(Attack::Claw),
        "ability_tertiary" if !in_water => Some(Attack::Tail),
        _ => None,
    }
}
/// Varasuchus rider bindings. Only the controlling, tame owner may issue them.
pub fn rider_action(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>, action: &str, phase: u8) {
    let (Some(mobs), Some(view)) = (MOBS.get(), mob.view()) else {
        return;
    };
    if !taming::is_owner(mob, rider)
        || crate::eggs::is_juvenile(mob)
        || mobs.passengers(mob).first() != Some(&rider.id())
    {
        return;
    }
    begin_ride(world, mob, rider);
    let action = match action {
        "moddedmc:mounted_attack" => "attack",
        "moddedmc:double_tap/forward" => "double_tap_forward",
        _ => action.strip_prefix("saintsdragons:").unwrap_or(action),
    };
    let now = tick_count();
    let saved = Saved::load(mob);
    let in_water = wet(world, mob, view.position);
    if action == "moddedmc:mounted_use" {
        state(mob, |s| s.key_pitch = phase != ACTION_RELEASED);
        return;
    }
    if matches!(action, "ascend" | "descend" | "accelerate") {
        let down = phase != ACTION_RELEASED;
        state(mob, |s| {
            if action == "accelerate" {
                s.accelerate = down
                    && !s.controls_locked(now)
                    && !s
                        .active
                        .is_some_and(|r| r.attack == Attack::Barrage && now < r.end);
            } else {
                s.vertical_input(action, down, in_water, now);
            }
        });
        return;
    }
    if action == "ability_primary" && phase == ACTION_RELEASED {
        let mut released = false;
        state(mob, |s| {
            if let Some(guard) = s.guard {
                let next = guard.release(now);
                released = next != guard;
                s.guard = Some(next);
            }
        });
        if released {
            lock_guard_motion(world, mob);
        }
        return;
    }
    if phase != ACTION_PRESSED {
        return;
    }
    let s = snapshot(mob);
    let requested = attack_for(action, saved, in_water);
    if s.controls_locked(now)
        || (requested != Some(Attack::Claw) && s.active.is_some_and(|r| now < r.end))
        || (requested.is_none() && s.claw.is_some_and(|r| now < r.end))
        || s.dash.is_some()
    {
        return;
    }
    match action {
        "toggle_melee" => {
            Saved {
                horn_mode: !saved.horn_mode,
                ..saved
            }
            .save(mob);
        }
        "ability_primary" if !saved.phase_two && now >= s.guard_ready => {
            state(mob, |s| s.guard = Some(Guard::Startup(now + 17)));
            lock_guard_motion(world, mob);
            sound(world, mob, "saintsdragons:varasuchus_guarding", 1.2);
        }
        "flex"
            if view.on_ground
                && !in_water
                && now >= s.flex_ready
                && taming::order_name(mob) != "stay"
                && crate::roost::sleep_clip(mob.id()).is_none() =>
        {
            let end = now + if saved.phase_two { 140 } else { 70 };
            state(mob, |s| {
                s.flex_end = end;
                s.flex_ready = now + 60;
                s.clear_movement_input();
            });
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
                crate::senses::set_combat_target(ai, world, mob, None);
            }
            sound(
                world,
                mob,
                if saved.phase_two {
                    "saintsdragons:varasuchus_flex2"
                } else {
                    "saintsdragons:varasuchus_flex"
                },
                2.0,
            );
        }
        "double_tap_forward" => start_dash(world, mob, saved.phase_two, in_water),
        _ => {
            if let Some(attack) = requested
                && s.can_start_attack(attack, now)
                && (attack != Attack::Shift || can_phase_shift(mob, view, in_water))
            {
                let phase_two = if attack == Attack::Shift {
                    !saved.phase_two
                } else {
                    saved.phase_two
                };
                start(world, mob, attack, phase_two, in_water);
            }
        }
    }
}
fn start_dash(world: World<'_>, mob: Entity<'_>, phase_two: bool, in_water: bool) {
    if mob.view().is_none() {
        return;
    }
    let now = tick_count();
    let s = snapshot(mob);
    if in_water
        || s.dash.is_some()
        || now < s.dash_ready
        || s.guard.is_some()
        || now < s.flex_end
        || s.running_attack(now).is_some()
    {
        return;
    }
    let (duration, cooldown, speed) = dash_parameters(phase_two);
    state(mob, |s| {
        if phase_two {
            s.right_dash = !s.right_dash;
        }
        s.dash = Some(Dash {
            start: now,
            end: now + duration,
            speed,
            phase_two,
            damage_applied: false,
            clip: if !phase_two {
                "tail_swipe_left"
            } else if s.right_dash {
                "phase2_dash_right"
            } else {
                "phase2_dash_left"
            },
        });
        s.dash_ready = now + cooldown;
    });
    if phase_two && cfg!(feature = "original-assets") {
        if let Some(effects) = EFFECTS.get() {
            effects.start_entity_audio(
                world,
                mob.id(),
                "saintsdragons:varasuchus_phase2_dash",
                SOUND_NEUTRAL,
                1.0,
                1.0,
                duration as u32,
                false,
            );
        }
    } else if cfg!(feature = "original-assets") {
        crate::audio::moving(world, mob, "saintsdragons:varasuchus_tail_swipe", 1.0, 1.0);
    } else {
        sound(world, mob, "saintsdragons:varasuchus_tail_swipe", 1.0);
    }
}
fn dash_parameters(phase_two: bool) -> (u64, u64, f64) {
    let (duration, cooldown) = if phase_two { (33, 38) } else { (47, 60) };
    let speed = 26.0 * (1.0 - 0.92) / (1.0 - 0.92_f64.powi(duration as i32));
    (duration, cooldown, speed)
}
fn dash_damage_profile(phase_two: bool) -> (&'static str, f32) {
    if phase_two {
        ("dash_claw", 16.0)
    } else {
        ("dash_tail_swipe", 14.0)
    }
}
fn dash_hit(world: World<'_>, mob: Entity<'_>, phase_two: bool) {
    let (Some(ai), Some(entities), Some(view), Some(body)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), mob.body())
    else {
        return;
    };
    let center: [f64; 3] = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    for id in entities.entities_in(
        world,
        center.map(|x| x - 8.0),
        center.map(|x| x + 8.0),
        mob.id(),
    ) {
        entities.with_entity(world, id, |e| {
            if !enemy(world, mob, e) {
                return;
            }
            let (key, fallback) = dash_damage_profile(phase_two);
            ai.attack(
                world,
                mob,
                id,
                crate::dragon_config::damage("varasuchus", key, fallback),
            );
            if !phase_two && let Some(other) = e.view() {
                let d = flight::offset(other.position, view.position);
                let n = flight::length_squared(d).sqrt().max(0.0001);
                e.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [
                        other.motion[0] + 2.0 * d[0] / n,
                        other.motion[1] + 0.8,
                        other.motion[2] + 2.0 * d[2] / n,
                    ],
                    ..EntityChange::default()
                });
            }
        });
    }
}
fn lock_guard_motion(world: World<'_>, mob: Entity<'_>) {
    state(mob, State::clear_movement_input);
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..EntityChange::default()
    });
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
        crate::senses::set_combat_target(ai, world, mob, None);
    }
}

fn parry_in_range(from: [f64; 3], to: [f64; 3]) -> bool {
    flight::length_squared(flight::offset(from, to)) <= 64.0
}

fn parry_motion(motion: [f64; 3], mut delta: [f64; 3], yaw: f32, pitch: f32) -> [f64; 3] {
    if flight::length_squared(delta) < 0.0001 {
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        let (ps, pc) = f64::from(pitch).to_radians().sin_cos();
        delta = [-sin * pc, -ps, cos * pc];
    }
    let n = flight::length_squared(delta).sqrt();
    [
        motion[0] + delta[0] / n * 1.5,
        motion[1] + 0.35,
        motion[2] + delta[2] / n * 1.5,
    ]
}

/// VarasuchusTailguardAbility.tryParry: the causing living entity must be within
/// eight blocks. Change the state before retaliating, since attack callbacks may reenter.
pub fn parry(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return false;
    };
    let now = tick_count();
    let s = snapshot(mob);
    if !s.guard.is_some_and(|g| g.can_parry(now)) {
        return false;
    }
    let Some((attacker, _)) = ai.damage_source() else {
        return false;
    };
    if !entities
        .with_entity(world, attacker, |e| {
            e.id() != mob.id()
                && !abilities::impact_ally(world, mob, e)
                && e.view().is_some_and(|v| {
                    v.kind & ENTITY_LIVING != 0 && parry_in_range(v.position, view.position)
                })
        })
        .unwrap_or(false)
    {
        return false;
    }
    let mut parried = false;
    state(mob, |s| parried = s.try_parry(now));
    if !parried {
        return false;
    }
    lock_guard_motion(world, mob);
    sound(world, mob, "saintsdragons:varasuchus_parry", 1.4);
    let rider = MOBS.get().and_then(|mobs| {
        mobs.passengers(mob).first().copied().filter(|&id| {
            entities
                .with_entity(world, id, |e| taming::is_owner(mob, e))
                .unwrap_or(false)
        })
    });
    let ids = if rider.is_some() {
        let Some(body) = mob.body() else { return true };
        entities.entities_in(
            world,
            [body.min[0] - 6.5, body.min[1] - 3.0, body.min[2] - 6.5],
            [body.max[0] + 6.5, body.max[1] + 3.0, body.max[2] + 6.5],
            mob.id(),
        )
    } else {
        vec![attacker]
    };
    for id in ids {
        entities.with_entity(world, id, |e| {
            let Some(other) = e.view() else {
                return;
            };
            if other.kind & ENTITY_LIVING == 0
                || e.flags() & ENTITY_ALIVE == 0
                || (rider.is_some()
                    && (id == mob.id()
                        || Some(id) == rider
                        || !e.is_attackable().unwrap_or(true)
                        || abilities::impact_ally(world, mob, e)))
            {
                return;
            }
            ai.attack(
                world,
                mob,
                id,
                crate::dragon_config::damage("varasuchus", "tailguard_parry", 10.0)
                    * hunger::melee_multiplier(mob),
            );
            let current = e.view().unwrap_or(other);
            e.change(&EntityChange {
                mask: SET_MOTION,
                motion: parry_motion(
                    current.motion,
                    flight::offset(current.position, view.position),
                    view.yaw,
                    view.pitch,
                ),
                ..EntityChange::default()
            });
        });
    }
    true
}
/// Rider movement and ability ticks run in the existing ride-or-sit goal.
pub fn ride(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    let (Some(mobs), Some(view), Some(look), Some(input)) =
        (MOBS.get(), mob.view(), rider.view(), rider.body())
    else {
        return;
    };
    begin_ride(world, mob, rider);
    rider_breathing(rider);
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let now = tick_count();
    let in_water = wet(world, mob, view.position);
    let keys = mobs.player_input(rider).unwrap_or(0);
    let space_down = keys & PLAYER_INPUT_JUMP != 0;
    let mut s = snapshot(mob);
    if let Some(g) = s.guard {
        state(mob, |s| {
            if let Some(next) = g.advance(now) {
                s.guard = Some(next);
            } else {
                s.finish_guard(now);
            }
        });
    }
    s = snapshot(mob);
    let locked = s.controls_locked(now);
    if locked || !in_water {
        state(mob, |s| {
            if locked {
                s.clear_movement_input();
            } else {
                s.ascend = false;
                s.descend = false;
            }
        });
    }
    let facing = rider_yaw(view.yaw, look.yaw, locked);
    let yaw = f64::from(facing).to_radians();
    let (strafe, forward) = rider_inputs(input.input[0], input.input[2], in_water);
    let mut jump = false;
    state(mob, |s| {
        if s.dash.is_some_and(|d| now >= d.end) {
            s.dash = None;
        }
        if !locked {
            s.record_rider_input(strafe, forward);
        }
        if s.active
            .is_some_and(|r| r.attack == Attack::Barrage && now < r.end)
        {
            s.accelerate = false;
        }
        jump = s.jump.tick(
            now,
            view.on_ground,
            in_water,
            !locked && s.dash.is_none(),
            space_down,
        );
    });
    s = snapshot(mob);
    let barrage = s
        .active
        .is_some_and(|r| r.attack == Attack::Barrage && now < r.end);
    let accelerating = !barrage && (s.accelerate || keys & PLAYER_INPUT_SPRINT != 0);
    let happiness = taming::happiness(mob).unwrap_or(100);
    let multiplier = match happiness {
        61.. => 1.0,
        ..=30 => 0.5,
        _ => 0.5 + 0.5 * f64::from(happiness - 30) / 30.0,
    };
    let motion = if let Some(dash) = s.dash {
        let mut hit = false;
        state(mob, |s| {
            hit = s
                .dash
                .as_mut()
                .is_some_and(|d| d.take_damage_tick(now, true));
        });
        if hit {
            dash_hit(world, mob, dash.phase_two);
        }
        let [x, z] = dash.horizontal_motion(now, yaw);
        let grounded =
            view.on_ground && !in_water && !mob.water_contact().is_some_and(|(_, _, lava)| lava);
        let (count, step) = dash_steps(x, z, grounded);
        for _ in 0..count {
            mob.move_by(step);
        }
        [0.0, mob.view().map_or(view.motion[1], |v| v.motion[1]), 0.0]
    } else if locked {
        [0.0; 3]
    } else if in_water {
        let up = s.ascend || space_down;
        let speed = crate::dragon_config::extra("varasuchus", "swim_speed", 1.45).max(0.0)
            * if accelerating { 1.6 } else { 1.0 };
        let pitch =
            f64::from(rider_swim_pitch(s.key_pitch, up, s.descend, look.pitch)).to_radians();
        state(mob, |s| {
            let raw = swim_visual_target(
                s.key_pitch,
                up,
                s.descend,
                look.pitch,
                input.input[0].abs() > 0.01 || input.input[2].abs() > 0.01,
            );
            s.swim_visual.rider_pitch(raw);
        });
        let f = forward;
        let desired = [
            -yaw.sin() * pitch.cos() * f + yaw.cos() * strafe * 0.5,
            -pitch.sin() * f * 1.2,
            yaw.cos() * pitch.cos() * f + yaw.sin() * strafe * 0.5,
        ];
        let len = flight::length_squared(desired).sqrt();
        let desired = if (forward.abs() > 0.01 || strafe.abs() > 0.01) && len > 0.01 {
            desired.map(|d| d / len * speed)
        } else {
            [0.0, view.motion[1] * 0.9, 0.0]
        };
        let mut result = std::array::from_fn(|i| {
            (view.motion[i] + (desired[i] - view.motion[i]) * 0.28)
                * if i == 1 { 0.96 } else { 0.94 }
        });
        if up {
            result[1] = (result[1] + 0.12 * speed).min(speed * 0.8);
        } else if s.descend {
            result[1] = (result[1] - 0.12 * speed).max(-speed * 0.8);
        }
        result
    } else {
        let speed = if accelerating { 0.30 } else { 0.15 } * multiplier;
        let f = forward;
        [
            (strafe * yaw.cos() - f * yaw.sin()) * speed
                - if jump && f > 0.0 {
                    yaw.sin() * 0.4
                } else {
                    0.0
                },
            if jump { 1.0 } else { view.motion[1] },
            (strafe * yaw.sin() + f * yaw.cos()) * speed
                + if jump && f > 0.0 {
                    yaw.cos() * 0.4
                } else {
                    0.0
                },
        ]
    };
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw: facing,
        body_yaw: facing,
        head_yaw: facing,
        ..EntityChange::default()
    });
    rider.reset_fall_distance();
    mob.reset_fall_distance();
    mob.set_pitch(0.0);
}

fn rider_yaw(current: f32, rider: f32, locked: bool) -> f32 {
    if locked {
        rider
    } else {
        current + ((rider - current + 180.0).rem_euclid(360.0) - 180.0) * 0.28
    }
}

fn rider_inputs(strafe: f64, forward: f64, wet: bool) -> (f64, f64) {
    let reverse = if forward < 0.0 { 0.5 } else { 1.0 };
    if wet {
        (strafe * 0.6, forward * reverse)
    } else {
        (strafe * 0.5, forward * 0.9 * reverse)
    }
}

pub(crate) fn rider_breathing(rider: Entity<'_>) {
    rider.add_effect("minecraft:water_breathing", 220, 0, true, false);
}
fn rider_swim_pitch(key_mode: bool, up: bool, down: bool, mouse: f32) -> f32 {
    if !key_mode {
        mouse
    } else if up {
        -25.0
    } else if down {
        25.0
    } else {
        0.0
    }
}

fn swim_visual_target(key_mode: bool, up: bool, down: bool, mouse: f32, moving: bool) -> f32 {
    if key_mode || moving {
        (-rider_swim_pitch(key_mode, up, down, mouse).to_radians())
            .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2)
    } else {
        0.0
    }
}

fn swimming_moving(mounted: bool, input: [f64; 2], motion: [f64; 3], navigating: bool) -> bool {
    navigating
        || (mounted && input.iter().any(|v| v.abs() > 0.03))
        || motion[0].powi(2) + motion[2].powi(2) > 0.0025
}

pub(crate) fn swimming_clip(mob: Entity<'_>, view: EntityView) -> &'static str {
    let s = snapshot(mob);
    let mounted = MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
    let input = [s.last_forward, s.last_strafe];
    let navigating = MOB_AI.get().is_some_and(|ai| ai.navigating(mob))
        || crate::flight_route::swim_moving(mob.id(), tick_count());
    let moving = swimming_moving(mounted, input, view.motion, navigating);
    if moving { "swim_move" } else { "swim_idle" }
}

#[test]
fn swim_movement_uses_java_navigation_rider_input_and_horizontal_speed() {
    assert!(swimming_moving(false, [0.0; 2], [0.0; 3], true));
    assert!(swimming_moving(true, [0.0; 2], [0.0; 3], true));
    assert!(swimming_moving(true, [0.031, 0.0], [0.0; 3], false));
    assert!(!swimming_moving(true, [0.03, 0.0], [0.0; 3], false));
    for mounted in [false, true] {
        assert!(!swimming_moving(mounted, [0.0; 2], [0.0, 1.0, 0.0], false));
        assert!(!swimming_moving(
            mounted,
            [0.0; 2],
            [0.049, 1.0, 0.0],
            false
        ));
        assert!(swimming_moving(mounted, [0.0; 2], [0.051, 0.0, 0.0], false));
    }
    assert!(!swimming_moving(false, [0.0, 1.0], [0.0; 3], false));
}

#[test]
fn swim_exit_clears_stale_orientation() {
    let mut state = State::default();
    assert!(state.swim_transition(true, 0.0));
    state.swim_visual.pitch = 0.5;
    assert!(!state.swim_transition(true, 0.0));
    assert!(state.swim_transition(false, 90.0));
    assert!(state.swim_visual.pitch.abs() < 1e-6);
    assert!((state.swim_visual.yaw.unwrap() - 90.0).abs() < 1e-6);
}

pub(crate) fn visual_angles(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> (f64, f64, f64) {
    let swimming = wet(world, mob, view.position);
    let mobs = MOBS.get();
    let passenger = mobs.and_then(|mobs| mobs.passengers(mob).first().copied());
    let player = passenger.and_then(|id| {
        ENTITIES
            .get()?
            .with_entity(world, id, |other| {
                let look = other.view()?;
                (look.kind & ENTITY_PLAYER != 0).then(|| {
                    let keys = mobs.and_then(|mobs| mobs.player_input(other)).unwrap_or(0);
                    (
                        look.pitch,
                        taming::is_owner(mob, other),
                        keys & PLAYER_INPUT_JUMP != 0,
                    )
                })
            })
            .flatten()
    });
    let mut pitch = 0.0;
    state(mob, |s| {
        let locked = s.controls_locked(tick_count());
        let up = s.ascend || player.is_some_and(|(_, _, space_down)| space_down);
        s.swim_visual.orientation(
            view.yaw,
            swimming,
            locked,
            player.is_some_and(|(_, owner, _)| owner),
            up,
            s.descend,
        );
        if swimming && !locked {
            if let Some((mouse, _, _)) = player {
                let raw = swim_visual_target(
                    s.key_pitch,
                    up,
                    s.descend,
                    mouse,
                    s.last_forward.abs() > 0.01 || s.last_strafe.abs() > 0.01,
                );
                s.swim_visual.rider_pitch(raw);
            } else if passenger.is_none() {
                s.swim_visual.autonomous_pitch(view.motion);
            }
        }
        // Item display coordinates pitch downward with a positive X rotation.
        // Java's heightController bone uses the opposite convention.
        pitch = -f64::from(s.swim_visual.pitch);
    });
    (pitch, 0.0, 0.0)
}

#[test]
fn swim_orientation_tracks_turn_pitch_hold_and_resets() {
    let mut visual = SwimVisual::default();
    visual.orientation(0.0, true, false, true, false, false);
    visual.orientation(1.0, true, false, true, true, false);
    assert_eq!(visual.turn, -1);
    assert_eq!(visual.pitch_state, -1);
    assert!((visual.roll - 10.24).abs() < 1e-4);
    for _ in 0..6 {
        visual.orientation(1.0, true, false, true, false, false);
    }
    assert_eq!(visual.pitch_state, -1);
    visual.orientation(1.0, true, false, true, false, false);
    assert_eq!(visual.pitch_state, 0);
    let raw = swim_visual_target(true, true, false, 90.0, false);
    assert!((raw - 25_f32.to_radians()).abs() < 1e-6);
    visual.rider_pitch(raw);
    assert!((visual.pitch - raw * 0.35 * 0.35).abs() < 1e-6);
    visual.rider_pitch(0.0);
    assert!(visual.rider_pitch.abs() < 1e-6);
    visual.orientation(1.0, false, false, false, false, false);
    assert!(visual.pitch.abs() < 1e-6);
    assert!(visual.roll.abs() < 1e-6);
    visual.autonomous_pitch([0.1, 0.1, 0.0]);
    assert!((visual.pitch - std::f32::consts::FRAC_PI_4 * 0.35).abs() < 1e-6);
}
pub fn forget(id: i32) {
    if let Some(states) = STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        states.remove(&id);
    }
}
pub(crate) fn wet(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    mob.water_contact().map_or_else(
        || {
            matches!(
                world.fluid_id(flight::cell(at)).as_deref(),
                Some("minecraft:water" | "minecraft:flowing_water")
            )
        },
        |(water, _, _)| water,
    )
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    flight::length_squared(flight::offset(a, b)).sqrt()
}
/// VarasuchusCombatBehaviour.tryPerformAttacks checks sensing only on land.
fn has_line_of_sight(world: World<'_>, mob: Entity<'_>, target: i32) -> bool {
    let eye = |e: Entity<'_>| {
        let mut p = e.view()?.position;
        p[1] += e.eye_height()?;
        Some(p)
    };
    ENTITIES.get().is_some_and(|entities| {
        entities.with_entity(world, target, |other| {
            eye(mob).zip(eye(other)).is_some_and(|(from, to)| {
                world
                    .raycast(from, to, Some(mob.id()))
                    .is_some_and(|(block, _)| block.is_none())
            })
        }) == Some(true)
    })
}

/// Vanilla armor reduction used by both released Varasuchus penetration solvers.
fn damage_after_armor(damage: f32, armor: f32, toughness: f32) -> f32 {
    let reduction = (armor - damage / (2.0 + toughness / 4.0))
        .max(armor * 0.2)
        .min(20.0);
    damage * (1.0 - reduction / 25.0)
}

/// VarasuchusHornGoreAbility and VarasuchusTailAttackAbility use different
/// initial bounds, iteration counts and return values for their inverse search.
fn penetrating_damage(
    attack: Attack,
    phase_two: bool,
    damage: f32,
    armor: f32,
    toughness: f32,
) -> f32 {
    let (desired, mut lo, mut hi, steps) = match attack {
        Attack::Horn => {
            let penetration = if phase_two { 5.0 } else { 3.0 };
            let desired = damage_after_armor(damage, (armor - penetration).max(0.0), toughness);
            (desired, 0.0, (desired + 16.0).max(16.0), 20)
        }
        Attack::Tail => (damage, damage, damage, 10),
        _ => return damage,
    };
    for _ in 0..8 {
        if damage_after_armor(hi, armor, toughness) >= desired {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..steps {
        let mid = (lo + hi) * 0.5;
        if damage_after_armor(mid, armor, toughness) < desired {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if attack == Attack::Horn {
        (lo + hi) * 0.5
    } else {
        hi
    }
}

/// LivingEntity.knockback, followed by the horn ability's minimum vertical lift.
fn horn_motion(
    motion: [f64; 3],
    forward: [f64; 3],
    grounded: bool,
    resistance: f64,
    phase_two: bool,
) -> [f64; 3] {
    let (strength, lift) = if phase_two { (3.5, 0.9) } else { (2.0, 0.5) };
    let strength = strength * (1.0 - resistance);
    let mut motion = motion;
    if strength > 0.0 {
        motion[0] = motion[0] * 0.5 + forward[0] * strength;
        motion[2] = motion[2] * 0.5 + forward[2] * strength;
        if grounded {
            motion[1] = (motion[1] * 0.5 + strength).min(0.4);
        }
    }
    motion[1] = motion[1].max(lift);
    motion
}
fn enemy(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    abilities::enemy(world, mob, other)
        && !MOBS.get().is_some_and(|m| m.kind(other) == Some(KIND))
        && !taming::owner(mob).is_some_and(|owner| taming::owner(other) == Some(owner))
}
fn eligible(mob: Entity<'_>) -> bool {
    crate::senses::free(mob)
}
pub(crate) fn wild_aggression(mob: Entity<'_>) -> bool {
    !taming::is_tamed(mob)
        && !crate::eggs::is_juvenile(mob)
        && crate::dragon_config::aggressive_wild(KIND)
}

pub(crate) fn clear_baby_protection(mob: Entity<'_>) {
    state(mob, |s| s.baby_protection_target = None);
}

fn has_nearby_wild_baby(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(entities), Some(mobs), Some(body)) = (ENTITIES.get(), MOBS.get(), mob.body()) else {
        return false;
    };
    entities
        .entities_in(
            world,
            body.min.map(|v| v - 16.0),
            body.max.map(|v| v + 16.0),
            mob.id(),
        )
        .into_iter()
        .any(|id| {
            entities
                .with_entity(world, id, |baby| {
                    mobs.kind(baby) == Some(KIND)
                        && mobs.health(baby).is_some_and(|(hp, _)| hp > 0.0)
                        && crate::eggs::is_juvenile(baby)
                        && !taming::is_tamed(baby)
                })
                .unwrap_or(false)
        })
}

fn baby_protection_valid(
    marked: Option<[u8; 16]>,
    target: Option<[u8; 16]>,
    nearby: impl FnOnce() -> bool,
) -> bool {
    marked.is_none() || marked != target || nearby()
}

#[test]
fn baby_protection_requires_a_live_nearby_wild_baby_only_for_marked_player() {
    let marked = Some([1; 16]);
    assert!(!baby_protection_valid(marked, marked, || false));
    assert!(baby_protection_valid(marked, marked, || true));
    assert!(baby_protection_valid(marked, Some([2; 16]), || false));
    assert!(baby_protection_valid(None, marked, || false));
}

fn target_at(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<([f64; 3], f64, bool)> {
    ENTITIES.get()?.with_entity(world, id, |other| {
        if !enemy(world, mob, other) {
            return None;
        }
        if !baby_protection_valid(
            snapshot(mob).baby_protection_target,
            MOBS.get().and_then(|m| m.uuid(other)),
            || has_nearby_wild_baby(world, mob),
        ) {
            return None;
        }
        let position = other.view()?.position;
        if !crate::roost::allows_wander_target(world, mob, position) {
            return None;
        }
        let body = other.body()?;
        Some((position, body.max[0] - body.min[0], is_prey(other)))
    })?
}

const ROOST_DEFENSE: u8 = 4;

fn roost_intruder_eligible(player: bool, game_mode: Option<i32>, inside: bool) -> bool {
    player && matches!(game_mode, Some(0 | 2)) && inside
}

fn roost_intruder(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    entities.with_entity(world, id, |other| {
        enemy(world, mob, other)
            && other.view().is_some_and(|view| {
                roost_intruder_eligible(
                    view.kind & ENTITY_PLAYER != 0,
                    mobs.game_mode(other),
                    crate::roost::inside_structure(world, mob, view.position),
                )
            })
    }) == Some(true)
}

fn recent_attacker(mob: Entity<'_>, id: i32) -> bool {
    MOB_AI
        .get()
        .and_then(|ai| ai.last_hurt_by(mob))
        .is_some_and(|(attacker, stamp)| {
            attacker == id
                && stamp > 0
                && mob
                    .age()
                    .is_some_and(|now| (0..600).contains(&now.saturating_sub(stamp)))
        })
}

fn roost_retains(priority: u8, suspended: bool, recent: bool, intruder: bool) -> bool {
    if priority == ROOST_DEFENSE {
        intruder
    } else {
        !suspended || (priority == 3 && recent)
    }
}

#[test]
fn roost_defense_filters_players_and_retains_only_valid_defense() {
    assert!(roost_intruder_eligible(true, Some(0), true));
    assert!(roost_intruder_eligible(true, Some(2), true));
    assert!(!roost_intruder_eligible(true, Some(1), true));
    assert!(!roost_intruder_eligible(true, Some(3), true));
    assert!(!roost_intruder_eligible(false, Some(0), true));
    assert!(!roost_intruder_eligible(true, Some(0), false));
    assert!(roost_retains(ROOST_DEFENSE, true, false, true));
    assert!(!roost_retains(ROOST_DEFENSE, false, false, false));
    assert!(roost_retains(3, true, true, false));
    assert!(!roost_retains(3, true, false, false));
    assert!(!roost_retains(7, true, true, true));
    assert!(roost_retains(7, false, false, false));
}

fn retained(world: World<'_>, mob: Entity<'_>, id: i32, at: [f64; 3], target: [f64; 3]) -> bool {
    let priority = crate::senses::ground_target_priority(mob);
    if !roost_retains(
        priority,
        crate::roost::suspends_wandering(world, mob),
        priority == 3 && recent_attacker(mob, id),
        priority == ROOST_DEFENSE && wild_aggression(mob) && roost_intruder(world, mob, id),
    ) {
        return false;
    }
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(32.0)
        .max(16.0);
    let both_wet = wet(world, mob, at)
        && ENTITIES.get().is_some_and(|entities| {
            entities
                .with_entity(world, id, |other| wet(world, other, target))
                .unwrap_or(false)
        });
    let multiplier = if matches!(priority, 0 | 1 | 3) || both_wet {
        2.0
    } else {
        1.0
    };
    dist(at, target) <= range * multiplier
}
fn is_prey(other: Entity<'_>) -> bool {
    // Released passive land and aquatic prey; tag registration may be supplied by the pack.
    let id = other.type_id();
    let full = if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    };
    matches!(
        full.as_str(),
        "minecraft:cod" | "minecraft:cow" | "minecraft:salmon" | "minecraft:tropical_fish"
    ) || crate::TAGS.get().is_some_and(|tags| {
        tags.contains(
            "minecraft:entity_type",
            "saintsdragons:hunt_prey/varasuchus",
            &full,
        )
    })
}
fn nearest(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    range: f64,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<i32> {
    let entities = ENTITIES.get()?;
    entities
        .entities_in(
            world,
            at.map(|x| x - range),
            at.map(|x| x + range),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |e| {
                if !enemy(world, mob, e) || !predicate(e) {
                    return None;
                }
                let d = dist(at, e.view()?.position);
                (d <= range).then_some((d, id))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// VarasuchusTargetingBehaviour: owner defense, retaliation, wild baby defense and hunting.
#[allow(clippy::too_many_lines)]
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(mobs), Some(view)) = (MOB_AI.get(), MOBS.get(), mob.view()) else {
        return false;
    };
    if !eligible(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        clear_baby_protection(mob);
        if mobs.passengers(mob).is_empty() {
            end_ride_if_changed(world, mob, None);
        }
        return false;
    }
    end_ride_if_changed(world, mob, None);
    let s = snapshot(mob);
    let current = ai.target(mob);
    if let Some(id) = current
        && !target_at(world, mob, id)
            .is_some_and(|(p, _, _)| retained(world, mob, id, view.position, p))
    {
        crate::senses::set_combat_target(ai, world, mob, None);
        clear_baby_protection(mob);
    }
    let mut found = None;
    let defending_roost = crate::roost::suspends_wandering(world, mob);
    let usable = |id| target_at(world, mob, id).is_some();
    if !defending_roost && let Some(id) = crate::senses::owner_target(world, mob, true, usable) {
        found = Some((id, 0, true));
    }
    if found.is_none() && !defending_roost {
        found = crate::senses::owner_attack(world, mob, usable).map(|id| (id, 1, true));
    }
    let mut protecting = false;
    if found.is_none()
        && !defending_roost
        && wild_aggression(mob)
        && let Some(threat) = crate::family::defend(world, mob)
    {
        protecting = true;
        found = threat.filter(|id| usable(*id)).map(|id| (id, 2, true));
    }
    if found.is_none()
        && let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hurt != Some(stamp)
        && usable(id)
        && (!defending_roost || recent_attacker(mob, id))
    {
        state(mob, |s| s.last_hurt = Some(stamp));
        found = Some((id, 3, true));
    }
    if found.is_none() && wild_aggression(mob) && tick_count() >= s.next_roost_poll {
        state(mob, |s| s.next_roost_poll = tick_count() + 11);
        found = crate::senses::recognized_player(world, mob, |id| {
            usable(id) && roost_intruder(world, mob, id)
        })
        .map(|id| (id, ROOST_DEFENSE, false));
    }
    if found.is_none()
        && !defending_roost
        && !protecting
        && (tick_count() + mob.id() as u64).is_multiple_of(10)
    {
        if wild_aggression(mob) && has_nearby_wild_baby(world, mob) {
            found = crate::senses::recognized_player(world, mob, usable).map(|id| (id, 5, false));
        }
        if found.is_none() {
            found = crate::senses::recognized_raider(world, mob, usable).map(|id| (id, 6, false));
        }
    }
    if let Some((id, priority, immediate)) = found {
        if crate::senses::choose_ground_target(
            world,
            mob,
            id,
            priority,
            immediate,
            s.active.is_some(),
        ) {
            let marked = if crate::senses::ground_target_priority(mob) == 5 {
                ENTITIES
                    .get()
                    .and_then(|entities| {
                        entities.with_entity(world, id, |target| mobs.uuid(target))
                    })
                    .flatten()
            } else {
                None
            };
            state(mob, |s| {
                s.committed = true;
                s.baby_protection_target = marked;
            });
        }
    } else if protecting && crate::senses::ground_target_priority(mob) != ROOST_DEFENSE {
        crate::senses::set_combat_target(ai, world, mob, None);
        clear_baby_protection(mob);
    } else if !defending_roost
        && !protecting
        && ai.target(mob).is_none()
        && (tick_count() + mob.id() as u64).is_multiple_of(10)
    {
        let at = view.position;
        if hunger::level(mob) <= 60
            && (tick_count() / 10).is_multiple_of(8)
            && let Some(id) = nearest(world, mob, at, 32.0, |other| {
                is_prey(other)
                    && other
                        .view()
                        .is_some_and(|v| crate::roost::allows_wander_target(world, mob, v.position))
            })
            && crate::senses::choose_ground_target(world, mob, id, 7, false, s.active.is_some())
        {
            state(mob, |s| {
                s.committed = false;
                s.baby_protection_target = None;
            });
        }
    }
    false
}

/// VarasuchusCombatBehaviour.choosePrimaryAttack, in the released priority order.
fn choose(
    phase: bool,
    gap: f64,
    prey: bool,
    wet: bool,
    ready: impl Fn(Attack) -> bool,
    roll: u64,
    coin: bool,
) -> Option<Attack> {
    use Attack::*;
    let bite = if phase { Bite2 } else { Bite };
    if prey {
        return (gap <= if wet { 5.0 } else { 1.45 } && ready(bite)).then_some(bite);
    }
    if gap <= 3.5 && ready(Horn) {
        return Some(Horn);
    }
    if gap > 5.0 {
        return None;
    }
    if phase && ready(Barrage) && roll < 30 {
        return Some(Barrage);
    }
    if phase {
        if ready(bite) && ready(Claw) {
            return Some(if coin { bite } else { Claw });
        }
        if ready(bite) {
            return Some(bite);
        }
        if ready(Claw) {
            return Some(Claw);
        }
    }
    let tail = !phase && !wet && gap > 3.5 && ready(Tail);
    if tail && roll < 35 {
        return Some(Tail);
    }
    if ready(bite) {
        return Some(bite);
    }
    if ready(Horn) {
        return Some(Horn);
    }
    if phase && ready(Barrage) {
        return Some(Barrage);
    }
    tail.then_some(Tail)
}
fn start(world: World<'_>, mob: Entity<'_>, attack: Attack, phase_two: bool, wet: bool) {
    let now = tick_count();
    let end = now + attack.duration(wet);
    if matches!(attack, Attack::Bite2 | Attack::Claw | Attack::Barrage) && !phase_two {
        return;
    }
    if attack == Attack::Tail && !tail_allowed(phase_two, wet, snapshot(mob).swimming) {
        return;
    }
    let ai_running = MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some());
    state(mob, |s| {
        let left = match attack {
            Attack::Claw => {
                s.left_claw = !s.left_claw;
                s.left_claw
            }
            Attack::Tail => {
                s.left_tail = !s.left_tail;
                s.left_tail
            }
            _ => false,
        };
        let clip = if attack == Attack::Claw {
            claw_clip(left, wet, s.accelerate || ai_running)
        } else {
            attack.clip(phase_two, wet, left)
        };
        let running = Some(Running {
            attack,
            start: now,
            end,
            clip,
        });
        if attack == Attack::Claw {
            s.claw = running;
        } else {
            s.active = running;
            s.horn_hits.clear();
        }
        match attack {
            // The triggered claw clip outlives its five-tick damage ability.
            Attack::Claw => s.fast_animation = Some((clip, now + 12)),
            Attack::Tail | Attack::Barrage => s.fast_animation = Some((clip, end)),
            _ => {}
        }
        if attack == Attack::Barrage {
            s.barrage_hits_applied = 0;
            s.accelerate = false;
        }
        if attack == Attack::Tail {
            s.tail_hit_applied = false;
        }
        if matches!(attack, Attack::Bite | Attack::Bite2) {
            s.bite_recovery_until = end + 10;
        }
        s.ready[attack as usize] = end + attack.cooldown();
        if attack != Attack::Shift {
            s.next = now + CADENCE;
        } else {
            s.clear_movement_input();
        }
    });
    if attack == Attack::Shift {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        let mut saved = Saved::load(mob);
        saved.phase_two = phase_two;
        saved.save(mob);
        if phase_two && let Some(effects) = EFFECTS.get() {
            crate::config::screen_shake(
                effects,
                world,
                mob.id(),
                18.0,
                1.5,
                attack.duration(wet) as u32,
                0.02,
            );
        }
    }
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let sound = if cfg!(feature = "original-assets") {
            attack.sound(phase_two, wet)
        } else {
            "entity.ender_dragon.growl"
        };
        if !cfg!(feature = "original-assets")
            || !attack
                .moving_sound_ticks()
                .or_else(|| {
                    (attack == Attack::Shift).then(|| phase_shift_sound_ticks(phase_two, wet))
                })
                .is_some_and(|ticks| {
                    effects.start_entity_audio(
                        world,
                        mob.id(),
                        sound,
                        SOUND_NEUTRAL,
                        1.0,
                        1.0,
                        ticks,
                        false,
                    )
                })
        {
            effects.play_sound(world, view.position, sound, SOUND_NEUTRAL, 1.0, 1.0);
        }
    }
}
fn claw_clip(left: bool, wet: bool, running: bool) -> &'static str {
    match (left, !wet && running) {
        (true, true) => "run_and_claw_left",
        (false, true) => "run_and_claw_right",
        (true, false) => "claw_left",
        (false, false) => "claw_right",
    }
}
/// Varasuchus.canSleepNow excludes an active ability or phase two.
pub(crate) fn sleep_blocked(mob: Entity<'_>) -> bool {
    Saved::load(mob).phase_two || clip(mob).is_some()
}

fn ground_animation(phase_two: bool, moving: bool, running: bool) -> &'static str {
    match (phase_two, moving, running) {
        (true, true, true) => "run2",
        (true, true, false) => "walk2",
        (true, false, _) => "idle2",
        (false, true, true) => "run",
        (false, true, false) => "walk",
        (false, false, _) => "idle",
    }
}

pub(crate) fn ground_clip(mob: Entity<'_>, view: EntityView) -> &'static str {
    let s = snapshot(mob);
    let moving = view.motion[0].hypot(view.motion[2]) > 0.035;
    let running = !s.barrage_active(tick_count())
        && (s.accelerate || MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some()));
    ground_animation(Saved::load(mob).phase_two, moving, running)
}

#[test]
fn phase_changes_ground_movement_animation_immediately() {
    for (moving, running, phase_one, phase_two) in [
        (false, false, "idle", "idle2"),
        (true, false, "walk", "walk2"),
        (true, true, "run", "run2"),
    ] {
        assert_eq!(ground_animation(false, moving, running), phase_one);
        assert_eq!(ground_animation(true, moving, running), phase_two);
    }
}

pub(crate) fn ambient_blocks(mob: Entity<'_>) -> (bool, bool) {
    snapshot(mob).ambient_blocks(tick_count(), crate::wild::active(mob))
}

pub fn clip(mob: Entity<'_>) -> Option<&'static str> {
    let s = snapshot(mob);
    let now = tick_count();
    s.movement_trigger(now, Saved::load(mob).phase_two)
        .or_else(|| s.running_attack(now).map(|r| r.clip))
}

pub(crate) fn animation_layers(
    mob: Entity<'_>,
    movement: Option<&'static str>,
) -> crate::visuals::AnimationLayers {
    snapshot(mob).animation_layers(
        tick_count(),
        Saved::load(mob).phase_two,
        movement,
        crate::wild::active(mob),
    )
}
pub fn combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| target_at(world, mob, id).map(|loc| (id, loc)));
    let s = snapshot(mob);
    // The upstream brain runs pursuit independently of its 32-block attack
    // behaviour. Keep moving while a committed target remains retained.
    let valid = eligible(mob)
        && !crate::roost::outside_territory(world, mob)
        && target.is_some_and(|(id, (p, _, _))| retained(world, mob, id, view.position, p));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            valid || (eligible(mob) && s.active.is_some_and(|r| r.attack == Attack::Shift))
        }
        goal_phase::STOP => {
            crate::swim_route::forget(mob.id());
            state(mob, |s| s.next = 0);
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let now = tick_count();
            let in_water = wet(world, mob, view.position);
            let phase_two = Saved::load(mob).phase_two;
            if let Some(r) = s.active {
                if now >= r.end {
                    state(mob, |s| {
                        s.active = None;
                        s.horn_hits.clear();
                    });
                    clear_shift_shake(world, mob, Some(r));
                } else {
                    if r.attack == Attack::Barrage
                        && let Some((_, (p, _, _))) = target
                    {
                        ai.walk_to(mob, p, 1.0);
                    } else {
                        ai.stop(mob);
                    }
                    return false;
                }
            }
            if s.claw.is_some_and(|r| now < r.end) {
                ai.stop(mob);
                return false;
            }
            let Some((id, (p, width, prey))) = target else {
                return false;
            };
            let prey = prey && !s.committed;
            if !phase_two
                && can_phase_shift(mob, view, in_water)
                && MOBS
                    .get()
                    .and_then(|m| m.health(mob))
                    .is_some_and(|(hp, max)| hp <= max * 0.5)
            {
                start(world, mob, Attack::Shift, true, in_water);
                ai.stop(mob);
                return false;
            }
            let own_width = mob.body().map_or(2.5, |b| b.max[0] - b.min[0]);
            let gap = (dist(view.position, p) - (own_width + width) * 0.5).max(0.0);
            let delta = flight::offset(p, view.position);
            let yaw = delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0;
            ai.look_at(mob, p);
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW,
                yaw,
                body_yaw: yaw,
                ..EntityChange::default()
            });
            let stop = if prey && !in_water { 1.45 } else { 5.0 };
            let (anchor, anchor_width) = crate::swim_route::ground_anchor(world, id, p, width);
            let movement_gap =
                (dist(view.position, anchor) - (own_width + anchor_width) * 0.5).max(0.0);
            let visible = has_line_of_sight(world, mob, id);
            if !crate::swim_route::chase_varasuchus(
                world,
                mob,
                view,
                anchor,
                id,
                visible,
                0.30 * crate::dragon_config::extra("varasuchus", "swim_speed", 1.45).max(0.0),
            ) {
                if (movement_gap > stop || !visible)
                    && (now.is_multiple_of(5) || !ai.navigating(mob))
                {
                    ai.walk_to(mob, anchor, 1.5);
                } else if movement_gap <= stop && visible {
                    ai.stop(mob);
                }
            }
            if now >= s.next
                && gap <= 5.0
                && (in_water || has_line_of_sight(world, mob, id))
                && let Some(attack) = choose(
                    phase_two,
                    gap,
                    prey,
                    in_water,
                    |a| s.can_start_attack(a, now),
                    crate::ai::random(100),
                    crate::ai::random(2) == 0,
                )
            {
                start(world, mob, attack, phase_two, in_water);
                ai.stop(mob);
            }
            false
        }
        _ => false,
    }
}

/// DragonCombatHandler.tick runs outside the movement brain. Select targets and
/// the controlling passenger when the active section fires, even if pursuit stopped.
fn linger_tick(
    remaining: &mut u16,
    phase_two: bool,
    mounted: bool,
    shifting: bool,
    nearby: bool,
) -> bool {
    if mounted || !phase_two {
        *remaining = 0;
        return false;
    }
    if shifting {
        return false;
    }
    if nearby {
        *remaining = 0;
        return false;
    }
    if *remaining == 0 {
        *remaining = 600;
        return false;
    }
    *remaining -= 1;
    *remaining == 0
}

fn tick_phase_linger(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    let phase_two = Saved::load(mob).phase_two;
    let mounted = !mobs.passengers(mob).is_empty();
    let in_water = wet(world, mob, view.position);
    let range = mob
        .attribute_value("minecraft:follow_range")
        .filter(|r| *r > 0.0)
        .unwrap_or(16.0);
    let nearby = ai.target(mob).is_some_and(|id| {
        entities
            .with_entity(world, id, |target| {
                target.view().is_some_and(|v| {
                    let multiplier = if in_water && wet(world, target, v.position) {
                        2.0
                    } else {
                        1.0
                    };
                    dist(view.position, v.position) <= range * multiplier
                })
            })
            .unwrap_or(false)
    });
    let now = tick_count();
    let mut due = false;
    state(mob, |s| {
        due = linger_tick(
            &mut s.linger,
            phase_two,
            mounted,
            s.active
                .is_some_and(|r| r.attack == Attack::Shift && now < r.end),
            nearby,
        ) && s.active.is_none()
            && now >= s.ready[Attack::Shift as usize];
    });
    if due && can_phase_shift(mob, view, in_water) {
        start(world, mob, Attack::Shift, false, in_water);
    }
}

pub fn ability_tick(world: World<'_>, mob: Entity<'_>) {
    if let Some(mobs) = MOBS.get() {
        end_ride_if_changed(world, mob, mobs.passengers(mob).first().copied());
    }
    let mut saved = Saved::load(mob);
    if saved.tick_feeding() {
        saved.save(mob);
    }
    if let Some(view) = mob.view() {
        let in_water = wet(world, mob, view.position);
        let mounted = MOBS
            .get()
            .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
        if mounted && taming::order_name(mob) == "stay" {
            taming::set_follow(mob);
        }
        let ordered = taming::order_name(mob) == "stay";
        let mut changed = false;
        state(mob, |s| {
            s.water_history.tick(in_water);
            s.sitting.tick(ordered, in_water, mounted);
            changed = s.swim_transition(in_water, view.yaw);
        });
        if changed {
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            crate::swim_route::forget(mob.id());
            if !in_water {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [view.motion[0], 0.0, view.motion[2]],
                    ..EntityChange::default()
                });
            }
        }
        if in_water {
            mob.set_air_supply(300);
        }
    }
    tick_phase_linger(world, mob);
    let s = snapshot(mob);
    let now = tick_count();
    if let Some(r) = s.claw {
        if now >= r.end {
            state(mob, |s| s.claw = None);
        } else {
            hit_running(world, mob, r);
        }
    }
    let Some(r) = s.active else { return };
    if now >= r.end {
        state(mob, |s| {
            s.active = None;
            s.horn_hits.clear();
        });
        clear_shift_shake(world, mob, Some(r));
        return;
    }
    hit_running(world, mob, r);
}

fn hit_running(world: World<'_>, mob: Entity<'_>, r: Running) {
    let s = snapshot(mob);
    let now = tick_count();
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    let target = ai.target(mob);
    let passenger = mobs.passengers(mob).first().copied();
    if passenger.is_none()
        && !s.committed
        && target
            .and_then(|id| target_at(world, mob, id))
            .is_some_and(|(_, _, prey)| prey)
        && !matches!(r.attack, Attack::Bite | Attack::Bite2 | Attack::Shift)
    {
        state(mob, |s| {
            if r.attack == Attack::Claw {
                s.claw = None;
            } else {
                s.active = None;
            }
        });
        return;
    }
    let age = now.saturating_sub(r.start);
    let mut hits = usize::from(r.attack.hit(age));
    if r.attack == Attack::Tail {
        state(mob, |s| hits = usize::from(s.take_tail_hit(age)));
    }
    if r.attack == Attack::Barrage {
        state(mob, |s| {
            s.accelerate = false;
            hits = s.take_barrage_hits(age);
        });
    }
    if hits == 0 {
        return;
    }
    let phase_two = Saved::load(mob).phase_two;
    let in_water = wet(world, mob, view.position);
    for _ in 0..hits {
        if let Some(id) = passenger {
            entities.with_entity(world, id, |rider| {
                hit(world, mob, None, r.attack, phase_two, in_water, Some(rider));
            });
        } else {
            hit(world, mob, target, r.attack, phase_two, in_water, None);
        }
    }
}
/// The direct AI bite, gore, claw and barrage use the committed target; tail sweeps a cone.
fn hit(
    world: World<'_>,
    mob: Entity<'_>,
    primary: Option<i32>,
    attack: Attack,
    phase_two: bool,
    wet: bool,
    rider: Option<Entity<'_>>,
) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let forward = [-sin, 0.0, cos];
    let targets = if let Some(rider) = rider {
        forward_targets(world, mob, rider, attack)
    } else if attack == Attack::Tail {
        forward_targets(world, mob, mob, attack)
    } else {
        primary.into_iter().collect()
    };
    for id in targets {
        entities.with_entity(world, id, |e| {
            if !enemy(world, mob, e) {
                return;
            }
            let Some(other) = e.view() else { return };
            if matches!(attack, Attack::Horn | Attack::Barrage | Attack::Tail)
                && !e.is_attackable().unwrap_or(true)
            {
                return;
            }
            if matches!(attack, Attack::Bite | Attack::Bite2 | Attack::Claw)
                && !e.is_attackable().unwrap_or(true)
            {
                return;
            }
            if attack.filters_impact_allies(rider.is_some())
                && abilities::impact_ally(world, mob, e)
            {
                return;
            }
            let d = flight::offset(other.position, view.position);
            if attack == Attack::Horn {
                let mut fresh = false;
                state(mob, |s| fresh = s.take_horn_hit(id));
                if !fresh {
                    return;
                }
            }
            let mut damage = attack.scaled_damage(
                phase_two,
                hunger::melee_multiplier(mob),
                mob.attribute_value("minecraft:attack_damage"),
            );
            if matches!(attack, Attack::Horn | Attack::Tail)
                && let (Some(armor), Some(toughness)) = (
                    e.attribute_value("minecraft:armor"),
                    e.attribute_value("minecraft:armor_toughness"),
                )
            {
                damage =
                    penetrating_damage(attack, phase_two, damage, armor as f32, toughness as f32);
            }
            ai.attack(world, mob, id, damage);
            let current = e.view().unwrap_or(other);
            let pitch_cos = f64::from(view.pitch).to_radians().cos();
            let motion = match attack {
                Attack::Bite | Attack::Bite2 => {
                    let (strength, up) = if attack == Attack::Bite2 {
                        (0.35, if wet { 0.2 } else { 0.08 })
                    } else {
                        (0.3, if wet { 0.15 } else { 0.05 })
                    };
                    [
                        current.motion[0] + forward[0] * pitch_cos * strength,
                        current.motion[1] + up,
                        current.motion[2] + forward[2] * pitch_cos * strength,
                    ]
                }
                Attack::Horn => horn_motion(
                    current.motion,
                    forward,
                    current.on_ground,
                    e.attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.0),
                    phase_two,
                ),
                Attack::Tail => tail_motion(current.motion, d),
                Attack::Barrage => [
                    forward[0] * pitch_cos * 0.025,
                    0.0,
                    forward[2] * pitch_cos * 0.025,
                ],
                _ => return,
            };
            e.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
        });
    }
    if attack == Attack::Claw
        && let Some(rider) = rider
    {
        claw_blocks(world, mob, rider);
    }
}

fn ridden_geometry(mob: Entity<'_>, rider: Entity<'_>) -> Option<([f64; 3], [f64; 3])> {
    let (view, body, look) = (mob.view()?, mob.body()?, rider.view()?);
    let (sin, cos) = f64::from(look.yaw).to_radians().sin_cos();
    let (ps, pc) = f64::from(look.pitch).to_radians().sin_cos();
    let horizontal = if pc * pc < 1.0e-6 {
        let (s, c) = f64::from(view.yaw).to_radians().sin_cos();
        [-s, c]
    } else {
        [-sin * pc.signum(), cos * pc.signum()]
    };
    let width = body.max[0] - body.min[0];
    Some((
        [
            view.position[0] + horizontal[0] * width * 0.35,
            view.position[1] + (body.max[1] - body.min[1]) * 0.52,
            view.position[2] + horizontal[1] * width * 0.35,
        ],
        [-sin * pc, -ps, cos * pc],
    ))
}

/// VarasuchusClawAbility.canBreakBlock: waterlogged solid blocks are eligible;
/// only air, liquid blocks and hardness outside 0..=30 are excluded.
fn claw_breakable(selector: &str, hardness: f32) -> bool {
    let id = selector.split('[').next().unwrap_or(selector);
    !matches!(
        id,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
    ) && (0.0..=30.0).contains(&hardness)
}

/// VarasuchusClawAbility.breakBlocksInPath.
// shortcut: destroyBlock's causing-entity argument is unavailable.
fn claw_blocks(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    if !crate::config::gameplay("dragonGriefingEnabled")
        || !MOBS
            .get()
            .is_some_and(|m| m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true))
    {
        return;
    }
    let Some((origin, direction)) = ridden_geometry(mob, rider) else {
        return;
    };
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let end: [f64; 3] = std::array::from_fn(|i| origin[i] + direction[i] * 6.0);
    let min = [
        (origin[0].min(end[0]) - 3.0).floor() as i32,
        origin[1].min(end[1]).floor() as i32,
        (origin[2].min(end[2]) - 3.0).floor() as i32,
    ];
    let max = [
        (origin[0].max(end[0]) + 3.0).ceil() as i32,
        (origin[1].max(end[1]) + 6.0).ceil() as i32,
        (origin[2].max(end[2]) + 3.0).ceil() as i32,
    ];
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let delta = flight::offset(
                    [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    origin,
                );
                let forward = delta.iter().zip(direction).map(|(a, b)| a * b).sum::<f64>();
                let lateral = (flight::length_squared(delta) - forward * forward).max(0.0);
                if !(0.0..=6.5).contains(&forward)
                    || lateral > 3.5 * 3.5
                    || !(-1.0..=6.5).contains(&delta[1])
                {
                    continue;
                }
                let pos = Pos { x, y, z };
                let mut state = [moddedmc_api::content::UNLOADED_STATE];
                if world.read(&[pos], &mut state)
                    && let Some(selector) = content.describe_state(state[0])
                    && world
                        .destroy_speed(pos)
                        .is_some_and(|h| claw_breakable(&selector, h))
                {
                    world.destroy(pos, true);
                }
            }
        }
    }
}

/// DragonMeleeGeometry.findForwardTargets uses the controlling entity's look vector and
/// distance to the nearest point on each target's bounding box.
fn forward_targets(
    world: World<'_>,
    mob: Entity<'_>,
    rider: Entity<'_>,
    attack: Attack,
) -> Vec<i32> {
    let (Some(entities), Some((origin, direction))) = (ENTITIES.get(), ridden_geometry(mob, rider))
    else {
        return Vec::new();
    };
    let Some((range, horizontal, vertical, close)) = attack.ridden_dimensions() else {
        return Vec::new();
    };
    let end: [f64; 3] = std::array::from_fn(|i| origin[i] + direction[i] * range);
    let inflate = [horizontal, vertical, horizontal];
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - inflate[i]);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + inflate[i]);
    let mut ids: Vec<_> = entities
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |e| {
                    if !enemy(world, mob, e)
                        || (matches!(attack, Attack::Horn | Attack::Barrage | Attack::Tail)
                            && !e.is_attackable().unwrap_or(true))
                        || (matches!(attack, Attack::Bite | Attack::Bite2 | Attack::Claw)
                            && !e.is_attackable().unwrap_or(true))
                        || (attack.filters_impact_allies(true)
                            && abilities::impact_ally(world, mob, e))
                    {
                        return None;
                    }
                    let b = e.body()?;
                    let toward =
                        std::array::from_fn(|i| origin[i].clamp(b.min[i], b.max[i]) - origin[i]);
                    let gap = flight::length_squared(toward).sqrt();
                    forward_target(toward, direction, gap, range + horizontal, close)
                        .then_some((gap, id))
                })
                .flatten()
        })
        .collect();
    ids.sort_by(|a, b| a.0.total_cmp(&b.0));
    ids.into_iter().map(|(_, id)| id).collect()
}

fn tail_allowed(phase_two: bool, wet: bool, swimming: bool) -> bool {
    !phase_two && !wet && !swimming
}

fn tail_motion(motion: [f64; 3], delta: [f64; 3]) -> [f64; 3] {
    let distance = flight::length_squared(delta).sqrt();
    let push = if distance < 1.0e-4 {
        [0.0; 3]
    } else {
        delta.map(|v| v / distance * 1.4)
    };
    [motion[0] + push[0], motion[1] + 0.2, motion[2] + push[2]]
}

fn forward_target(toward: [f64; 3], direction: [f64; 3], gap: f64, reach: f64, close: f64) -> bool {
    // The released angles are at least 90 degrees, so a positive dot is sufficient.
    gap <= reach
        && (gap <= close
            || toward
                .iter()
                .zip(direction)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                > 0.0)
}
#[cfg(test)]
mod tests {
    #[test]
    fn dismount_interrupts_main_and_overlay_abilities_with_end_cooldowns() {
        use super::*;
        let mut s = State {
            active: Some(Running {
                attack: Attack::Bite,
                start: 100,
                end: 117,
                clip: "bite",
            }),
            claw: Some(Running {
                attack: Attack::Claw,
                start: 102,
                end: 107,
                clip: "claw",
            }),
            fast_animation: Some(("claw", 114)),
            ..State::default()
        };
        assert_eq!(
            interrupt_rider_abilities(&mut s, 104).map(|r| r.attack),
            Some(Attack::Bite)
        );
        assert!(s.active.is_none() && s.claw.is_none() && s.fast_animation.is_none());
        assert_eq!(
            s.ready[Attack::Bite as usize],
            104 + Attack::Bite.cooldown()
        );
        assert_eq!(
            s.ready[Attack::Claw as usize],
            104 + Attack::Claw.cooldown()
        );
        assert_eq!(s.bite_recovery_until, 114);
    }

    #[test]
    fn barrage_catches_up_each_hit_once_and_locks_other_abilities() {
        use super::*;
        let mut state = State {
            active: Some(Running {
                attack: Attack::Barrage,
                start: 100,
                end: 193,
                clip: "slash_barrage",
            }),
            ..State::default()
        };
        assert_eq!(state.take_barrage_hits(1), 0);
        assert_eq!(state.take_barrage_hits(8), 2);
        assert_eq!(state.take_barrage_hits(8), 0);
        assert_eq!(state.take_barrage_hits(82), 12);
        assert_eq!(state.take_barrage_hits(92), 0);
        assert!(!state.can_start_attack(Attack::Claw, 192));
        assert!(state.can_start_attack(Attack::Claw, 193));
        assert_eq!(Attack::Barrage.moving_sound_ticks(), Some(140));
    }
    #[test]
    fn phase_shift_uses_release_support_probe_and_moving_audio() {
        use super::*;
        assert_eq!(phase_shift_sound_ticks(true, false), 60);
        assert_eq!(phase_shift_sound_ticks(true, true), 60);
        assert_eq!(phase_shift_sound_ticks(false, true), 20);
        assert_eq!(phase_shift_sound_ticks(false, false), 21);
        let (min, max) = phase_shift_support_box([0.0, 1.0, 0.0], [2.5, 3.0, 2.5]);
        assert_eq!(min, [0.2, 0.65, 0.2]);
        assert_eq!(max, [2.3, 1.05, 2.3]);
    }
    #[test]
    fn horn_gore_hits_late_arrivals_once_per_active_section() {
        let mut state = super::State::default();
        assert!(!super::Attack::Horn.hit(4));
        assert!(super::Attack::Horn.hit(5));
        assert!(state.take_horn_hit(1));
        assert!(super::Attack::Horn.hit(10));
        assert!(!state.take_horn_hit(1));
        assert!(state.take_horn_hit(2));
        assert!(!super::Attack::Horn.hit(11));
        state.horn_hits.clear();
        assert!(state.take_horn_hit(1));
        assert_eq!(super::Attack::Horn.moving_sound_ticks(), Some(24));
    }
    #[test]
    fn claw_can_overlap_bite_and_respects_its_own_slot_and_recovery() {
        let mut s = super::State {
            active: Some(super::Running {
                attack: super::Attack::Bite2,
                start: 0,
                end: 17,
                clip: "bite2",
            }),
            bite_recovery_until: 27,
            ..Default::default()
        };
        assert!(s.can_start_attack(super::Attack::Claw, 5));
        assert!(!s.can_start_attack(super::Attack::Bite2, 5));
        s.claw = Some(super::Running {
            attack: super::Attack::Claw,
            start: 5,
            end: 10,
            clip: "claw_left",
        });
        s.fast_animation = Some(("claw_left", 17));
        let overlap = s.animation_layers(8, true, Some("run2"), false);
        assert_eq!(overlap.movement, Some("run2"));
        assert_eq!(overlap.action, Some("bite2"));
        assert_eq!(overlap.fast_action, Some("claw_left"));
        assert_eq!(
            s.animation_layers(12, true, None, false).fast_action,
            Some("claw_left")
        );
        assert_eq!(s.animation_layers(17, true, None, false).fast_action, None);
        s.ready[super::Attack::Claw as usize] = 13;
        assert!(!s.can_start_attack(super::Attack::Claw, 8));
        assert!(!s.can_start_attack(super::Attack::Claw, 12));
        assert!(s.can_start_attack(super::Attack::Claw, 13));
        assert!(!s.can_start_attack(super::Attack::Claw, 17));
        assert!(s.can_start_attack(super::Attack::Claw, 27));
    }

    #[test]
    fn claw_clips_and_sound_follow_release() {
        assert_eq!(super::claw_clip(true, false, true), "run_and_claw_left");
        assert_eq!(super::claw_clip(false, false, true), "run_and_claw_right");
        assert_eq!(super::claw_clip(true, true, true), "claw_left");
        assert_eq!(super::claw_clip(false, false, false), "claw_right");
        assert_eq!(super::Attack::Claw.moving_sound_ticks(), Some(30));
    }
    #[test]
    fn phase_one_bite_uses_released_reach_and_audio() {
        assert_eq!(
            super::Attack::Bite.ridden_dimensions(),
            Some((5.0, 3.0, 1.35, 2.5))
        );
        assert_eq!(super::Attack::Bite.moving_sound_ticks(), Some(24));
    }
    #[test]
    fn phase_two_bite_uses_released_reach_and_audio() {
        assert_eq!(
            super::Attack::Bite2.ridden_dimensions(),
            Some((6.0, 2.4, 1.55, 2.75))
        );
        assert_eq!(super::Attack::Bite2.moving_sound_ticks(), Some(24));
    }
    #[test]
    fn water_history_saturates_and_resets_on_contact_changes() {
        let mut history = super::WaterHistory::default();
        for _ in 0..1300 {
            history.tick(true);
        }
        assert_eq!(
            (history.swim_ticks, history.in_water, history.out_of_water),
            (200, 1200, 0)
        );
        history.tick(false);
        assert_eq!(
            (history.swim_ticks, history.in_water, history.out_of_water),
            (199, 0, 1)
        );
        for _ in 0..1300 {
            history.tick(false);
        }
        assert_eq!(
            (history.swim_ticks, history.in_water, history.out_of_water),
            (0, 0, 1200)
        );
        history.tick(true);
        assert_eq!(
            (history.swim_ticks, history.in_water, history.out_of_water),
            (1, 1, 0)
        );
    }
    #[test]
    fn dash_steps_limit_collision_displacement_and_keep_ground_contact() {
        let (count, step) = super::dash_steps(0.9, 1.2, true);
        assert_eq!(count, 4);
        assert!(step[0].hypot(step[2]) <= 0.45);
        assert!((step[0] * count as f64 - 0.9).abs() < 1e-9);
        assert!((step[2] * count as f64 - 1.2).abs() < 1e-9);
        assert!((step[1] + 0.0001).abs() < 1e-9);
        assert!(super::dash_steps(0.9, 1.2, false).1[1].abs() < 1e-9);
    }
    #[test]
    fn phase_linger_counts_ticks_and_resets_for_riders_and_targets() {
        let mut remaining = 0;
        assert!(!super::linger_tick(
            &mut remaining,
            true,
            false,
            false,
            false
        ));
        assert_eq!(remaining, 600);
        assert!(!super::linger_tick(
            &mut remaining,
            true,
            false,
            true,
            false
        ));
        assert_eq!(remaining, 600);
        for _ in 0..599 {
            assert!(!super::linger_tick(
                &mut remaining,
                true,
                false,
                false,
                false
            ));
        }
        assert!(super::linger_tick(
            &mut remaining,
            true,
            false,
            false,
            false
        ));
        remaining = 42;
        assert!(!super::linger_tick(
            &mut remaining,
            true,
            true,
            false,
            false
        ));
        assert_eq!(remaining, 0);
        remaining = 42;
        assert!(!super::linger_tick(
            &mut remaining,
            true,
            false,
            false,
            true
        ));
        assert_eq!(remaining, 0);
    }
    use super::*;
    #[test]
    fn ambient_timer_pauses_during_control_locks_but_only_mutes_ordinary_attacks() {
        let mut s = State::default();
        assert_eq!(s.ambient_blocks(0, true), (true, false));
        s.active = Some(Running {
            attack: Attack::Bite,
            start: 0,
            end: 20,
            clip: "bite",
        });
        assert_eq!(s.ambient_blocks(10, false), (false, true));
        assert_eq!(s.ambient_blocks(20, false), (false, false));
        s.flex_end = 30;
        assert_eq!(s.ambient_blocks(20, false), (true, false));
    }
    #[test]
    fn ground_jump_tracks_landing_in_both_phases_and_rejects_water_or_dash() {
        let mut jump = GroundJump::default();
        assert!(!jump.tick(1, true, true, true, true));
        assert!(!jump.tick(2, true, false, false, false));
        assert!(!jump.tick(3, true, false, false, true));
        assert!(!jump.tick(4, true, false, true, false));
        assert!(jump.tick(5, true, false, true, true));
        assert_eq!(jump.clip(5, false), Some("jump"));
        assert_eq!(jump.clip(5, true), Some("jump2"));
        assert!(!jump.tick(6, false, false, true, true));
        assert!(!jump.tick(7, false, false, true, true));
        assert!(!jump.tick(8, true, false, true, true));
        assert_eq!(jump.clip(8, true), Some("jump_landed2"));
        assert_eq!(jump.clip(20, false), Some("jump_landed"));
        assert_eq!(jump.clip(21, false), None);
        assert!(!jump.tick(22, true, false, true, true));
    }
    #[test]
    fn ridden_input_scaling_deadzone_and_yaw_match_ground_controller() {
        let (strafe, forward) = rider_inputs(1.0, -1.0, false);
        assert!((strafe - 0.5).abs() < 1e-9);
        assert!((forward + 0.45).abs() < 1e-9);
        let (strafe, forward) = rider_inputs(1.0, 1.0, true);
        assert!((strafe - 0.6).abs() < 1e-9);
        assert!((forward - 1.0).abs() < 1e-9);
        let mut state = State::default();
        state.record_rider_input(0.02, 1.5);
        assert!(state.last_strafe.abs() < 1e-9);
        assert!((state.last_forward - 1.0).abs() < 1e-9);
        state.clear_movement_input();
        assert!(state.last_forward.abs() < 1e-9);
        assert!((rider_yaw(170.0, -170.0, false) - 175.6).abs() < 1e-4);
        assert!((rider_yaw(170.0, -170.0, true) + 170.0).abs() < 1e-4);
    }
    #[test]
    fn ridden_dash_steers_and_hits_once_even_after_the_damage_tick() {
        for (phase_two, tick) in [(false, 32), (true, 18)] {
            let mut dash = Dash {
                start: 100,
                end: 150,
                speed: 2.0,
                phase_two,
                damage_applied: false,
                clip: "dash",
            };
            assert!(!dash.take_damage_tick(99 + tick, true));
            assert!(!dash.take_damage_tick(100 + tick, false));
            assert!(dash.take_damage_tick(101 + tick, true));
            assert!(!dash.take_damage_tick(102 + tick, true));
            let forward = dash.horizontal_motion(105, 0.0);
            let turned = dash.horizontal_motion(105, std::f64::consts::FRAC_PI_2);
            assert!(forward[0].abs() < 1e-9);
            assert!(turned[1].abs() < 1e-9);
            assert!((forward[1] + turned[0]).abs() < 1e-9);
        }
    }
    #[test]
    fn dash_damage_uses_released_entity_fallbacks() {
        let (key, damage) = dash_damage_profile(false);
        assert_eq!(key, "dash_tail_swipe");
        assert!((damage - 14.0).abs() < 1e-6);
        let (key, damage) = dash_damage_profile(true);
        assert_eq!(key, "dash_claw");
        assert!((damage - 16.0).abs() < 1e-6);
    }
    #[test]
    fn rider_vertical_input_and_pitch_respect_water_and_locks() {
        let mut s = State::default();
        s.vertical_input("ascend", true, false, 0);
        assert!(!s.ascend);
        s.vertical_input("ascend", true, true, 0);
        assert!(s.ascend);
        assert!((rider_swim_pitch(true, s.ascend, false, 60.0) + 25.0).abs() < 1e-6);
        assert!((rider_swim_pitch(false, true, false, 60.0) - 60.0).abs() < 1e-6);
        s.flex_end = 70;
        s.clear_movement_input();
        s.vertical_input("descend", true, true, 1);
        assert!(!s.ascend && !s.descend && !s.accelerate);
    }
    #[test]
    fn dash_cooldown_overlaps_movement_and_distance_is_integrated() {
        for (phase_two, expected_duration, expected_cooldown) in [(false, 47, 60), (true, 33, 38)] {
            let (duration, cooldown, speed) = dash_parameters(phase_two);
            assert_eq!((duration, cooldown), (expected_duration, expected_cooldown));
            let distance: f64 = (0..duration)
                .map(|tick| speed * 0.92_f64.powi(tick as i32))
                .sum();
            assert!((distance - 26.0).abs() < 1e-9);
        }
    }
    #[test]
    fn tailguard_startup_hold_release_and_cooldown_tracks() {
        let guard = Guard::Startup(17);
        assert_eq!(guard.advance(16), Some(guard));
        assert_eq!(guard.advance(17), Some(Guard::Hold(400)));
        assert_eq!(guard.release(5), Guard::Cancel(13));
        assert_eq!(Guard::Hold(400).advance(400), Some(Guard::Cancel(408)));
        assert_eq!(Guard::Cancel(408).advance(408), None);
        assert_eq!(Guard::Parry(100).release(90), Guard::Parry(100));
    }
    #[test]
    fn tailguard_parries_only_once_in_hold_and_keeps_parry_cooldown() {
        let mut s = State {
            guard: Some(Guard::Startup(17)),
            ..State::default()
        };
        assert!(!s.try_parry(16));
        s.guard = Some(Guard::Hold(400));
        assert!(!s.try_parry(400));
        assert!(s.try_parry(17));
        assert!(!s.try_parry(18));
        assert_eq!(s.guard, Some(Guard::Parry(34)));
        s.finish_guard(34);
        assert_eq!(s.guard_ready, 334);
        assert!(parry_in_range([0.0; 3], [0.0, 8.0, 0.0]));
        assert!(!parry_in_range([0.0; 3], [0.0, 8.01, 0.0]));
    }
    #[test]
    fn parry_at_same_position_uses_full_look_direction() {
        let motion = parry_motion([0.0; 3], [0.0; 3], 0.0, 60.0);
        assert!((motion[2] - 0.75).abs() < 1e-9);
        assert_eq!(motion[1], 0.35);
    }
    #[test]
    fn phase_specific_rider_bindings() {
        let phase_one = Saved::default();
        let phase_two = Saved {
            phase_two: true,
            ..phase_one
        };
        assert_eq!(
            attack_for("ability_tertiary", phase_one, false),
            Some(Attack::Tail)
        );
        assert_eq!(attack_for("ability_tertiary", phase_one, true), None);
        assert_eq!(
            attack_for("ability_tertiary", phase_two, true),
            Some(Attack::Claw)
        );
        assert_eq!(
            attack_for("ability_primary", phase_two, false),
            Some(Attack::Barrage)
        );
        assert_eq!(attack_for("attack", phase_two, false), Some(Attack::Bite2));
        assert_eq!(
            attack_for(
                "attack",
                Saved {
                    horn_mode: true,
                    ..phase_one
                },
                false
            ),
            Some(Attack::Horn)
        );
    }
    #[test]
    fn live_attack_attribute_and_hunger_scale_released_abilities() {
        assert_eq!(Attack::Horn.scaled_damage(false, 0.25, Some(10.0)), 2.0);
        assert_eq!(Attack::Bite.scaled_damage(false, 0.5, Some(20.0)), 15.0);
        assert_eq!(Attack::Bite2.scaled_damage(true, 0.5, Some(20.0)), 25.0);
        assert_eq!(Attack::Claw.scaled_damage(true, 0.5, Some(20.0)), 12.0);
        assert_eq!(Attack::Claw.scaled_damage(true, 0.5, Some(0.0)), 6.0);
        assert_eq!(Attack::Claw.scaled_damage(true, 1.0, None), 12.0);
        assert_eq!(Attack::Tail.scaled_damage(false, 0.5, Some(20.0)), 4.0);
        assert_eq!(Attack::Horn.scaled_damage(false, 0.5, Some(0.0)), 4.0);
    }
    #[test]
    fn horn_pierces_armor_and_tail_deals_flat_damage() {
        for (armor, toughness) in [(0.0, 0.0), (20.0, 8.0), (30.0, 12.0)] {
            for (phase_two, pierce) in [(false, 3.0), (true, 5.0)] {
                let damage = Attack::Horn.damage(phase_two);
                let raw = penetrating_damage(Attack::Horn, phase_two, damage, armor, toughness);
                let expected = damage_after_armor(damage, (armor - pierce).max(0.0), toughness);
                assert!((damage_after_armor(raw, armor, toughness) - expected).abs() < 0.001);
            }
            let raw = penetrating_damage(Attack::Tail, false, 7.0, armor, toughness);
            assert!((damage_after_armor(raw, armor, toughness) - 7.0).abs() < 0.03);
        }
    }
    #[test]
    fn horn_resistance_does_not_cancel_vertical_lift() {
        assert_eq!(
            horn_motion([0.4, 0.0, 0.2], [0.0, 0.0, 1.0], true, 1.0, false),
            [0.4, 0.5, 0.2]
        );
        assert_eq!(
            horn_motion([0.4, 0.0, 0.2], [0.0, 0.0, 1.0], true, 0.0, true),
            [0.2, 0.9, 3.6]
        );
    }
    #[test]
    fn attack_priority_and_phase() {
        let ready = |_| true;
        assert_eq!(
            choose(false, 3.5, false, false, ready, 0, false),
            Some(Attack::Horn)
        );
        assert_eq!(
            choose(false, 4.0, false, false, ready, 34, false),
            Some(Attack::Tail)
        );
        assert_eq!(
            choose(false, 4.0, false, true, ready, 34, false),
            Some(Attack::Bite)
        );
        assert_eq!(
            choose(true, 4.0, false, false, ready, 29, false),
            Some(Attack::Barrage)
        );
        assert_eq!(
            choose(true, 4.0, false, false, ready, 30, false),
            Some(Attack::Claw)
        );
        assert_eq!(choose(true, 1.5, true, false, ready, 0, false), None);
        assert_eq!(
            choose(true, 1.45, true, false, ready, 0, false),
            Some(Attack::Bite2)
        );
    }
    #[test]
    fn mounted_barrage_filters_impact_allies_without_changing_ai_targeting() {
        assert!(Attack::Barrage.filters_impact_allies(true));
        assert!(!Attack::Barrage.filters_impact_allies(false));
        assert!(Attack::Tail.filters_impact_allies(false));
        assert!(!Attack::Horn.filters_impact_allies(true));
    }
    #[test]
    fn released_tracks() {
        assert_eq!((0..93).filter(|&t| Attack::Barrage.hit(t)).count(), 14);
        assert!(Attack::Tail.hit(12));
        assert_eq!(Attack::Shift.duration(true), 33);
        assert_eq!(Attack::Shift.duration(false), 21);
        assert_eq!(Attack::Horn.damage(true), 15.8);
    }
    #[test]
    fn tail_attack_rejects_swimming_and_hits_once_in_active_section() {
        assert!(tail_allowed(false, false, false));
        assert!(!tail_allowed(true, false, false));
        assert!(!tail_allowed(false, true, false));
        assert!(!tail_allowed(false, false, true));
        let mut state = State::default();
        assert!(!state.take_tail_hit(11));
        assert!(state.take_tail_hit(13));
        assert!(!state.take_tail_hit(13));
        assert!(!State::default().take_tail_hit(14));
        assert_eq!(Attack::Tail.moving_sound_ticks(), Some(50));
    }
    #[test]
    fn tail_sweep_uses_three_dimensional_forward_and_close_hit_range() {
        assert!(forward_target(
            [0.0, 5.0, 0.0],
            [0.0, 1.0, 0.0],
            5.0,
            13.8,
            3.92
        ));
        assert!(!forward_target(
            [0.0, 5.0, 0.0],
            [0.0, -1.0, 0.0],
            5.0,
            13.8,
            3.92
        ));
        assert!(forward_target(
            [0.0, 0.0, -3.0],
            [0.0, 0.0, 1.0],
            3.0,
            13.8,
            3.92
        ));
        assert_eq!(tail_motion([0.0; 3], [0.001, 0.0, 0.0]), [1.4, 0.2, 0.0]);
        assert_eq!(tail_motion([0.0; 3], [0.00001, 0.0, 0.0]), [0.0, 0.2, 0.0]);
    }
    #[test]
    fn claw_breaks_waterlogged_solids_but_not_liquids_or_unbreakable_blocks() {
        assert!(claw_breakable("minecraft:oak_fence[waterlogged=true]", 2.0));
        assert!(claw_breakable("minecraft:stone", 30.0));
        assert!(!claw_breakable("minecraft:water[level=2]", 0.0));
        assert!(!claw_breakable("minecraft:lava[level=0]", 0.0));
        assert!(!claw_breakable("minecraft:cave_air", 0.0));
        assert!(!claw_breakable("minecraft:bedrock", -1.0));
        assert!(!claw_breakable("minecraft:obsidian", 50.0));
    }
}
