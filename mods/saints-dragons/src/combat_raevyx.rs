//! Raevyx combat from 0.9.88: ground and air attacks, chain lightning and rider dive impact.
mod air;
pub(crate) mod learning;
use moddedmc_api::{
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mob_ai::goal_phase,
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, abilities::enemy, ai::random, flight, taming};

pub const TARGETING: u64 = 120;
pub const COMBAT: u64 = 121;
pub const STORM_COMMAND: u64 = 130;
const DATA: &str = "saintsdragons:raevyx_combat";
const RANGE: f64 = 64.0;
const STORM_DURATION: i32 = 1200;
const STORM_COOLDOWN: i32 = 4800;
const MAX_HEALTH: &str = "minecraft:max_health";
const SUPERCHARGE_HEALTH: &str = "saintsdragons:raevyx_supercharge_health";

pub fn require(
    content: moddedmc_api::content::Content,
    entities: moddedmc_api::entities::Entities,
) -> Result<(), moddedmc_api::InterfaceUnavailable> {
    use moddedmc_api::{content::WorldExtension, entities::EntitiesExtension};
    content.require_extension(WorldExtension::WeatherState)?;
    content.require_extension(WorldExtension::Raycast)?;
    entities.require_extension(EntitiesExtension::CombatEffects)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
enum Attack {
    Bite,
    Gore,
    Rend,
    Beam,
    Roar,
    Dash,
}

impl Attack {
    fn duration(self, burst: i32) -> i32 {
        match self {
            Self::Bite | Self::Gore => 8,
            Self::Rend => 70,
            Self::Beam => 20 + burst,
            Self::Roar => 30,
            Self::Dash => 27,
        }
    }

    fn clip(self, age: i32) -> &'static str {
        match self {
            Self::Bite => "lightning_bite",
            Self::Gore => "horn_gore",
            Self::Rend => "ground_rend",
            Self::Beam if age < 20 => "lightning_beam_start",
            Self::Beam => "lightning_beaming",
            Self::Roar => "roar",
            Self::Dash => "dash_forward_left",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct State {
    active: Option<Attack>,
    age: i32,
    target: i32,
    last_hurt: Option<i32>,
    last_owner_hurt: Option<i32>,
    cooldowns: [i32; 6],
    cadence: i32,
    major: i32,
    energy: f32,
    burst: i32,
    mobility: f32,
    decision: i32,
    ground_mode: u8,
    mode_ticks: i32,
    recent_damage: i32,
    ground_hurt_stamp: Option<i32>,
    mobility_lock: i32,
    beam_lock: i32,
    ai_airborne_tick: Option<u64>,
    landed_recovery_until: u64,
    saved_flying: bool,
    saved_landed_ticks: u64,
    roar_next: i32,
    roar_strikes: i32,
    roar_targets: Vec<i32>,
    roar_cursor: usize,
    hit_ids: Vec<i32>,
    hit_ticks: Vec<i32>,
    recent_aggro: Vec<RecentAggro>,
    direction: [f64; 3],
    beam_lost: i32,
    beam_aligning: i32,
    beam_blocked: i32,
    beam_retreat: i32,
    beam_retreat_used: bool,
    ai_dodge_cooldown: i32,
    beam_firing: i32,
    beam_aerial: bool,
    beam_air_pacing: bool,
    beam_needs_followup: bool,
    beam_pursuit_ticks: u8,
    beam_stop_ticks: i32,
    dive_ticks: i32,
    dive_drop: f64,
    dive_peak: f64,
    dive_rider: Option<i32>,
    rider_diving: bool,
    dive_sample_tick: u64,
    dive_sample_position: Option<[f64; 3]>,
    dive_ring_cooldown: u8,
    storm_age: Option<i32>,
    storm_air: bool,
    storm_cooldown: i32,
    #[serde(alias = "storm_invulnerability")]
    temp_invuln_ticks: Option<i32>,
    supercharge: i32,
    storm_timer_phase: u8,
    precharge_max: f32,
    rend_trail_left: Option<[f64; 3]>,
    rend_trail_right: Option<[f64; 3]>,
    rider: Option<i32>,
    secondary_since: Option<u64>,
    secondary_triggered: bool,
    beam_seen: u64,
    rider_cooldowns: [i32; 6],
    secondary_seen: u64,
    movement_seen: [u64; 3],
    depleted: bool,
    melee_mode: bool,
    flex_ticks: i32,
    flex_cooldown: i32,
    ascend: bool,
    descend: bool,
    accelerate: bool,
    key_pitch: bool,
    dash_left: bool,
}

#[derive(Deserialize, Serialize)]
struct RecentAggro {
    id: i32,
    expires: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: None,
            age: 0,
            target: 0,
            last_hurt: None,
            last_owner_hurt: None,
            cooldowns: [0; 6],
            cadence: 0,
            major: 0,
            energy: 1.0,
            burst: 40,
            mobility: 1.0,
            decision: 0,
            ground_mode: 0,
            mode_ticks: 0,
            recent_damage: 0,
            ground_hurt_stamp: None,
            mobility_lock: 0,
            beam_lock: 0,
            ai_airborne_tick: None,
            landed_recovery_until: 0,
            saved_flying: false,
            saved_landed_ticks: 0,
            roar_next: 6,
            roar_strikes: 0,
            roar_targets: Vec::new(),
            roar_cursor: 0,
            hit_ids: Vec::new(),
            hit_ticks: Vec::new(),
            recent_aggro: Vec::new(),
            direction: [0.0, 0.0, 1.0],
            beam_lost: 0,
            beam_aligning: 0,
            beam_blocked: 0,
            beam_retreat: 0,
            beam_retreat_used: false,
            ai_dodge_cooldown: 0,
            beam_firing: 0,
            beam_aerial: false,
            beam_air_pacing: false,
            beam_needs_followup: false,
            beam_pursuit_ticks: 0,
            beam_stop_ticks: 0,
            dive_ticks: 0,
            dive_drop: 0.0,
            dive_peak: 0.0,
            dive_rider: None,
            rider_diving: false,
            dive_sample_tick: 0,
            dive_sample_position: None,
            dive_ring_cooldown: 0,
            storm_age: None,
            storm_air: false,
            storm_cooldown: 0,
            temp_invuln_ticks: None,
            supercharge: 0,
            storm_timer_phase: 0,
            precharge_max: 0.0,
            rend_trail_left: None,
            rend_trail_right: None,
            rider: None,
            secondary_since: None,
            secondary_triggered: false,
            beam_seen: 0,
            rider_cooldowns: [0; 6],
            secondary_seen: 0,
            movement_seen: [0; 3],
            depleted: false,
            melee_mode: false,
            flex_ticks: 0,
            flex_cooldown: 0,
            ascend: false,
            descend: false,
            accelerate: false,
            key_pitch: false,
            dash_left: false,
        }
    }
}

impl State {
    // RideableDragonBase.handleRiderAction: the requested mode is latched by
    // start/stop edges, independently of movement input and control locks.
    fn update_pitch_request(&mut self, phase: u8, locked: bool) {
        use moddedmc_api::player_actions::{ACTION_PRESSED, ACTION_RELEASED};
        match phase {
            ACTION_PRESSED if !locked => self.key_pitch = true,
            ACTION_RELEASED => self.key_pitch = false,
            _ => {}
        }
    }

    fn update_rider_dive(&mut self, rider: Option<i32>, diving: bool) -> bool {
        let exited = rider.is_some() && self.dive_rider == rider && self.rider_diving && !diving;
        self.dive_rider = rider;
        self.rider_diving = rider.is_some() && diving;
        exited
    }

    fn clear_dive_charge(&mut self) {
        self.dive_ticks = 0;
        self.dive_drop = 0.0;
        self.dive_peak = 0.0;
        self.dive_ring_cooldown = 0;
    }

    fn dive_armed(&self) -> bool {
        self.dive_ticks >= 8 && self.dive_drop >= 12.0 && self.dive_peak >= 1.45
    }

    // The release charges only during a descending rider dive and emits a
    // sonic ring on the first armed tick, then after three cooldown ticks.
    fn charge_dive(&mut self, diving: bool, movement: Option<[f64; 3]>) -> bool {
        let Some(delta) = movement.filter(|d| diving && d[1] < 0.0) else {
            self.clear_dive_charge();
            return false;
        };
        self.dive_ticks += 1;
        self.dive_drop -= delta[1];
        self.dive_peak = self.dive_peak.max(flight::length_squared(delta).sqrt());
        if !self.dive_armed() {
            return false;
        }
        if self.dive_ring_cooldown > 0 {
            self.dive_ring_cooldown -= 1;
            return false;
        }
        self.dive_ring_cooldown = 3;
        true
    }

    fn note_aggro(&mut self, id: i32, now: u64) {
        let expires = now + 200;
        if let Some(entry) = self.recent_aggro.iter_mut().find(|entry| entry.id == id) {
            entry.expires = expires;
        } else {
            self.recent_aggro.push(RecentAggro { id, expires });
        }
    }

    fn note_chain_aggro(&mut self, hits: impl IntoIterator<Item = i32>, now: u64) {
        for id in hits {
            self.note_aggro(id, now);
        }
    }

    fn damage_multiplier(&self) -> f32 {
        if self.supercharge > 0 {
            crate::dragon_config::extra("raevyx", "summon_storm_supercharge_damage_multiplier", 2.0)
                .max(0.0) as f32
        } else {
            1.0
        }
    }

    fn extend_supercharge(&mut self, ticks: i32) -> bool {
        let was_charged = self.supercharge > 0;
        self.supercharge = self.supercharge.max(ticks.max(0));
        !was_charged && self.supercharge > 0
    }

    fn tick_supercharge(&mut self, age: Option<i32>) -> bool {
        if self.supercharge == 0 {
            return false;
        }
        self.supercharge = countdown(self.supercharge, age);
        self.supercharge == 0
    }

    fn temporary_invulnerability(&self) -> i32 {
        // Before this field was saved, the cast startup owned its entire duration.
        self.temp_invuln_ticks.unwrap_or_else(|| {
            self.storm_age
                .map_or(0, |age| (storm_timing(self.storm_air).1 - age).max(0))
        })
    }

    /// Use entity age for Java's five-tick cadence, retaining a phase when unavailable.
    fn storm_timer_age(&mut self, age: Option<i32>) -> i32 {
        self.storm_timer_phase = age.map_or_else(
            || (self.storm_timer_phase % 5 + 1) % 5,
            |age| age.rem_euclid(5) as u8,
        );
        i32::from(self.storm_timer_phase)
    }

    fn tick_temporary_invulnerability(&mut self, age: Option<i32>) {
        let ticks = self.temporary_invulnerability();
        if ticks > 0 {
            self.temp_invuln_ticks = Some(countdown(ticks, age));
        }
    }

    fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|nbt| fastnbt::from_bytes(&nbt).ok())
            .unwrap_or_default()
    }

    // Only cooldowns and resource counters survive the Java ability manager's load.
    fn reset_after_load(&mut self) {
        *self = Self {
            cooldowns: self.cooldowns.map(|ticks| ticks.max(0)),
            rider_cooldowns: self.rider_cooldowns.map(|ticks| ticks.max(0)),
            cadence: self.cadence.max(0),
            major: self.major.max(0),
            energy: if self.energy.is_finite() {
                self.energy.clamp(0.0, 1.0)
            } else {
                1.0
            },
            depleted: self.depleted,
            storm_cooldown: self.storm_cooldown.max(0),
            supercharge: self.supercharge.max(0),
            temp_invuln_ticks: Some(self.temporary_invulnerability().max(0)),
            precharge_max: self.precharge_max,
            saved_flying: self.saved_flying,
            saved_landed_ticks: self.saved_landed_ticks.min(38),
            ..Self::default()
        };
    }

    fn restore_flight(&mut self, now: u64, grounded: bool, wet: bool, stunned: bool) -> bool {
        self.landed_recovery_until = if grounded && !wet && !stunned {
            now + self.saved_landed_ticks
        } else {
            0
        };
        self.saved_flying &= !grounded && !wet && !stunned;
        self.saved_flying
    }

    fn clear_locked_movement(&mut self, flying: bool) {
        self.accelerate = false;
        if !flying {
            self.ascend = false;
            self.descend = false;
        }
    }

    fn save(&self, mob: Entity<'_>) {
        if let Ok(nbt) = fastnbt::to_bytes(self) {
            mob.set_data(DATA, &nbt);
        }
    }

    fn ready(&self, attack: Attack) -> bool {
        self.cooldowns[attack.index()] <= 0
            && self.cadence <= 0
            && (attack != Attack::Beam || !self.beam_needs_followup)
            && (!matches!(attack, Attack::Beam | Attack::Roar | Attack::Rend) || self.major <= 0)
    }

    fn ai_beam_ready(&self) -> bool {
        self.ready(Attack::Beam) && self.energy >= 0.6 && !self.depleted && self.mobility >= 0.25
    }

    /// RaevyxBeamAbility sets DATA_BEAMING for the active section, not the startup clip.
    fn beaming(&self) -> bool {
        self.active == Some(Attack::Beam) && self.age >= 20
    }

    fn record_beam_followup(&mut self) {
        self.beam_needs_followup = false;
        self.beam_pursuit_ticks = 0;
    }

    fn tick_beam_pursuit(
        &mut self,
        air_pacing: bool,
        movement: Option<[f64; 3]>,
        toward: Option<[f64; 3]>,
    ) {
        if !self.beam_needs_followup {
            return;
        }
        if air_pacing {
            self.record_beam_followup();
        } else if self.rider.is_none()
            && self.active.is_none()
            && movement
                .zip(toward)
                .is_some_and(|(m, t)| flight::length_squared(m) > 0.0025 && dot(m, t) > 0.0)
        {
            self.beam_pursuit_ticks += 1;
            if self.beam_pursuit_ticks >= 60 {
                self.record_beam_followup();
            }
        } else {
            self.beam_pursuit_ticks = 0;
        }
    }

    fn update_ground_mode(&mut self, gap: f64, hurt_stamp: Option<i32>) {
        if hurt_stamp.is_some() && hurt_stamp != self.ground_hurt_stamp {
            self.ground_hurt_stamp = hurt_stamp;
            self.recent_damage = 30;
        }
        if self.mode_ticks == 0 {
            self.mode_ticks = 6;
            // Pressure, space, evade/reposition. The latter two share attack odds.
            self.ground_mode = if (self.recent_damage > 0 && gap <= 14.0) || gap <= 5.0 {
                2
            } else if gap > 12.0 {
                1
            } else {
                0
            };
        }
    }

    /// Raevyx.handleAiLandingComplete / RideableFlyingDragon landed recovery.
    /// Only a recently observed AI flight can arm this transition; a rider,
    /// a plain fall, or an entity loaded on the ground must not arm it.
    fn update_landed_recovery(
        &mut self,
        now: u64,
        grounded: bool,
        wet: bool,
        ai_flight: bool,
        occupied: bool,
        fighting: bool,
    ) -> bool {
        if occupied {
            self.ai_airborne_tick = None;
            self.landed_recovery_until = 0;
            return false;
        }
        if wet {
            self.landed_recovery_until = 0;
            // Water touchdown still suppresses sleep, but skips the landed animation.
            return self
                .ai_airborne_tick
                .take()
                .is_some_and(|last| now >= last && now - last <= 1);
        }
        if !grounded {
            self.landed_recovery_until = 0;
            if ai_flight {
                self.ai_airborne_tick = Some(now);
            }
            return false;
        }
        if let Some(last) = self.ai_airborne_tick.take()
            && now >= last
            && now - last <= 1
        {
            self.landed_recovery_until = now + if fighting { 8 } else { 38 };
            return true;
        }
        false
    }

    fn landing_recovery_active(&self, now: u64) -> bool {
        self.landed_recovery_until > now && self.landed_recovery_until - now <= 38
    }

    fn finish(&mut self, _aerial: bool) {
        if let Some(attack) = self.active.take()
            && attack == Attack::Beam
            && self.rider.is_none()
        {
            self.cooldowns[attack.index()] = if self.beam_firing == 0 {
                40
            } else if self.beam_air_pacing {
                160 + random(81) as i32
            } else {
                300 + random(101) as i32
            };
            self.cadence = self.cadence.max(10);
            self.beam_needs_followup = self.beam_firing > 0 && !self.beam_air_pacing;
            self.beam_pursuit_ticks = 0;
        }
        self.hit_ids.clear();
        self.hit_ticks.clear();
        self.rend_trail_left = None;
        self.rend_trail_right = None;
    }

    fn start(&mut self, attack: Attack, target: i32, direction: [f64; 3]) {
        if self.rider.is_none() && matches!(attack, Attack::Bite | Attack::Gore | Attack::Rend) {
            self.record_beam_followup();
        }
        self.active = Some(attack);
        self.age = 0;
        self.target = target;
        self.direction = direction;
        self.hit_ids.clear();
        self.hit_ticks.clear();
        self.rend_trail_left = None;
        self.rend_trail_right = None;
        if self.rider.is_none() {
            // The Java ground and air behaviours request the same bite and
            // chain-lightning (roar) pacing. Only the beam's finish varies.
            let (cadence, cooldown, major) = match attack {
                Attack::Bite => (20, 20, 0),
                Attack::Gore => (20, 22, 0),
                Attack::Rend => (26, 400, 100),
                Attack::Beam => (12, 0, 40),
                Attack::Roar => (24, 70, 80),
                Attack::Dash => (27, 50, 0),
            };
            self.cadence = cadence;
            self.cooldowns[attack.index()] = cooldown;
            self.major = self.major.max(major);
        }
        if attack == Attack::Beam {
            self.beam_air_pacing = false;
            self.beam_stop_ticks = 0;
            self.burst = 40 + random(41) as i32;
            self.mobility = (self.mobility - 0.25).max(0.0);
            self.beam_lost = 0;
            self.beam_aligning = 0;
            self.beam_blocked = 0;
            self.beam_retreat = 0;
            self.beam_retreat_used = false;
            self.beam_firing = 0;
        }
        if attack == Attack::Dash {
            self.dash_left = !self.dash_left;
            self.mobility = (self.mobility - 0.62).max(0.0);
        }
    }

    fn drain_beam(&mut self, cost: f32) -> bool {
        self.energy = (self.energy - cost.max(0.0)).max(0.0);
        if self.energy <= 0.01 {
            self.depleted = true;
        }
        !self.depleted
    }
}

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let s = State::load(mob);
    let names = ["bite", "horn_gore", "ground_rend", "beam", "roar", "dash"];
    let cooldowns: std::collections::BTreeMap<_, _> = names.into_iter().zip(s.cooldowns).collect();
    serde_json::json!({
        "ability":s.active.map(|a| format!("{a:?}")), "age":s.age,
        "cooldowns":cooldowns,"cadence":s.cadence,"major":s.major,
        "decision":s.decision,"energy":s.energy,"supercharge":s.supercharge,
        "beamLost":s.beam_lost,"beamBlocked":s.beam_blocked
    })
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    flight::length_squared(flight::offset(a, b)).sqrt()
}

fn unit(delta: [f64; 3]) -> [f64; 3] {
    let length = flight::length_squared(delta).sqrt();
    if length > 1.0e-6 {
        delta.map(|x| x / length)
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn target_view(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<EntityView> {
    ENTITIES.get()?.with_entity(world, id, |target| {
        if !enemy(world, mob, target) || crate::eggs::is_juvenile(mob) {
            return None;
        }
        if target.as_player().is_some()
            && !taming::is_tamed(mob)
            && !wild_player_targetable(
                crate::dragon_config::aggressive_wild("raevyx"),
                MOB_AI
                    .get()
                    .and_then(|ai| ai.last_hurt_by(mob))
                    .is_some_and(|(attacker, _)| attacker == id),
                MOB_AI.get().and_then(|ai| ai.target(mob)) == Some(id),
            )
        {
            return None;
        }
        target.view()
    })?
}

fn wild_player_targetable(aggressive: bool, retaliating: bool, combat_source: bool) -> bool {
    aggressive || retaliating || combat_source
}

#[test]
fn wild_raevyx_targeting_requires_aggression_or_a_known_player() {
    assert!(!wild_player_targetable(false, false, false));
    assert!(wild_player_targetable(true, false, false));
    assert!(wild_player_targetable(false, true, false));
    assert!(wild_player_targetable(false, false, true));
}

fn passive_prey(kind: &str, retaliating: bool) -> bool {
    !retaliating && crate::hunt::prey_type("raevyx", kind)
}

fn bite_only_prey(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let retaliating = MOB_AI
        .get()
        .and_then(|ai| ai.last_hurt_by(mob))
        .is_some_and(|(attacker, _)| attacker == id);
    ENTITIES
        .get()
        .and_then(|e| e.with_entity(world, id, |t| passive_prey(t.type_id(), retaliating)))
        .unwrap_or(false)
}

fn center(entity: Entity<'_>) -> Option<[f64; 3]> {
    let body = entity.body()?;
    Some(std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5))
}

fn nearby(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    radius: f64,
) -> Vec<(i32, [f64; 3], f64)> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    let mut found: Vec<_> = entities
        .entities_in(
            world,
            at.map(|x| x - radius),
            at.map(|x| x + radius),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !enemy(world, mob, target) {
                        return None;
                    }
                    let body = target.body()?;
                    let center = center(target)?;
                    let d = flight::length_squared(std::array::from_fn(|i| {
                        (body.min[i] - at[i]).max(at[i] - body.max[i]).max(0.0)
                    }));
                    (d <= radius * radius).then_some((id, center, d))
                })
                .flatten()
        })
        .collect();
    found.sort_by(|a, b| a.2.total_cmp(&b.2));
    found
}

/// Vanilla sparks stand in for the custom LightningVisualEntity mesh.
fn arc(world: World<'_>, from: [f64; 3], to: [f64; 3]) {
    crate::vfx::arc(world, from, to, false, 5, 1.0);
    if let Some(effects) = EFFECTS.get() {
        effects.particles(
            world,
            "minecraft:electric_spark",
            std::array::from_fn(|i| (from[i] + to[i]) * 0.5),
            [0.06; 3],
            0.0,
            2,
        );
    }
}

fn sound_parameters(name: &str, volume: f32, roll: f32) -> (f32, f32) {
    match name {
        "bite" => (1.0, 0.95 + roll * 0.10),
        "lightning_beam_start" => (1.8, 0.9 + roll * 0.2),
        "lightning_beam_stop" => (1.6, 0.95 + roll * 0.15),
        "dive_impact" => (2.0, 0.9 + roll * 0.15),
        "ground_rend" => (1.4, 1.0),
        "horngore" => (1.3, 0.9 + roll * 0.2),
        "roar" => (1.4, 0.9 + roll * 0.15),
        "flex" => (1.4, 0.95 + roll * 0.05),
        _ => (volume, 1.0),
    }
}

// RaevyxLightningBeamLoopSound.java:59-60 scales the loop with body width.
fn beam_loop_volume(width: f64) -> f32 {
    1.2 + width.max(1.0) as f32 * 0.15
}

#[test]
fn beam_loop_volume_scales_with_body_width() {
    assert!((beam_loop_volume(0.5) - 1.35).abs() < 1e-6);
    assert!((beam_loop_volume(1.0) - 1.35).abs() < 1e-6);
    assert!((beam_loop_volume(3.0) - 1.65).abs() < 1e-6);
}

fn sound(world: World<'_>, mob: Entity<'_>, name: &str, volume: f32) {
    if let Some(effects) = EFFECTS.get() {
        let (volume, pitch) =
            sound_parameters(name, volume, random(1 << 24) as f32 / (1 << 24) as f32);
        let original = format!("saintsdragons:raevyx_{name}");
        if cfg!(feature = "original-assets") {
            match name {
                "flex" => {
                    crate::audio::play(world, mob, &original, volume, pitch);
                    return;
                }
                "lightning_beaming" => {
                    // RaevyxLightningBeamLoopSound: stop with the beam (bounded lifetime).
                    effects.start_entity_audio(
                        world,
                        mob.id(),
                        &original,
                        SOUND_NEUTRAL,
                        mob.body()
                            .map_or(1.4, |body| beam_loop_volume(body.max[0] - body.min[0])),
                        1.0,
                        800,
                        true,
                    );
                    return;
                }
                "lightning_beam_stop" => {
                    effects.stop_entity_audio(
                        world,
                        mob.id(),
                        "saintsdragons:raevyx_lightning_beaming",
                    );
                }
                _ => {}
            }
            crate::audio::moving(world, mob, &original, volume, pitch);
            return;
        }
        let event = "minecraft:entity.lightning_bolt.impact";
        effects.play_entity_sound(world, mob.id(), event, SOUND_NEUTRAL, volume, pitch);
    }
}

fn dragon(target: Entity<'_>) -> bool {
    MOBS.get()
        .and_then(|m| m.kind(target))
        .is_some_and(|kind| crate::spawns::DRAGONS.contains(&kind))
}

fn roar_strike_count(count: usize, roll: u64, charged: bool) -> i32 {
    let strikes = if count > 1 {
        (count * 2).clamp(3, 6) as i32
    } else {
        2 + roll as i32
    };
    strikes * if charged { 2 } else { 1 }
}

fn roar_target_order(
    mut chasers: Vec<(i32, f64)>,
    mut aggro: Vec<(i32, f64)>,
    current: Option<i32>,
) -> Vec<i32> {
    chasers.sort_by(|a, b| a.1.total_cmp(&b.1));
    aggro.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ids = Vec::new();
    for id in chasers
        .into_iter()
        .chain(aggro)
        .map(|(id, _)| id)
        .chain(current)
    {
        if !ids.contains(&id) {
            ids.push(id);
            if ids.len() == 6 {
                break;
            }
        }
    }
    ids
}

fn start_roar(
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut State,
    view: EntityView,
    current: Option<i32>,
) {
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING};
    let (Some(entities), Some(ai)) = (ENTITIES.get(), MOB_AI.get()) else {
        return;
    };
    let alive_distance = |id| {
        entities
            .with_entity(world, id, |t| {
                let v = t.view()?;
                (v.kind & ENTITY_LIVING != 0 && t.flags() & ENTITY_ALIVE != 0).then_some((
                    id,
                    flight::length_squared(flight::offset(v.position, view.position)),
                ))
            })
            .flatten()
    };
    let chasers = mob
        .body()
        .map(|body| {
            entities
                .entities_in(
                    world,
                    body.min.map(|v| v - 24.0),
                    body.max.map(|v| v + 24.0),
                    mob.id(),
                )
                .into_iter()
                .filter(|id| {
                    entities
                        .with_entity(world, *id, |t| {
                            ai.target(t)
                                .is_some_and(|id| id == mob.id() || Some(id) == state.rider)
                        })
                        .unwrap_or(false)
                })
                .filter_map(alive_distance)
                .collect()
        })
        .unwrap_or_default();
    let aggro = state
        .recent_aggro
        .iter()
        .filter(|entry| entry.expires >= moddedmc_api::tick_count())
        .filter_map(|entry| alive_distance(entry.id))
        .collect();
    let current = current.filter(|id| alive_distance(*id).is_some());
    state.roar_targets = roar_target_order(chasers, aggro, current);
    state.roar_strikes =
        roar_strike_count(state.roar_targets.len(), random(2), state.supercharge > 0);
    state.roar_cursor = 0;
    state.roar_next = 6;
}

fn roar_unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}

fn roar_arc_endpoint(center: [f64; 3], radius: f64, u: f64, v: f64, scale: f64) -> [f64; 3] {
    let theta = std::f64::consts::TAU * u;
    let y = 2.0 * v - 1.0;
    let r = (1.0 - y * y).sqrt();
    let length = radius * (0.4 + scale * 0.6);
    let direction = [r * theta.cos(), y, r * theta.sin()];
    std::array::from_fn(|i| center[i] + direction[i] * length)
}

fn roar_electrocute(world: World<'_>, target: Entity<'_>) {
    let (Some(body), Some(at), Some(effects)) = (target.body(), center(target), EFFECTS.get())
    else {
        return;
    };
    let radius = (body.max[0] - body.min[0]).max(body.max[2] - body.min[2]) * 0.6;
    for _ in 0..6 + random(5) {
        let from = roar_arc_endpoint(at, radius, roar_unit(), roar_unit(), roar_unit());
        let to = roar_arc_endpoint(at, radius, roar_unit(), roar_unit(), roar_unit());
        let steps = ((distance(from, to) * 4.0) as u32).max(2);
        for i in 0..=steps {
            let pos = std::array::from_fn(|axis| {
                from[axis] + (to[axis] - from[axis]) * f64::from(i) / f64::from(steps)
            });
            if !crate::vfx::storm_particle(world, pos, 0.8) {
                effects.particles(world, "minecraft:electric_spark", pos, [0.0; 3], 0.0, 1);
            }
        }
    }
}

fn electricity_immune(target: Entity<'_>) -> bool {
    crate::TAGS.get().is_some_and(|tags| {
        let kind = MOBS
            .get()
            .and_then(|m| m.kind(target))
            .unwrap_or_else(|| target.type_id());
        tags.contains("entity_type", "saintsdragons:immune_to/electricity", kind)
    })
}

fn chain_target(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    enemy(world, mob, target)
        && target.is_attackable().unwrap_or(true)
        && !electricity_immune(target)
        && (dragon(target) || MOBS.get().is_some_and(|m| m.pet_owner(target).is_none()))
}

/// Chain and beam use mobAttack against dragons, custom lightning against other targets.
/// Roar always uses the custom source.
fn lightning(world: World<'_>, mob: Entity<'_>, id: i32, amount: f32, dragon_melee: bool) -> bool {
    if let Some(entities) = ENTITIES.get() {
        return entities
            .with_entity(world, id, |target| {
                if !enemy(world, mob, target)
                    || (dragon_melee
                        && (electricity_immune(target) || !target.is_attackable().unwrap_or(true)))
                    || (!dragon_melee
                        && MOBS.get().and_then(|m| m.kind(target)) == Some("saintsdragons:raevyx"))
                {
                    return false;
                }
                let damage_type = if dragon_melee && dragon(target) {
                    "minecraft:mob_attack"
                } else {
                    "saintsdragons:raevyx_lightning"
                };
                target
                    .hurt_by(mob.id(), damage_type, amount)
                    .unwrap_or(false)
            })
            .unwrap_or(false);
    }
    false
}

/// RaevyxChainLightningAbility: nearest box, no revisits, falloff, isolated discharge.
fn chain(
    world: World<'_>,
    mob: Entity<'_>,
    start: i32,
    base: f32,
    radius: f64,
    jumps: i32,
    falloff: f32,
) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    let Some(mut at) = entities.with_entity(world, start, center).flatten() else {
        return Vec::new();
    };
    let mut hit = vec![start];
    let mut return_after_discharge = false;
    let mut amount = base;
    for index in 0..jumps {
        let next = nearby(world, mob, at, radius)
            .into_iter()
            .find(|(id, _, _)| {
                !hit.contains(id)
                    && entities
                        .with_entity(world, *id, |target| chain_target(world, mob, target))
                        .unwrap_or(false)
            });
        let Some((id, next_at, _)) = next else {
            if index == 0 {
                if entities.with_entity(world, start, |target| chain_target(world, mob, target))
                    == Some(true)
                {
                    lightning(world, mob, start, amount, true);
                    return_after_discharge = true;
                }
                arc(world, [at[0], at[1] + 0.35, at[2]], at);
                for _ in 0..2 {
                    let pos = at.map(|v| {
                        let radius = (-2.0 * roar_unit().max(f64::MIN_POSITIVE).ln()).sqrt();
                        v + radius * (std::f64::consts::TAU * roar_unit()).cos() * 0.08
                    });
                    crate::vfx::storm_particle(world, pos, 1.25);
                }
                if let Some(effects) = EFFECTS.get() {
                    effects.particles(world, "minecraft:electric_spark", at, [0.25; 3], 0.02, 10);
                }
            }
            break;
        };
        lightning(world, mob, id, amount, true);
        arc(world, at, next_at);
        hit.push(id);
        at = next_at;
        amount *= falloff;
    }
    if return_after_discharge {
        hit
    } else {
        hit.remove(0);
        hit
    }
}

fn melee(world: World<'_>, mob: Entity<'_>, id: i32, amount: f32, push: [f64; 3]) {
    if let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) {
        entities.with_entity(world, id, |target| {
            if enemy(world, mob, target)
                && ai.attack(
                    world,
                    mob,
                    id,
                    amount * crate::hunger::melee_multiplier(mob),
                )
                && let Some(view) = target.view()
            {
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: flight::add(view.motion, push),
                    ..Default::default()
                });
            }
        });
    }
}

/// Collider ray, ignoring fluids and other entities for line of sight.
pub(crate) fn clear_line(world: World<'_>, mob: Entity<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let distance_squared = flight::length_squared(flight::offset(to, from));
    if distance_squared < 1.0e-8 {
        return true;
    }
    let Some((block, _)) = world.raycast(from, to, Some(mob.id())) else {
        return false;
    };
    let Some(block) = block else {
        return true;
    };
    let origin = [block.x, block.y, block.z].map(f64::from);
    world.collision_shape(block).is_some_and(|shapes| {
        beam_collider_entry(from, to, origin, &shapes).is_some_and(|hit| {
            flight::length_squared(flight::offset(hit, from)) + 1.0e-6 >= distance_squared
        })
    })
}

fn damage_after_armor(damage: f32, armor: f32, toughness: f32) -> f32 {
    let reduction = (armor - damage / (2.0 + toughness / 4.0))
        .max(armor * 0.2)
        .min(20.0);
    damage * (1.0 - reduction / 25.0)
}

/// RaevyxHornGoreAbility.solveRawDamageForPostArmor.
fn gore_raw(damage: f32, armor: f32, toughness: f32, penetration: f32) -> f32 {
    let desired = damage_after_armor(damage, (armor - penetration).max(0.0), toughness);
    let mut lo = 0.0;
    let mut hi = (desired + 16.0).max(16.0);
    for _ in 0..8 {
        if damage_after_armor(hi, armor, toughness) >= desired {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if damage_after_armor(mid, armor, toughness) < desired {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// RaevyxGroundRendAbility.rawDamageForDesiredPostArmor.
fn rend_raw(desired: f32, armor: f32, toughness: f32) -> f32 {
    let mut lo = desired;
    let mut hi = desired.max(1.0);
    for _ in 0..8 {
        if damage_after_armor(hi, armor, toughness) >= desired {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..14 {
        let mid = (lo + hi) * 0.5;
        if damage_after_armor(mid, armor, toughness) < desired {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

fn armor_hit(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    raw: impl FnOnce(f32, f32) -> f32,
    motion: impl FnOnce(Entity<'_>, EntityView) -> [f64; 3],
) -> bool {
    if let Some(entities) = ENTITIES.get() {
        return entities
            .with_entity(world, id, |target| {
                if !enemy(world, mob, target) || !target.is_attackable().unwrap_or(true) {
                    return false;
                }
                let armor = target.attribute_value("minecraft:armor").unwrap_or(0.0) as f32;
                let toughness = target
                    .attribute_value("minecraft:armor_toughness")
                    .unwrap_or(0.0) as f32;
                target.hurt_by(
                    mob.id(),
                    "minecraft:mob_attack",
                    raw(armor.max(0.0), toughness),
                );
                if let Some(view) = target.view() {
                    target.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: motion(target, view),
                        ..Default::default()
                    });
                }
                true
            })
            .unwrap_or(false);
    }
    false
}

fn knockback_motion(
    mut motion: [f64; 3],
    dir: [f64; 3],
    strength: f64,
    resistance: f64,
    grounded: bool,
) -> [f64; 3] {
    let strength = strength * (1.0 - resistance);
    if strength > 0.0 {
        let dir = unit([dir[0], 0.0, dir[2]]);
        motion[0] = motion[0] * 0.5 + dir[0] * strength;
        motion[2] = motion[2] * 0.5 + dir[2] * strength;
        if grounded {
            motion[1] = (motion[1] * 0.5 + strength).min(0.4);
        }
    }
    motion
}

fn rend_speed(age: i32, ridden: bool) -> f64 {
    if !(20..55).contains(&age) {
        return 0.0;
    }
    let base = if ridden { 2.0 } else { 0.9 };
    base * (1.0 - 0.875 * (f64::from(age - 25) / 30.0).clamp(0.0, 1.0))
}

fn rend_trail_active(age: i32) -> bool {
    (20..40).contains(&age)
}

fn rend_bounds(
    min: [f64; 3],
    max: [f64; 3],
    position: [f64; 3],
    direction: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let width = max[0] - min[0];
    let height = max[1] - min[1];
    let mouth = [
        position[0] + direction[0] * width * 0.35,
        position[1] + height * 0.52,
        position[2] + direction[2] * width * 0.35,
    ];
    (
        std::array::from_fn(|i| (min[i] - 0.9).min(mouth[i] - 1.35)),
        std::array::from_fn(|i| (max[i] + 0.9).max(mouth[i] + 1.35)),
    )
}

fn dash_bounds(min: [f64; 3], max: [f64; 3], look: [f64; 3]) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let center =
        std::array::from_fn(|i| (min[i] + max[i]) * 0.5 + look[i] * (max[0] - min[0]) * 0.75);
    (
        std::array::from_fn(|i| (min[i] - 1.5).min(center[i] - 2.0)),
        std::array::from_fn(|i| (max[i] + 1.5).max(center[i] + 2.0)),
        center,
    )
}

fn dash_hit_ready(last_hit: Option<i32>, age: i32) -> bool {
    last_hit.is_none_or(|last| age - last >= 5)
}

fn tick_dash_hits(world: World<'_>, mob: Entity<'_>, state: &mut State, view: EntityView) {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return;
    };
    let (min, max, center) = dash_bounds(body.min, body.max, aim(view));
    let hits = if state.rider.is_some() {
        entities.entities_in(world, min, max, mob.id())
    } else {
        MOB_AI
            .get()
            .and_then(|ai| ai.target(mob))
            .into_iter()
            .collect()
    };
    // Old saved dashes only recorded IDs, without their hit ticks.
    if state.hit_ids.len() != state.hit_ticks.len() {
        state.hit_ids.clear();
        state.hit_ticks.clear();
    }
    for hit in hits {
        let previous = state.hit_ids.iter().position(|&old| old == hit);
        if !dash_hit_ready(previous.map(|i| state.hit_ticks[i]), state.age) {
            continue;
        }
        if entities.with_entity(world, hit, |target| {
            if !enemy(world, mob, target) {
                return false;
            }
            let Some(body) = target.body() else {
                return false;
            };
            if !(0..3).all(|i| body.min[i] < max[i] && body.max[i] > min[i]) {
                return false;
            }
            target.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                crate::dragon_config::damage("raevyx", "dash", 10.0),
            );
            if let Some(view) = target.view() {
                let outward = flight::offset(view.position, center);
                if outward[0].hypot(outward[2]) > 0.0 {
                    target.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: knockback_motion(
                            view.motion,
                            outward,
                            1.5,
                            target
                                .attribute_value("minecraft:knockback_resistance")
                                .unwrap_or(0.0),
                            view.on_ground,
                        ),
                        ..Default::default()
                    });
                }
            }
            true
        }) == Some(true)
        {
            if let Some(index) = previous {
                state.hit_ticks[index] = state.age;
            } else {
                state.hit_ids.push(hit);
                state.hit_ticks.push(state.age);
            }
        }
    }
}

#[test]
fn dash_damage_box_and_repeat_interval_match_release() {
    let (min, max, center) = dash_bounds([-2.0, 0.0, -2.0], [2.0, 2.0, 2.0], [0.0, 0.0, 1.0]);
    for (actual, expected) in min
        .into_iter()
        .chain(max)
        .chain(center)
        .zip([-3.5, -1.5, -3.5, 3.5, 3.5, 5.0, 0.0, 1.0, 3.0])
    {
        assert!((actual - expected).abs() < 1e-9);
    }
    assert!(dash_hit_ready(None, 1));
    assert!(!dash_hit_ready(Some(1), 5));
    assert!(dash_hit_ready(Some(1), 6));
}

fn can_fight(mob: Entity<'_>) -> bool {
    !crate::eggs::is_juvenile(mob)
        && !crate::stun::raevyx_stunned(mob)
        && State::load(mob).storm_age.is_none()
        && taming::order_name(mob) != "stay"
        && MOBS
            .get()
            .is_some_and(|mobs| mobs.passengers(mob).is_empty())
        && mob.vehicle().is_none()
}

fn hold_landed_recovery(mob: Entity<'_>, view: EntityView) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0, view.motion[1], 0.0],
        ..Default::default()
    });
}

pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    if !can_fight(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        return false;
    }
    let mut state = State::load(mob);
    let valid = |id| {
        target_view(world, mob, id).is_some_and(|v| distance(view.position, v.position) <= RANGE)
    };
    if ai.target(mob).is_some_and(|id| !valid(id)) {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let owner_hurt = taming::owner(mob)
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .and_then(|id| {
            entities
                .with_entity(world, id, |owner| ai.last_hurt_by(owner))
                .flatten()
        });
    if let Some((id, stamp)) = owner_hurt
        && state.last_owner_hurt != Some(stamp)
        && valid(id)
    {
        state.last_owner_hurt = Some(stamp);
        crate::senses::set_combat_target(ai, world, mob, Some(id));
    } else if let Some(id) = crate::senses::owner_attack(world, mob, valid) {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
    } else if let Some(threat) = crate::family::defend(world, mob) {
        if let Some(id) = threat.filter(|id| valid(*id)) {
            crate::senses::set_combat_target(ai, world, mob, Some(id));
        }
    } else if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && state.last_hurt != Some(stamp)
        && valid(id)
    {
        state.last_hurt = Some(stamp);
        crate::senses::set_combat_target(ai, world, mob, Some(id));
    }
    state.save(mob);
    false
}

/// GroundCombatBehaviour melee order and AirCombatBehaviour's bite/ranged thresholds.
#[cfg(test)]
fn choose(state: &State, gap: f64, aerial: bool, beam_ok: bool, roll: u64) -> Option<Attack> {
    choose_learned(
        state,
        gap,
        aerial,
        beam_ok,
        roll,
        learning::Expectation::default(),
    )
}

#[cfg(test)]
fn choose_learned(
    state: &State,
    gap: f64,
    aerial: bool,
    beam_ok: bool,
    roll: u64,
    expected: learning::Expectation,
) -> Option<Attack> {
    if !aerial && (3.4..=8.5).contains(&gap) && state.ready(Attack::Rend) {
        return Some(Attack::Rend);
    }
    if gap <= if aerial { 7.0 } else { 3.0 } && state.ready(Attack::Bite) {
        return Some(Attack::Bite);
    }
    if !aerial && gap <= 4.5 && state.ready(Attack::Gore) {
        return Some(Attack::Gore);
    }
    if beam_ok
        && gap
            >= if aerial {
                16.0 + expected.spacing()
            } else {
                12.0 + expected.spacing()
            }
        && gap <= 54.4
        && state.ai_beam_ready()
        && (roll as f64) < 65.0 * expected.weight()
    {
        return Some(Attack::Beam);
    }
    if gap <= if aerial { 40.0 } else { 18.0 }
        && (!aerial || gap >= 6.0)
        && state.ready(Attack::Roar)
        && roll < 5
    {
        return Some(Attack::Roar);
    }
    if !aerial && (8.0..=26.0).contains(&gap) && state.mobility >= 0.62 && state.ready(Attack::Dash)
    {
        return Some(Attack::Dash);
    }
    None
}

fn choose_ground(
    state: &mut State,
    gap: f64,
    beam_ok: bool,
    expected: learning::Expectation,
) -> Option<Attack> {
    if (3.4..=8.5).contains(&gap) && state.ready(Attack::Rend) {
        return Some(Attack::Rend);
    }
    if gap <= 18.0 && state.ready(Attack::Roar) && random(1000) < 45 {
        return Some(Attack::Roar);
    }
    if beam_ok
        && gap >= 12.0 + expected.spacing()
        && state.ai_beam_ready()
        && state.beam_lock == 0
        && state.decision == 0
    {
        state.decision = 10;
        let chance = match state.ground_mode {
            1 => 0.65,
            0 => 0.45,
            _ => 0.20,
        } * if state.recent_damage > 0 { 0.8 } else { 1.0 };
        if (random(1000) as f64) < chance * expected.weight() * 1000.0 {
            state.beam_lock = 30;
            return Some(Attack::Beam);
        }
    }
    if (8.0..=26.0).contains(&gap)
        && state.mobility >= 0.62
        && state.mobility_lock == 0
        && state.ready(Attack::Dash)
    {
        let chance = match state.ground_mode {
            1 => 0.20,
            0 => 0.14,
            _ => 0.06,
        } * if state.recent_damage > 0 { 0.75 } else { 1.0 };
        if (random(1000) as f64) < chance * 1000.0 {
            state.mobility_lock = 24;
            state.beam_lock = state.beam_lock.max(12);
            return Some(Attack::Dash);
        }
    }
    if gap <= 3.0 && state.ready(Attack::Bite) {
        return Some(Attack::Bite);
    }
    if gap <= 4.5 && state.ready(Attack::Gore) {
        return Some(Attack::Gore);
    }
    None
}

fn gap(mob: Entity<'_>, world: World<'_>, id: i32, view: EntityView, target: EntityView) -> f64 {
    let width = ENTITIES
        .get()
        .and_then(|e| e.with_entity(world, id, |target| target.body()).flatten())
        .map_or(0.6, |b| b.max[0] - b.min[0]);
    let own = mob.body().map_or(2.5, |b| b.max[0] - b.min[0]);
    (distance(view.position, target.position) - (width + own) * 0.5).max(0.0)
}

fn turn(mob: Entity<'_>, direction: [f64; 3], motion: Option<[f64; 3]>) {
    let yaw = direction[2].atan2(direction[0]).to_degrees() as f32 - 90.0;
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | if motion.is_some() { SET_MOTION } else { 0 },
        yaw,
        body_yaw: yaw,
        motion: motion.unwrap_or_default(),
        ..Default::default()
    });
}

pub fn combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| target_view(world, mob, id).map(|v| (id, v)));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => can_fight(mob) && target.is_some(),
        goal_phase::STOP => {
            air::reset(mob);
            let mut state = State::load(mob);
            if state.rider.is_none() {
                if state.active == Some(Attack::Beam) {
                    beam_stop_effects(world, mob, &mut state);
                }
                clear_beam_retreat(mob, &mut state);
                learning::finish(mob, learning::Outcome::Cancelled);
                state.finish(!view.on_ground);
                if ai.target(mob).is_none() {
                    state.ground_mode = 0;
                    state.mode_ticks = 0;
                    state.recent_damage = 0;
                    state.mobility_lock = 0;
                    state.beam_lock = 0;
                    state.mobility = 1.0;
                }
                state.save(mob);
            }
            if !can_fight(mob) {
                learning::clear(mob);
            } else {
                learning::observe(mob, None, !view.on_ground);
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let Some((id, target)) = target else {
                return false;
            };
            let mut state = State::load(mob);
            let now = moddedmc_api::tick_count();
            if air::rider_dodging(mob) {
                ai.stop(mob);
                return false;
            }
            let wet = crate::swim_route::wet(world, view.position);
            let occupied = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty())
                || mob.vehicle().is_some();
            if state.update_landed_recovery(now, view.on_ground, wet, false, occupied, true) {
                crate::roost::wake(mob, true, 60);
            }
            if state.landing_recovery_active(now) {
                hold_landed_recovery(mob, view);
                state.save(mob);
                return false;
            }
            let gap = gap(mob, world, id, view, target);
            let aerial = !view.on_ground;
            let delta = flight::offset(target.position, view.position);
            let dir = unit([delta[0], 0.0, delta[2]]);
            let from = center(mob).unwrap_or(view.position);
            let observation = ENTITIES.get().and_then(|entities| {
                entities
                    .with_entity(world, id, |t| {
                        let mobs = MOBS.get()?;
                        Some(learning::Observation {
                            uuid: mobs.uuid(t)?,
                            anchor: t.vehicle(),
                            center: center(t)?,
                            health: mobs.health(t)?.0,
                            hurt: mobs.last_hurt_by_mob(t),
                        })
                    })
                    .flatten()
            });
            let to = observation.map_or(target.position, |o| o.center);
            let visible = clear_line(world, mob, from, to);
            let expected = learning::observe(mob, observation.filter(|_| visible), aerial);
            let beam_ok = !bite_only_prey(world, mob, id)
                && MOBS
                    .get()
                    .and_then(|m| {
                        ENTITIES
                            .get()?
                            .with_entity(world, id, |t| m.health(t))
                            .flatten()
                    })
                    .is_some_and(|(hp, max)| hp > max * 0.25);
            let air_control = air::tick(
                world, mob, view, id, target, to, visible, beam_ok, expected, &state,
            );
            if matches!(air_control, air::Control::Flying(_)) && !view.on_ground && !wet {
                state.ai_airborne_tick = Some(now);
            }
            if let Some(attack) = state.active {
                if attack == Attack::Beam && state.target != id {
                    beam_stop_effects(world, mob, &mut state);
                    learning::finish(mob, learning::Outcome::Cancelled);
                    state.finish(aerial);
                    state.save(mob);
                    return false;
                }
                ai.stop(mob);
                tick_attack(world, mob, &mut state, attack, view, target, gap);
                state.save(mob);
                return false;
            }
            let mut choice = match air_control {
                air::Control::Flying(choice) => choice,
                air::Control::Ground if visible => {
                    state.update_ground_mode(gap, ai.last_hurt_by(mob).map(|(_, stamp)| stamp));
                    choose_ground(&mut state, gap, beam_ok, expected)
                }
                air::Control::Ground => None,
            };
            // The ground AI only starts a beam after its tracked shot is
            // aligned at the shorter startup range. Aim before spending the
            // mobility budget or playing the windup.
            let mut ground_beam_direction = None;
            if choice == Some(Attack::Beam) && matches!(air_control, air::Control::Ground) {
                let origin = beam_fallback(view);
                let wanted = learning::predict(mob, 0.0, 2.0)
                    .map(|point| unit(flight::offset(point, origin)));
                if let Some(wanted) = wanted {
                    let direction = ai_beam_aim(
                        aim_angles(f64::from(view.head_yaw), f64::from(view.pitch)),
                        wanted,
                        f64::from(view.body_yaw),
                        false,
                    );
                    apply_ai_beam_facing(mob, view, wanted, direction, false);
                    let origin = beam_fallback(mob.view().unwrap_or(view));
                    let aligned = ENTITIES.get().is_some_and(|entities| {
                        entities
                            .with_entity(world, id, |t| {
                                t.body().is_some_and(|body| {
                                    assess_beam_shot(
                                        origin,
                                        direction,
                                        body,
                                        RANGE * 0.85,
                                        |point| clear_line(world, mob, origin, point),
                                    ) == BeamShot::Aligned
                                })
                            })
                            .unwrap_or(false)
                    });
                    if aligned {
                        ground_beam_direction = Some(direction);
                    }
                }
                if ground_beam_direction.is_none() {
                    state.beam_lock = 0;
                    choice = None;
                }
            }
            if let Some(attack) = choice {
                state.start(attack, id, dir);
                if attack == Attack::Beam {
                    let flight = matches!(air_control, air::Control::Flying(_));
                    learning::begin(mob, view.position, flight);
                    state.beam_aerial = flight;
                    state.beam_air_pacing =
                        air::uses_air_target_pacing(world, mob, id, flight && aerial && !wet);
                    state.direction = if flight {
                        let aimed = mob.view().unwrap_or(view);
                        aim_angles(f64::from(aimed.head_yaw), f64::from(aimed.pitch))
                    } else {
                        ground_beam_direction.unwrap_or_else(|| {
                            aim_angles(f64::from(view.head_yaw), f64::from(view.pitch))
                        })
                    };
                }
                if attack == Attack::Roar {
                    start_roar(world, mob, &mut state, view, Some(id));
                }
                sound(
                    world,
                    mob,
                    match attack {
                        Attack::Bite => "bite",
                        Attack::Gore => "horngore",
                        Attack::Rend => "ground_rend",
                        Attack::Beam => "lightning_beam_start",
                        Attack::Roar => "roar",
                        Attack::Dash => "dash",
                    },
                    1.3,
                );
                ai.stop(mob);
                if matches!(air_control, air::Control::Ground) && attack != Attack::Beam {
                    turn(mob, dir, None);
                }
                state.save(mob);
                return false;
            }
            ai.look_at(mob, to);
            if matches!(air_control, air::Control::Flying(_)) {
                state.save(mob);
                return false;
            }
            let target_width = ENTITIES
                .get()
                .and_then(|e| e.with_entity(world, id, |t| t.body()).flatten())
                .map_or(0.6, |b| b.max[0] - b.min[0]);
            let own_width = mob.body().map_or(2.5, |b| b.max[0] - b.min[0]);
            let (anchor, anchor_width) =
                crate::swim_route::ground_anchor(world, id, target.position, target_width);
            let movement_gap =
                (distance(view.position, anchor) - (own_width + anchor_width) * 0.5).max(0.0);
            if movement_gap > 4.5 || !visible {
                if !ai.navigating(mob) || moddedmc_api::tick_count().is_multiple_of(5) {
                    ai.walk_to(mob, anchor, 1.45);
                }
            } else {
                ai.stop(mob);
                turn(mob, dir, None);
            }
            state.save(mob);
            false
        }
        _ => false,
    }
}

fn tick_attack(
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut State,
    attack: Attack,
    view: EntityView,
    target: EntityView,
    gap: f64,
) {
    state.age += 1;
    let age = state.age;
    if attack == Attack::Roar
        && let Some(effects) = EFFECTS.get()
    {
        crate::config::screen_shake(effects, world, mob.id(), 25.0, 1.0, 0, 0.34);
    }
    let id = state.target;
    let dir = state.direction;
    if attack == Attack::Rend {
        crate::particles::rend(world, mob, view, age, dir);
    }
    match attack {
        Attack::Bite if age == 3 => {
            if let Some(id) = bite_target(world, mob, view, state.rider.is_some()) {
                melee(
                    world,
                    mob,
                    id,
                    crate::dragon_config::damage("raevyx", "bite", 15.0)
                        * state.damage_multiplier(),
                    [0.0; 3],
                );
                state.note_aggro(id, moddedmc_api::tick_count());
                let hits = chain(
                    world,
                    mob,
                    id,
                    10.0 * state.damage_multiplier(),
                    8.0,
                    5,
                    0.75,
                );
                state.note_chain_aggro(hits, moddedmc_api::tick_count());
            }
        }
        Attack::Gore if gore_active(age) => {
            let mult = state.damage_multiplier();
            let damage = crate::dragon_config::damage("raevyx", "horn_gore", 15.0)
                * mult
                * crate::hunger::melee_multiplier(mob);
            let (penetration, strength, lift) = gore_parameters(state.supercharge > 0);
            let look = aim(view);
            for hit in gore_targets(world, mob, view, state.rider.is_some(), age == 3) {
                if state.hit_ids.contains(&hit) {
                    continue;
                }
                if armor_hit(
                    world,
                    mob,
                    hit,
                    |armor, toughness| gore_raw(damage, armor, toughness, penetration),
                    |target, view| {
                        let mut motion = knockback_motion(
                            view.motion,
                            look,
                            strength,
                            target
                                .attribute_value("minecraft:knockback_resistance")
                                .unwrap_or(0.0),
                            view.on_ground,
                        );
                        motion[1] = motion[1].max(lift);
                        motion
                    },
                ) {
                    state.hit_ids.push(hit);
                    state.note_aggro(hit, moddedmc_api::tick_count());
                }
            }
        }
        Attack::Rend => {
            if (state.rider.is_none() && flight::active(mob.id()))
                || matches!(
                    world.fluid_id(flight::cell(view.position)).as_deref(),
                    Some("minecraft:water" | "minecraft:flowing_water")
                )
            {
                if state.rider.is_some() {
                    state.rider_cooldowns[Attack::Rend.index()] = 32;
                }
                state.finish(true);
                return;
            }
            if age < 20 && state.rider.is_none() {
                return;
            }
            if let Some(rider) = state.rider {
                let look = ENTITIES
                    .get()
                    .and_then(|e| e.with_entity(world, rider, |r| r.view()).flatten())
                    .unwrap_or(view);
                let yaw = f64::from(look.yaw).to_radians();
                state.direction = [-yaw.sin(), 0.0, yaw.cos()];
            } else if gap > 6.0 && (20..50).contains(&age) {
                let d = flight::offset(target.position, view.position);
                state.direction = unit([d[0], 0.0, d[2]]);
            }
            let dir = state.direction;
            let speed = rend_speed(age, state.rider.is_some());
            if rend_trail_active(age) {
                let mut anchors = [state.rend_trail_left, state.rend_trail_right];
                crate::particles::rend_trail(world, mob, view, dir, speed, &mut anchors);
                [state.rend_trail_left, state.rend_trail_right] = anchors;
            }
            turn(
                mob,
                dir,
                Some([dir[0] * speed, view.motion[1], dir[2] * speed]),
            );
            if speed > 0.0
                && (age < 50 || state.rider.is_some())
                && let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body())
            {
                let (min, max) = rend_bounds(body.min, body.max, view.position, dir);
                for hit in entities.entities_in(world, min, max, mob.id()) {
                    let previous = state.hit_ids.iter().position(|&old| old == hit);
                    if previous.is_some_and(|index| age - state.hit_ticks[index] < 5) {
                        continue;
                    }
                    let supercharged = state.supercharge > 0;
                    if armor_hit(
                        world,
                        mob,
                        hit,
                        |armor, toughness| {
                            rend_raw(if supercharged { 10.0 } else { 5.0 }, armor, toughness)
                        },
                        |target, view| {
                            knockback_motion(
                                view.motion,
                                dir,
                                0.55,
                                target
                                    .attribute_value("minecraft:knockback_resistance")
                                    .unwrap_or(0.0),
                                view.on_ground,
                            )
                        },
                    ) {
                        if let Some(index) = previous {
                            state.hit_ticks[index] = age;
                        } else {
                            state.hit_ids.push(hit);
                            state.hit_ticks.push(age);
                        }
                        state.note_aggro(hit, moddedmc_api::tick_count());
                        if supercharged
                            && let (Some(effects), Some(at)) = (
                                EFFECTS.get(),
                                entities
                                    .with_entity(world, hit, |t| t.view().map(|v| v.position))
                                    .flatten(),
                            )
                        {
                            effects.spawn_visual_lightning(world, at);
                        }
                    }
                }
            }
        }
        Attack::Beam if state.rider.is_some() => {
            if age >= 20 {
                if age > 20
                    && !state.drain_beam(crate::dragon_config::extra(
                        "raevyx",
                        "beam_drain_per_tick",
                        0.014,
                    ) as f32)
                {
                    stop_rider_beam(world, mob, state);
                    return;
                }
                if age == 20 {
                    sound(world, mob, "lightning_beaming", 1.3);
                }
                rider_beam(world, mob, mob.view().unwrap_or(view), state);
            }
        }
        Attack::Beam => {
            let Some(entities) = ENTITIES.get() else {
                return;
            };
            let Some((to, hp, max)) = entities
                .with_entity(world, id, |t| {
                    let (hp, max) = MOBS.get()?.health(t)?;
                    Some((center(t)?, hp, max))
                })
                .flatten()
            else {
                beam_stop_effects(world, mob, state);
                learning::finish(mob, learning::Outcome::Cancelled);
                state.finish(!view.on_ground);
                return;
            };
            let from = beam_fallback(view);
            let aerial = !view.on_ground;
            let half_width_sum = (mob.body().map_or(2.5, |b| b.max[0] - b.min[0])
                + entities
                    .with_entity(world, id, |t| t.body())
                    .flatten()
                    .map_or(0.6, |b| b.max[0] - b.min[0]))
                * 0.5;
            let horizontal_gap = (target.position[0] - view.position[0])
                .hypot(target.position[2] - view.position[2])
                - half_width_sum;
            let wet = beam_in_water(mob.water_contact(), || {
                crate::swim_route::wet(world, view.position)
            });
            if hp <= max * 0.25
                || (!state.beam_aerial && (aerial || wet || gap <= 4.5 || horizontal_gap <= 1.0))
            {
                let outcome = if hp <= max * 0.25 {
                    learning::Outcome::ResponseOnly
                } else if state.beam_firing >= 8 {
                    learning::Outcome::Completed
                } else {
                    learning::Outcome::ResponseOnly
                };
                learning::finish(mob, outcome);
                beam_stop_effects(world, mob, state);
                state.finish(!view.on_ground);
                return;
            }
            if flight_pass_cancellable(state.beam_aerial, aerial, wet, age)
                && let Some(predicted) = learning::predict(mob, 4.0, 6.0)
                && flight_pass_overextended(
                    center(mob).unwrap_or(view.position),
                    to,
                    predicted,
                    view.motion,
                    crate::combat::air::forward(view.body_yaw),
                    half_width_sum + 3.0,
                )
            {
                learning::finish(
                    mob,
                    if state.beam_firing >= 8 {
                        learning::Outcome::Completed
                    } else {
                        learning::Outcome::ResponseOnly
                    },
                );
                beam_stop_effects(world, mob, state);
                state.finish(aerial);
                return;
            }
            let visible = clear_line(world, mob, from, to);
            if state.beam_retreat > 0 {
                if state.beam_retreat > 2 {
                    let back =
                        unit([-state.direction[0], 0.0, -state.direction[2]]).map(|v| v * 0.6);
                    if !retreat_clear(world, mob, back, 1) {
                        beam_stop_effects(world, mob, state);
                        learning::finish(mob, learning::Outcome::Blocked);
                        state.finish(aerial);
                        return;
                    }
                    turn(mob, state.direction, Some(back));
                } else {
                    turn(mob, state.direction, Some([0.0, view.motion[1], 0.0]));
                }
                state.beam_retreat -= 1;
            } else {
                if visible && let Some(prediction) = learning::predict(mob, 0.0, 2.0) {
                    let wanted = unit(flight::offset(prediction, from));
                    if flight::length_squared(wanted) > 0.0 {
                        let body = f64::from(view.body_yaw);
                        state.direction = ai_beam_aim(state.direction, wanted, body, aerial);
                        apply_ai_beam_facing(mob, view, wanted, state.direction, aerial);
                    }
                }
                if !state.beam_aerial && age >= 32 && gap <= 8.0 {
                    let horizontal = unit([state.direction[0], 0.0, state.direction[2]]);
                    let toward = unit([
                        target.position[0] - view.position[0],
                        0.0,
                        target.position[2] - view.position[2],
                    ]);
                    let back = horizontal.map(|v| -0.6 * v);
                    let blocked = air::rider_dodging(mob)
                        || mob.vehicle().is_some()
                        || !MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
                        || !retreat_clear(world, mob, back, 10);
                    if state.beam_retreat_used || dot(horizontal, toward) < 0.5 || blocked {
                        learning::finish(
                            mob,
                            if blocked {
                                learning::Outcome::Blocked
                            } else if state.beam_firing >= 8 {
                                learning::Outcome::Completed
                            } else {
                                learning::Outcome::ResponseOnly
                            },
                        );
                        beam_stop_effects(world, mob, state);
                        state.finish(aerial);
                        return;
                    }
                    state.beam_retreat_used = true;
                    state.beam_retreat = 11;
                    state.ai_dodge_cooldown = state.ai_dodge_cooldown.max(30);
                    turn(mob, state.direction, Some(back));
                }
            }
            // Raevyx.java:1039-1061 samples the anchor again after aim refresh.
            // Use the same updated origin for shot grace, damage, wires and VFX.
            let (from, _) = beam_path(view, mob.view(), state.direction);
            let shot = entities
                .with_entity(world, id, |t| {
                    t.body().map(|body| {
                        assess_beam_shot(from, state.direction, body, RANGE, |point| {
                            clear_line(world, mob, from, point)
                        })
                    })
                })
                .flatten()
                .unwrap_or(BeamShot::Blocked);
            if state.beam_retreat == 0
                && !shot_grace(state, shot == BeamShot::Aligned, shot.obstructed(), aerial)
            {
                let outcome = if shot == BeamShot::Blocked {
                    learning::Outcome::Blocked
                } else if state.beam_firing >= 8 {
                    learning::Outcome::Completed
                } else {
                    learning::Outcome::ResponseOnly
                };
                learning::finish(mob, outcome);
                beam_stop_effects(world, mob, state);
                state.finish(aerial);
                return;
            }
            if age >= 20 {
                if age > 20
                    && !state.drain_beam(crate::dragon_config::extra(
                        "raevyx",
                        "beam_drain_per_tick",
                        0.014,
                    ) as f32)
                {
                    beam_stop_effects(world, mob, state);
                    learning::finish(mob, learning::Outcome::Cancelled);
                    state.finish(!view.on_ground);
                    return;
                }
                if age == 20 {
                    learning::release(mob);
                    sound(world, mob, "lightning_beaming", 1.3);
                }
                // The initial shot on section entry does not count as an active tick.
                state.beam_firing += i32::from(age > 20);
                let impact = clipped_beam(world, mob, from, state.direction);
                beam_wires(world, mob, from, impact, 0.75);
                let damage = crate::dragon_config::damage("raevyx", "lightning_beam", 20.0)
                    * state.damage_multiplier();
                if let Some((uuid, hit, mercy)) = entities
                    .with_entity(world, id, |target| {
                        let uuid = MOBS.get()?.uuid(target)?;
                        if !enemy(world, mob, target) {
                            return None;
                        }
                        if electricity_immune(target) {
                            return Some((uuid, false, false));
                        }
                        let hit = beam_hit(
                            world,
                            mob,
                            target,
                            from,
                            impact,
                            0.55,
                            damage.min((hp - max * 0.25).max(0.0)),
                        )?;
                        let mercy = hit
                            && MOBS
                                .get()?
                                .health(target)
                                .is_some_and(|(hp, max)| hp <= max * 0.25);
                        Some((uuid, hit, mercy))
                    })
                    .flatten()
                {
                    learning::contact(mob, uuid, hit);
                    if mercy {
                        beam_stop_effects(world, mob, state);
                        learning::finish(mob, learning::Outcome::ResponseOnly);
                        state.finish(aerial);
                        return;
                    }
                }
                if beam_visual_due(age) {
                    crate::vfx::beam(world, mob, from, impact);
                }
            }
        }
        Attack::Roar
            if (6..18).contains(&age) && age >= state.roar_next && state.roar_strikes > 0 =>
        {
            if let Some(entities) = ENTITIES.get() {
                let count = state.roar_targets.len();
                for _ in 0..count {
                    let id = state.roar_targets[state.roar_cursor % count];
                    state.roar_cursor += 1;
                    let Some(target) = target_view(world, mob, id) else {
                        continue;
                    };
                    if let Some(effects) = EFFECTS.get() {
                        let mut at = target.position;
                        at[0] += roar_unit() * 2.0 - 1.0;
                        at[2] += roar_unit() * 2.0 - 1.0;
                        effects.spawn_visual_lightning(world, at);
                    }
                    lightning(world, mob, id, 5.0, false);
                    entities.with_entity(world, id, |t| {
                        t.add_effect("minecraft:slowness", 30, 5, false, true);
                        t.add_effect("minecraft:weakness", 30, 0, false, true);
                        t.add_effect("minecraft:blindness", 20, 0, false, true);
                        roar_electrocute(world, t);
                    });
                    break;
                }
            }
            state.roar_strikes -= 1;
            state.roar_next = age + 7 + random(6) as i32;
        }
        Attack::Dash => {
            if state.rider.is_some() {
                state.direction = aim_angles(f64::from(view.yaw), 0.0);
            }
            let dir = state.direction;
            let speed = dash_speed(age, if state.rider.is_some() { 32.0 } else { 30.0 });
            if age % 4 == 0 {
                crate::vfx::burst(
                    world,
                    view.position,
                    1.5,
                    "shared/lightning/slash_line/slash_line",
                    14,
                    false,
                );
            }
            turn(
                mob,
                dir,
                Some([dir[0] * speed, view.motion[1], dir[2] * speed]),
            );
            tick_dash_hits(world, mob, state, view);
        }
        _ => {}
    }
    if age >= attack.duration(state.burst) {
        if attack == Attack::Beam {
            beam_stop_effects(world, mob, state);
            if state.rider.is_none() {
                learning::finish(mob, learning::Outcome::Completed);
            }
        }
        if state.rider.is_some() {
            state.rider_cooldowns[attack.index()] = match attack {
                Attack::Bite | Attack::Gore => 3,
                Attack::Rend => 32,
                Attack::Roar => 30,
                Attack::Dash => state.rider_cooldowns[Attack::Dash.index()],
                _ => 0,
            };
            state.active = None;
            state.hit_ids.clear();
            state.hit_ticks.clear();
        } else {
            state.finish(!view.on_ground);
        }
    }
}

/// RaevyxDiveImpactAbility: scale from peak downward flight speed, and chain from nearest hit.
fn impact_stats(speed: f64) -> (f64, f32, f64, f64) {
    let power = ((speed - 1.45) / (3.25 - 1.45)).clamp(0.0, 1.0);
    (
        power,
        (8.0 + (speed - 1.45) * 20.0).clamp(8.0, 40.0) as f32,
        7.0 + 5.0 * power,
        0.8 + 1.2 * power,
    )
}

fn impact(world: World<'_>, mob: Entity<'_>, state: &mut State, speed: f64) {
    let (power, damage, radius, knockback) = impact_stats(speed);
    if let Some(effects) = EFFECTS.get() {
        crate::config::screen_shake(
            effects,
            world,
            mob.id(),
            25.0,
            (0.7 + 0.5 * power) as f32,
            10 + (power * 6.0).floor() as u32,
            0.34,
        );
    }
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return;
    };
    let at = [
        (body.min[0] + body.max[0]) * 0.5,
        body.min[1],
        (body.min[2] + body.max[2]) * 0.5,
    ];
    crate::particles::dive_impact(world, at, power, mob.view().map_or(0.0, |v| v.yaw));
    let inflate = [radius, (radius * 0.6).max(3.0), radius];
    let min = std::array::from_fn(|i| body.min[i] - inflate[i]);
    let max = std::array::from_fn(|i| body.max[i] + inflate[i]);
    let mut closest: Option<(i32, f64)> = None;
    for id in entities.entities_in(world, min, max, mob.id()) {
        let found = entities
            .with_entity(world, id, |target| {
                if !enemy(world, mob, target) || !target.is_attackable().unwrap_or(true) {
                    return None;
                }
                let b = target.body()?;
                let v = target.view()?;
                let gap = [0, 2].map(|i| (b.min[i] - at[i]).max(at[i] - b.max[i]).max(0.0));
                if gap[0] * gap[0] + gap[1] * gap[1] > radius * radius {
                    return None;
                }
                let d = flight::offset(v.position, at);
                let outward = impact_outward(d);
                target.hurt_by(mob.id(), "minecraft:mob_attack", damage);
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: flight::add(
                        v.motion,
                        [
                            outward[0] * knockback,
                            0.3 + power * 0.35,
                            outward[2] * knockback,
                        ],
                    ),
                    ..Default::default()
                });
                Some(flight::length_squared(d))
            })
            .flatten();
        if let Some(d) = found
            && closest.is_none_or(|(_, old)| d < old)
        {
            closest = Some((id, d));
        }
    }
    if let Some((id, _)) = closest {
        let hits = chain(
            world,
            mob,
            id,
            (7.0 + 8.0 * power) as f32 * state.damage_multiplier(),
            12.0,
            4,
            0.8,
        );
        state.note_chain_aggro(hits, moddedmc_api::tick_count());
    }
    if let Some(effects) = EFFECTS.get() {
        let (volume, pitch) = sound_parameters(
            "dive_impact",
            2.0,
            random(1 << 24) as f32 / (1 << 24) as f32,
        );
        let event = if cfg!(feature = "original-assets") {
            "saintsdragons:raevyx_dive_impact"
        } else {
            "minecraft:entity.lightning_bolt.impact"
        };
        effects.play_sound(
            world,
            dive_impact_sound_position(mob.view(), at),
            event,
            SOUND_NEUTRAL,
            volume,
            pitch,
        );
    }
}

// RaevyxDiveImpactAbility.java:164-165 uses the dragon's blockPosition,
// independently of the bounding-box origin used for damage and particles.
fn dive_impact_sound_position(view: Option<EntityView>, impact_origin: [f64; 3]) -> [f64; 3] {
    view.map_or(impact_origin, |view| view.position)
        .map(f64::floor)
}

fn impact_outward(delta: [f64; 3]) -> [f64; 3] {
    let horizontal = [delta[0], 0.0, delta[2]];
    if flight::length_squared(horizontal) < 1.0e-4 {
        [0.0, 0.0, 1.0]
    } else {
        unit(horizontal)
    }
}

/// The release uses an inflated target box clipped against the rider's beam segment.
fn melee_sweep(
    position: [f64; 3],
    body_yaw: f32,
    width: f64,
    height: f64,
    range: f64,
    horizontal: f64,
    vertical: f64,
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let yaw = f64::from(body_yaw).to_radians();
    let direction = [-yaw.sin(), 0.0, yaw.cos()];
    let mut origin = flight::add(position, direction.map(|d| d * (width * 0.35 + 2.0)));
    origin[1] += height * 0.52;
    let end = flight::add(origin, direction.map(|d| d * range));
    let inflation = [horizontal, vertical, horizontal];
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - inflation[i]);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + inflation[i]);
    (origin, min, max)
}

fn bite_target(world: World<'_>, mob: Entity<'_>, view: EntityView, ridden: bool) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let body = mob.body()?;
    let (origin, min, max) = melee_sweep(
        view.position,
        view.body_yaw,
        body.max[0] - body.min[0],
        body.max[1] - body.min[1],
        6.0,
        3.75,
        3.4,
    );
    crate::debug::ability_box(world, mob, min, max, 0x33D1FF);
    if !ridden
        && let Some(id) = MOB_AI.get().and_then(|ai| ai.target(mob))
        && entities.with_entity(world, id, |t| {
            enemy(world, mob, t) && t.is_attackable().unwrap_or(true)
        }) == Some(true)
    {
        return Some(id);
    }
    entities
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !enemy(world, mob, target) || !target.is_attackable().unwrap_or(true) {
                        return None;
                    }
                    let body = target.body()?;
                    let d = flight::length_squared(std::array::from_fn(|i| {
                        (body.min[i] - origin[i])
                            .max(origin[i] - body.max[i])
                            .max(0.0)
                    }));
                    Some((id, d))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn gore_active(age: i32) -> bool {
    (3..5).contains(&age)
}

fn gore_parameters(supercharged: bool) -> (f32, f64, f64) {
    if supercharged {
        (4.0, 2.8, 0.7)
    } else {
        (2.0, 1.4, 0.35)
    }
}

fn gore_targets(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    ridden: bool,
    debug: bool,
) -> Vec<i32> {
    let (Some(body), Some(entities)) = (mob.body(), ENTITIES.get()) else {
        return Vec::new();
    };
    let width = body.max[0] - body.min[0];
    let height = body.max[1] - body.min[1];
    let (origin, min, max) =
        melee_sweep(view.position, view.body_yaw, width, height, 4.0, 4.0, 4.0);
    if debug {
        crate::debug::ability_box(world, mob, min, max, 0xFFCC33);
    }
    if !ridden {
        return MOB_AI
            .get()
            .and_then(|ai| ai.target(mob))
            .filter(|id| {
                entities.with_entity(world, *id, |target| {
                    enemy(world, mob, target) && target.is_attackable().unwrap_or(true)
                }) == Some(true)
            })
            .into_iter()
            .collect();
    }
    let mut hits: Vec<_> = entities
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !enemy(world, mob, target) || !target.is_attackable().unwrap_or(true) {
                        return None;
                    }
                    let body = target.body()?;
                    let distance = flight::length_squared(std::array::from_fn(|i| {
                        (body.min[i] - origin[i])
                            .max(origin[i] - body.max[i])
                            .max(0.0)
                    }));
                    Some((id, distance))
                })
                .flatten()
        })
        .collect();
    hits.sort_by(|a, b| a.1.total_cmp(&b.1));
    hits.into_iter().map(|(id, _)| id).collect()
}

fn segment_entry(from: [f64; 3], to: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<[f64; 3]> {
    let mut lo: f64 = 0.0;
    let mut hi: f64 = 1.0;
    for i in 0..3 {
        let d = to[i] - from[i];
        if d.abs() < 1e-9 {
            if from[i] < min[i] || from[i] > max[i] {
                return None;
            }
        } else {
            let a = (min[i] - from[i]) / d;
            let b = (max[i] - from[i]) / d;
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
            if lo > hi {
                return None;
            }
        }
    }
    Some(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * lo))
}

fn segment_hits(from: [f64; 3], to: [f64; 3], min: [f64; 3], max: [f64; 3]) -> bool {
    segment_entry(from, to, min, max).is_some()
}

// RaevyxBeamAbility uses AABB.clip followed by endpoint containment.
// A clip at either segment endpoint is not an interior entry; a contained
// endpoint instead uses the beam origin for knockback.
fn beam_target_entry(
    from: [f64; 3],
    to: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
) -> Option<[f64; 3]> {
    let contains = |point: [f64; 3]| (0..3).all(|i| point[i] >= min[i] && point[i] < max[i]);
    segment_entry(from, to, min, max)
        .filter(|hit| *hit != from && *hit != to)
        .or_else(|| (contains(from) || contains(to)).then_some(from))
}

fn beam_push(position: [f64; 3], hit: [f64; 3]) -> [f64; 3] {
    let delta = flight::offset(position, hit);
    let len = flight::length_squared(delta).sqrt();
    if len < 1e-6 {
        [0.0, 0.08, 0.0]
    } else {
        [delta[0] / len * 0.15, 0.08, delta[2] / len * 0.15]
    }
}

fn beam_damage_source(is_dragon: bool, blocking: bool) -> &'static str {
    if is_dragon {
        "minecraft:mob_attack"
    } else if blocking {
        "minecraft:mob_projectile"
    } else {
        "saintsdragons:raevyx_lightning"
    }
}

fn beam_hit(
    world: World<'_>,
    mob: Entity<'_>,
    target: Entity<'_>,
    from: [f64; 3],
    to: [f64; 3],
    radius: f64,
    damage: f32,
) -> Option<bool> {
    if !enemy(world, mob, target) || electricity_immune(target) {
        return None;
    }
    let body = target.body()?;
    let hit = beam_target_entry(
        from,
        to,
        body.min.map(|x| x - radius),
        body.max.map(|x| x + radius),
    )?;
    let source = beam_damage_source(
        dragon(target),
        target.flags() & moddedmc_api::abi::ENTITY_BLOCKING != 0,
    );
    let hurt = target.hurt_by(mob.id(), source, damage).unwrap_or(false);
    if hurt && let Some(v) = target.view() {
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: flight::add(v.motion, beam_push(v.position, hit)),
            ..Default::default()
        });
    }
    Some(hurt)
}

/// DragonUtilities.applyLightningBeamImpact: sample every half block, then test
/// the entire beam against each unique inflated block box.
fn beam_wires(world: World<'_>, mob: Entity<'_>, start: [f64; 3], end: [f64; 3], radius: f64) {
    let Some(mobs) = MOBS.get() else { return };
    let delta = std::array::from_fn::<_, 3, _>(|i| end[i] - start[i]);
    let length = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
    if length < 0.0001 {
        mobs.power_beam_wires(world, mob, &[]);
        return;
    }
    let radius = radius.max(0.5);
    let range = radius.ceil() as i32;
    let samples = (length / 0.5).ceil() as u32;
    let mut visited = std::collections::HashSet::new();
    let mut hits = Vec::new();
    for sample in 0..=samples {
        let center = flight::cell(std::array::from_fn(|i| {
            start[i] + delta[i] * f64::from(sample) / f64::from(samples)
        }));
        for x in -range..=range {
            for y in -range..=range {
                for z in -range..=range {
                    let pos = moddedmc_api::Pos {
                        x: center.x + x,
                        y: center.y + y,
                        z: center.z + z,
                    };
                    if !visited.insert((pos.x, pos.y, pos.z)) {
                        continue;
                    }
                    let min = [pos.x, pos.y, pos.z].map(|v| f64::from(v) - radius);
                    let max = min.map(|v| v + 1.0 + 2.0 * radius);
                    if segment_hits(start, end, min, max) {
                        hits.push(pos);
                    }
                }
            }
        }
    }
    world.lightning_interact(&hits);
    mobs.power_beam_wires(world, mob, &hits);
}

fn aim(view: EntityView) -> [f64; 3] {
    aim_angles(f64::from(view.yaw), f64::from(view.pitch))
}

// RaevyxDiveImpactAbility.java:108-113: near-zero movement uses the look angle.
fn dive_ring_direction(view: EntityView, movement: [f64; 3]) -> [f64; 3] {
    if flight::length_squared(movement) > 1.0e-4 {
        unit(movement)
    } else {
        aim(view)
    }
}

fn aim_angles(yaw: f64, pitch: f64) -> [f64; 3] {
    let yaw = yaw.to_radians();
    let pitch = pitch.to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

fn yaw_error(from: f64, to: f64) -> f64 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}

pub(crate) fn locked_rider_yaw(current: f32, rider: f32) -> f32 {
    (f64::from(current) + yaw_error(f64::from(current), f64::from(rider)) * 0.18) as f32
}

#[test]
fn locked_rider_yaw_follows_the_shortest_turn() {
    assert!((locked_rider_yaw(170.0, -170.0) - 173.6).abs() < 1e-4);
    assert!((locked_rider_yaw(-170.0, 170.0) + 173.6).abs() < 1e-4);
}

pub(crate) fn direction_angles(dir: [f64; 3], fallback_yaw: f64) -> (f64, f64) {
    let horizontal = dir[0].hypot(dir[2]);
    let yaw = if horizontal < 1e-4 {
        fallback_yaw
    } else {
        (-dir[0]).atan2(dir[2]).to_degrees()
    };
    (yaw, (-dir[1]).atan2(horizontal).to_degrees())
}

fn clamp_beam_aim(wanted: [f64; 3], yaw: f64, pitch: f64) -> [f64; 3] {
    let (wanted_yaw, wanted_pitch) = direction_angles(wanted, yaw);
    aim_angles(
        yaw + yaw_error(yaw, wanted_yaw).clamp(-40.0, 40.0),
        pitch + (wanted_pitch - pitch).clamp(-90.0, 90.0),
    )
}

/// Raevyx.refreshBeamAimDirection: clamp to the current head, then smooth the shot.
fn rider_beam_aim(view: EntityView, rider: EntityView, previous: Option<[f64; 3]>) -> [f64; 3] {
    let desired = clamp_beam_aim(aim(rider), f64::from(view.head_yaw), f64::from(view.pitch));
    previous.map_or(desired, |old| {
        unit(std::array::from_fn(|i| {
            old[i] + (desired[i] - old[i]) * 0.35
        }))
    })
}

// Raevyx.applyBeamLook turns the head toward the smoothed shot during
// startup and firing, and only turns the body beyond the head's soft limit.
fn rider_beam_facing(view: EntityView, direction: [f64; 3]) -> EntityView {
    let (yaw, pitch) = direction_angles(direction, f64::from(view.head_yaw));
    let approach = |current: f32, limit: f64| {
        (f64::from(current) + yaw_error(f64::from(current), yaw).clamp(-limit, limit)) as f32
    };
    let mut result = EntityView {
        head_yaw: approach(view.head_yaw, 15.0),
        pitch: view.pitch + (pitch as f32 - view.pitch).clamp(-12.0, 12.0),
        ..view
    };
    if yaw_error(f64::from(view.body_yaw), yaw).abs() > 24.0 {
        result.yaw = approach(view.yaw, 8.0);
        result.body_yaw = approach(view.body_yaw, 8.0);
    }
    result
}

#[test]
fn rider_beam_facing_tracks_head_before_moving_body() {
    let view = EntityView::default();
    let near = rider_beam_facing(view, aim_angles(20.0, 30.0));
    assert!((near.head_yaw - 15.0).abs() < 1e-5);
    assert!((near.pitch - 12.0).abs() < 1e-5);
    assert_eq!(near.body_yaw, 0.0);
    let far = rider_beam_facing(view, aim_angles(-40.0, -30.0));
    assert!((far.head_yaw + 15.0).abs() < 1e-5);
    assert!((far.body_yaw + 8.0).abs() < 1e-5);
    assert!((far.pitch + 12.0).abs() < 1e-5);
    assert!(distance(beam_fallback(view), beam_fallback(far)) > 1.0);
}

fn ai_beam_aim(current: [f64; 3], wanted: [f64; 3], body_yaw: f64, aerial: bool) -> [f64; 3] {
    if aerial {
        turn_aim(current, wanted, 12.0)
    } else {
        turn_aim(current, clamp_beam_aim(wanted, body_yaw, 0.0), 9.0)
    }
}

fn beam_body_yaw(view: EntityView, wanted: f64, shot: f64, aerial: bool) -> Option<f32> {
    if aerial && view.motion[0].hypot(view.motion[2]) >= 0.1 {
        return None;
    }
    let yaw = f64::from(view.yaw);
    let (target, step) = if aerial { (shot, 12.0) } else { (wanted, 6.0) };
    Some((yaw + yaw_error(yaw, target).clamp(-step, step)) as f32)
}

fn apply_ai_beam_facing(
    mob: Entity<'_>,
    view: EntityView,
    wanted: [f64; 3],
    direction: [f64; 3],
    aerial: bool,
) {
    let head = f64::from(view.head_yaw);
    let (yaw, _) = direction_angles(wanted, head);
    let (head_yaw, pitch) = direction_angles(direction, head);
    let body_yaw = beam_body_yaw(view, yaw, head_yaw, aerial);
    mob.change(&EntityChange {
        mask: SET_HEAD_YAW
            | if body_yaw.is_some() {
                SET_YAW | SET_BODY_YAW
            } else {
                0
            },
        yaw: body_yaw.unwrap_or(view.yaw),
        body_yaw: body_yaw.unwrap_or(view.body_yaw),
        head_yaw: head_yaw as f32,
        ..Default::default()
    });
    mob.set_pitch(pitch as f32);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BeamShot {
    Aligned,
    Aligning,
    Blocked,
    OutOfRange,
}

impl BeamShot {
    fn obstructed(self) -> bool {
        matches!(self, Self::Blocked | Self::OutOfRange)
    }
}

/// DragonCombatAim.assess: range to the closest point on the actual box,
/// then visibility to the covered portion, rather than the center alone.
fn assess_beam_shot(
    origin: [f64; 3],
    direction: [f64; 3],
    body: moddedmc_api::abi::EntityBody,
    range: f64,
    visible: impl FnOnce([f64; 3]) -> bool,
) -> BeamShot {
    let nearest = std::array::from_fn(|i| origin[i].clamp(body.min[i], body.max[i]));
    if distance(origin, nearest) > range {
        return BeamShot::OutOfRange;
    }
    let end = flight::add(origin, direction.map(|v| v * range));
    let min = body.min.map(|v| v - 0.55);
    let max = body.max.map(|v| v + 0.55);
    let contact = if (0..3).all(|i| origin[i] >= min[i] && origin[i] < max[i]) {
        Some(origin)
    } else {
        segment_entry(origin, end, min, max).filter(|hit| *hit != origin && *hit != end)
    };
    let point =
        contact.unwrap_or_else(|| std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5));
    let blocked = distance(origin, point) > 1e-4 && !visible(point);
    if blocked {
        BeamShot::Blocked
    } else if contact.is_some() {
        BeamShot::Aligned
    } else {
        BeamShot::Aligning
    }
}

#[test]
fn beam_shot_assesses_box_range_and_contact_visibility() {
    let body = moddedmc_api::abi::EntityBody {
        min: [-1.0, -1.0, 9.0],
        max: [1.0, 1.0, 13.0],
        ..Default::default()
    };
    let from = [0.0; 3];
    let dir = [0.0, 0.0, 1.0];
    assert_eq!(
        assess_beam_shot(from, dir, body, 10.0, |p| p[2] < 9.0),
        BeamShot::Aligned
    );
    assert_eq!(
        assess_beam_shot(from, dir, body, 10.0, |_| false),
        BeamShot::Blocked
    );
    assert_eq!(
        assess_beam_shot(from, dir, body, 8.0, |_| true),
        BeamShot::OutOfRange
    );
    assert_eq!(
        assess_beam_shot(from, [1.0, 0.0, 0.0], body, 10.0, |_| true),
        BeamShot::Aligning
    );
}

#[test]
fn rider_beam_clamps_wraps_and_smooths_aim() {
    let view = EntityView {
        head_yaw: 170.0,
        body_yaw: 170.0,
        ..Default::default()
    };
    let rider = EntityView {
        yaw: -100.0,
        pitch: 45.0,
        ..Default::default()
    };
    let shot = rider_beam_aim(view, rider, None);
    let (yaw, pitch) = direction_angles(shot, 170.0);
    assert!((yaw_error(170.0, yaw) - 40.0).abs() < 1e-6);
    assert!((pitch - 45.0).abs() < 1e-6);
    let old = aim_angles(170.0, 0.0);
    let mixed = rider_beam_aim(view, rider, Some(old));
    assert!(dot(mixed, old) > dot(shot, old));
    assert!((flight::length_squared(mixed) - 1.0).abs() < 1e-6);
    assert_eq!(direction_angles([0.0, 1.0, 0.0], 170.0).0, 170.0);
}

#[test]
fn ai_beam_tracks_faster_in_flight_without_ground_cone() {
    let wanted = aim_angles(90.0, 0.0);
    let current = aim_angles(39.0, 0.0);
    let ground = ai_beam_aim(current, wanted, 0.0, false);
    let air = ai_beam_aim(current, wanted, 0.0, true);
    assert!((direction_angles(ground, 0.0).0 - 40.0).abs() < 1e-6);
    assert!((direction_angles(air, 0.0).0 - 51.0).abs() < 1e-6);
    let moving = EntityView {
        motion: [0.1, 0.0, 0.0],
        ..Default::default()
    };
    assert_eq!(beam_body_yaw(moving, 90.0, 51.0, true), None);
    assert_eq!(
        beam_body_yaw(EntityView::default(), 90.0, 51.0, true),
        Some(12.0)
    );
    assert_eq!(beam_body_yaw(moving, 90.0, 51.0, false), Some(6.0));
}

// RaevyxBeamAbility.java:208-209 uses isInWaterOrBubble, not arbitrary fluid
// at the feet. Prefer native body contact when the host provides it.
fn beam_in_water(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    contact.map_or_else(fallback, |(body, _, _)| body)
}

// RaevyxDiveImpactAbility.java:62-73 uses isInWaterOrBubble. Keep the
// broader flight-state immersion check separate from dive cancellation.
fn dive_water_flags(
    contact: Option<(bool, bool, bool)>,
    fallback: impl FnOnce() -> bool,
) -> (bool, bool) {
    let wet = contact.map_or_else(fallback, |(body, eyes, _)| body || eyes);
    (wet, beam_in_water(contact, || wet))
}

#[test]
fn dive_cancellation_requires_body_water_contact() {
    assert_eq!(
        dive_water_flags(Some((false, true, false)), || true),
        (true, false)
    );
    assert_eq!(
        dive_water_flags(Some((true, false, false)), || false),
        (true, true)
    );
    assert_eq!(
        dive_water_flags(Some((false, false, true)), || true),
        (false, false)
    );
    assert_eq!(dive_water_flags(None, || true), (true, true));
}

#[test]
fn beam_water_contact_uses_body_and_only_falls_back_when_unavailable() {
    assert!(beam_in_water(Some((true, false, false)), || false));
    assert!(!beam_in_water(Some((false, false, true)), || true));
    assert!(!beam_in_water(Some((false, true, false)), || true));
    assert!(beam_in_water(None, || true));
    assert!(!beam_in_water(None, || false));
}

/// DragonCombatAim.flightPassOverextended: stop firing when the target has
/// passed behind the dragon or its predicted approach crosses the firing lane.
fn flight_pass_cancellable(beam_aerial: bool, airborne: bool, wet: bool, age: i32) -> bool {
    // Java checks overextension only while the active aerial beam is ticking,
    // not during startup or its initial shot.
    beam_aerial && airborne && !wet && age > 20
}

pub(crate) fn flight_pass_overextended(
    origin: [f64; 3],
    target: [f64; 3],
    predicted: [f64; 3],
    motion: [f64; 3],
    forward: [f64; 3],
    clearance: f64,
) -> bool {
    let offset = flight::offset(target, origin);
    let horizontal = [offset[0], 0.0, offset[2]];
    if flight::length_squared(horizontal) > 1.0
        && dot(unit(horizontal), forward) < 110f64.to_radians().cos()
    {
        return true;
    }
    let motion = [motion[0], 0.0, motion[2]];
    if flight::length_squared(motion) < 0.01 {
        return false;
    }
    let course = unit(motion);
    let ahead = dot(horizontal, course);
    if ahead < -2.0 {
        return true;
    }
    let future = flight::offset(predicted, flight::add(origin, motion.map(|v| v * 4.0)));
    let future_ahead = dot(future, course);
    let lateral = (future[0] * course[2] - future[2] * course[0]).abs();
    ahead > 0.0 && future_ahead < ahead - 0.2 && future_ahead < clearance && lateral < clearance
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn clear_beam_retreat(mob: Entity<'_>, state: &mut State) {
    if state.beam_retreat > 0 {
        if let Some(view) = mob.view() {
            turn(mob, state.direction, Some([0.0, view.motion[1], 0.0]));
        }
        state.beam_retreat = 0;
    }
}

fn beam_stop_effects(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    clear_beam_retreat(mob, state);
    if let Some(mobs) = MOBS.get() {
        mobs.power_beam_wires(world, mob, &[]);
    }
    state.beam_stop_ticks = 34;
    sound(world, mob, "lightning_beam_stop", 1.0);
}

pub(crate) fn turn_aim(current: [f64; 3], wanted: [f64; 3], degrees: f64) -> [f64; 3] {
    let angle = dot(current, wanted).clamp(-1.0, 1.0).acos();
    let step = degrees.to_radians();
    if angle <= step {
        return wanted;
    }
    let perpendicular = flight::offset(wanted, current.map(|v| v * angle.cos()));
    // DragonAimHelper.java:121-125 (0.9.88): use the cross product
    // with a stable axis when the target is nearly opposite the shot.
    let tangent = if flight::length_squared(perpendicular) < 1e-8 {
        if current[1].abs() < 0.9 {
            unit([-current[2], 0.0, current[0]])
        } else {
            unit([0.0, current[2], -current[1]])
        }
    } else {
        unit(perpendicular)
    };
    unit(flight::add(
        current.map(|v| v * step.cos()),
        tangent.map(|v| v * step.sin()),
    ))
}

#[test]
fn beam_aim_reverses_using_upstream_cross_product() {
    let step = 12.0_f64.to_radians();
    let horizontal = turn_aim([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], 12.0);
    assert!(distance(horizontal, [-step.sin(), 0.0, step.cos()]) < 1e-9);
    let vertical = turn_aim([0.0, 1.0, 0.0], [0.0, -1.0, 0.0], 12.0);
    assert!(distance(vertical, [0.0, step.cos(), -step.sin()]) < 1e-9);
    let near_opposite = unit([1e-5, 0.0, -1.0]);
    assert!(distance(turn_aim([0.0, 0.0, 1.0], near_opposite, 12.0), horizontal) < 1e-9);
}

/// DragonCombatAim.ShotGrace: consecutive alignment/obstruction and combined loss.
fn shot_grace(state: &mut State, aligned: bool, blocked: bool, aerial: bool) -> bool {
    let alignment = if aerial { 20 } else { 10 };
    state.beam_lost = if aligned { 0 } else { state.beam_lost + 1 };
    state.beam_aligning = if !aligned && !blocked {
        state.beam_aligning + 1
    } else {
        0
    };
    state.beam_blocked = if blocked { state.beam_blocked + 1 } else { 0 };
    state.beam_aligning < alignment && state.beam_blocked < 10 && state.beam_lost < alignment + 10
}

/// Raevyx.canRetreatWithAiBeam: test the body and all four feet for the entire retreat.
fn retreat_clear(world: World<'_>, mob: Entity<'_>, step: [f64; 3], ticks: i32) -> bool {
    let Some(body) = mob.body() else { return false };
    if ticks <= 0 {
        return false;
    }
    let displacement = step.map(|v| v * f64::from(ticks));
    let steps = (flight::length_squared(displacement).sqrt() / 0.5)
        .ceil()
        .max(1.0) as i32;
    (1..=steps).all(|n| {
        let shift = displacement.map(|v| v * f64::from(n) / f64::from(steps));
        if !mob.can_move_by(shift) {
            return false;
        }
        let min = flight::add(body.min, shift);
        let max = flight::add(body.max, shift);
        if !retreat_cells(min, max).all(|pos| {
            world
                .fluid_id(pos)
                .is_some_and(|id| id == "minecraft:empty")
        }) {
            return false;
        }
        [body.min[0] + 0.2, body.max[0] - 0.2].into_iter().all(|x| {
            [body.min[2] + 0.2, body.max[2] - 0.2].into_iter().all(|z| {
                let min = [x + shift[0] - 0.1, min[1] - 0.3, z + shift[2] - 0.1];
                let max = [
                    x + shift[0] + 0.1,
                    max[1].min(body.min[1] + shift[1] + 0.01),
                    z + shift[2] + 0.1,
                ];
                let mut support = false;
                for pos in retreat_cells(min, max) {
                    if !world
                        .fluid_id(pos)
                        .is_some_and(|id| id == "minecraft:empty")
                    {
                        return false;
                    }
                    let Some(boxes) = world.collision_shape(pos) else {
                        return false;
                    };
                    let origin = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
                    support |= boxes.iter().any(|b| {
                        retreat_overlap(
                            min,
                            max,
                            flight::add(b.min, origin),
                            flight::add(b.max, origin),
                        )
                    });
                }
                support
            })
        })
    })
}

fn retreat_cells(min: [f64; 3], max: [f64; 3]) -> impl Iterator<Item = moddedmc_api::Pos> {
    let min = flight::cell(min);
    let max = flight::cell(max.map(|v| v - 1e-9));
    (min.x..=max.x).flat_map(move |x| {
        (min.y..=max.y)
            .flat_map(move |y| (min.z..=max.z).map(move |z| moddedmc_api::Pos { x, y, z }))
    })
}

fn retreat_overlap(min: [f64; 3], max: [f64; 3], other_min: [f64; 3], other_max: [f64; 3]) -> bool {
    (0..3).all(|i| min[i] < other_max[i] && max[i] > other_min[i])
}

#[test]
fn retreat_foot_accepts_partial_overlap_but_not_a_gap() {
    let min = [0.95, 0.7, 0.4];
    let max = [1.15, 1.01, 0.6];
    assert!(retreat_overlap(min, max, [0.0; 3], [1.0; 3]));
    assert!(!retreat_overlap(min, max, [0.0; 3], [0.94, 1.0, 1.0]));
    assert!(!retreat_overlap(min, max, [0.0; 3], [1.0, 0.69, 1.0]));
    assert_eq!(retreat_cells(min, max).count(), 4);
}

fn clipped_beam(world: World<'_>, mob: Entity<'_>, from: [f64; 3], dir: [f64; 3]) -> [f64; 3] {
    let reach = std::array::from_fn(|i| from[i] + dir[i] * RANGE);
    match world.raycast(from, reach, Some(mob.id())) {
        Some((None, _)) => reach,
        Some((Some(pos), _)) => world
            .collision_shape(pos)
            .and_then(|shapes| {
                beam_collider_entry(
                    from,
                    reach,
                    [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
                    &shapes,
                )
            })
            .unwrap_or(from),
        None => from,
    }
}

/// The release clips to the first collider's actual face, including partial blocks.
fn beam_collider_entry(
    from: [f64; 3],
    reach: [f64; 3],
    origin: [f64; 3],
    shapes: &[moddedmc_api::abi::CollisionBox],
) -> Option<[f64; 3]> {
    shapes
        .iter()
        .filter_map(|shape| {
            segment_entry(
                from,
                reach,
                flight::add(origin, shape.min),
                flight::add(origin, shape.max),
            )
        })
        .min_by(|a, b| distance(from, *a).total_cmp(&distance(from, *b)))
}

#[test]
fn beam_impact_is_the_nearest_collider_face() {
    let shapes = [
        moddedmc_api::abi::CollisionBox {
            min: [0.8, 0.0, 0.0],
            max: [1.0; 3],
        },
        moddedmc_api::abi::CollisionBox {
            min: [0.2, 0.0, 0.0],
            max: [0.4, 0.5, 1.0],
        },
    ];
    let hit = beam_collider_entry(
        [0.0, 2.25, 0.5],
        [64.0, 2.25, 0.5],
        [5.0, 2.0, 0.0],
        &shapes,
    )
    .unwrap();
    assert!((hit[0] - 5.2).abs() < 1e-9);
    let hit = beam_collider_entry(
        [0.0, 2.75, 0.5],
        [64.0, 2.75, 0.5],
        [5.0, 2.0, 0.0],
        &shapes,
    )
    .unwrap();
    assert!((hit[0] - 5.8).abs() < 1e-9);
}

/// Raevyx.computeBeamStartFallback: the actual current head rotation, not target aim.
fn beam_fallback(view: EntityView) -> [f64; 3] {
    let yaw = f64::from(view.head_yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let (sin, cos) = pitch.sin_cos();
    let (u, f, r) = (47.26875 / 16.0, 98.75 / 16.0, -0.5 / 16.0);
    let up = u * cos - f * sin;
    let forward = u * sin + f * cos;
    flight::add(
        view.position,
        [
            r * yaw.cos() - forward * yaw.sin(),
            up,
            r * yaw.sin() + forward * yaw.cos(),
        ],
    )
}

fn beam_path(
    previous: EntityView,
    aligned: Option<EntityView>,
    direction: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let from = beam_fallback(aligned.unwrap_or(previous));
    (from, flight::add(from, direction.map(|v| v * RANGE)))
}

#[test]
fn beam_path_resamples_mouth_after_aim_refresh() {
    // Raevyx.java:747-764, 1044-1059 (0.9.88): the refreshed head pose
    // moves the origin itself, not just the direction of the beam.
    let previous = EntityView::default();
    let aligned = EntityView {
        head_yaw: 90.0,
        pitch: 30.0,
        ..previous
    };
    let direction = aim_angles(90.0, 30.0);
    let (from, end) = beam_path(previous, Some(aligned), direction);
    let expected = [-6.822148976, -0.527441356, -0.03125];
    assert!(distance(from, expected) < 1e-6);
    assert!(distance(end, flight::add(expected, direction.map(|v| v * RANGE))) < 1e-6);
    assert!(distance(from, beam_fallback(previous)) > 5.0);
    assert_eq!(
        beam_path(previous, None, direction).0,
        beam_fallback(previous)
    );
}

#[test]
fn beam_origin_uses_released_head_rotation_and_model_offsets() {
    let position = [10.0, 20.0, 30.0];
    let neutral = EntityView {
        position,
        ..Default::default()
    };
    assert_eq!(
        beam_fallback(neutral),
        [
            10.0 - 0.5 / 16.0,
            20.0 + 47.26875 / 16.0,
            30.0 + 98.75 / 16.0
        ]
    );
    let turned = EntityView {
        head_yaw: 90.0,
        pitch: 90.0,
        ..neutral
    };
    let expected = [
        10.0 - 47.26875 / 16.0,
        20.0 - 98.75 / 16.0,
        30.0 - 0.5 / 16.0,
    ];
    assert!(distance(beam_fallback(turned), expected) < 1e-9);
}

// The first beam path is established on entry into ACTIVE. Renew the
// three-tick display lease from that frame rather than the global age modulo.
fn beam_visual_due(age: i32) -> bool {
    age >= 20 && ((age - 20) as u32).is_multiple_of(3)
}

fn rider_beam(world: World<'_>, mob: Entity<'_>, view: EntityView, state: &State) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let dir = state.direction;
    // The Java server has no client-rendered locator cache. Both AI and ridden
    // damage originate at the head-rotation fallback; the client renders the
    // animated beamBone separately.
    let from = beam_fallback(view);
    let to = clipped_beam(world, mob, from, dir);
    let radius = 1.2;
    beam_wires(world, mob, from, to, radius);
    let min = std::array::from_fn(|i| from[i].min(to[i]) - radius);
    let max = std::array::from_fn(|i| from[i].max(to[i]) + radius);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            // Only the ridden sweep checks attackable(); Java AI targets use
            // isTargetValid and isAlly instead.
            if target.is_attackable() != Some(true) {
                return;
            }
            beam_hit(
                world,
                mob,
                target,
                from,
                to,
                radius,
                crate::dragon_config::damage("raevyx", "lightning_beam", 20.0)
                    * state.damage_multiplier(),
            );
        });
    }
    if beam_visual_due(state.age) {
        crate::vfx::beam(world, mob, from, to);
    }
}

fn stop_rider_beam(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    if state.active == Some(Attack::Beam) {
        state.active = None;
        beam_stop_effects(world, mob, state);
    }
}

fn rider_ready(state: &State) -> bool {
    state.active.is_none() && state.storm_age.is_none() && state.flex_ticks == 0
}

fn bindable(state: &State, alive: bool, sleeping: bool) -> bool {
    alive && !sleeping && !(state.active == Some(Attack::Beam) && state.age >= 20)
}

pub(crate) fn can_bind(mob: Entity<'_>) -> bool {
    bindable(
        &State::load(mob),
        mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0,
        crate::roost::sleep_clip(mob.id()) == Some("sleep"),
    )
}

#[test]
fn raevyx_binder_refuses_sleep_death_and_active_beam() {
    let mut state = State::default();
    assert!(bindable(&state, true, false));
    assert!(!bindable(&state, false, false));
    assert!(!bindable(&state, true, true));
    state.active = Some(Attack::Beam);
    state.age = 19;
    assert!(bindable(&state, true, false));
    state.age = 20;
    assert!(!bindable(&state, true, false));
}

fn rider_can_flex(
    state: &State,
    grounded: bool,
    wet: bool,
    flight_transition: bool,
    locked: bool,
) -> bool {
    rider_ready(state)
        && grounded
        && !wet
        && !flight_transition
        && !locked
        && state.flex_cooldown == 0
}

#[test]
fn raevyx_flex_requires_dry_ground_without_flight_or_control_lock() {
    let mut state = State::default();
    assert!(rider_can_flex(&state, true, false, false, false));
    assert!(!rider_can_flex(&state, false, false, false, false));
    assert!(!rider_can_flex(&state, true, true, false, false));
    assert!(!rider_can_flex(&state, true, false, true, false));
    assert!(!rider_can_flex(&state, true, false, false, true));
    state.active = Some(Attack::Beam);
    assert!(!rider_can_flex(&state, true, false, false, false));
}

fn supports_rider_action(state: &State) -> bool {
    state.active != Some(Attack::Rend)
}

/// The Java dodge cancels a dash after the water/rend guards, before checking its cooldown.
fn prepare_rider_dodge(state: &mut State, wet: bool) -> bool {
    if wet || !(rider_ready(state) || state.active == Some(Attack::Dash)) {
        return false;
    }
    if state.active == Some(Attack::Dash) {
        state.finish(false);
    }
    true
}

#[test]
fn rider_dodge_cancels_dash_before_cooldown_but_not_in_water() {
    let mut state = State {
        active: Some(Attack::Dash),
        hit_ids: vec![7],
        hit_ticks: vec![3],
        ..Default::default()
    };
    assert!(!prepare_rider_dodge(&mut state, true));
    assert_eq!(state.active, Some(Attack::Dash));
    assert!(prepare_rider_dodge(&mut state, false));
    assert_eq!(state.active, None);
    assert!(state.hit_ids.is_empty() && state.hit_ticks.is_empty());
    state.active = Some(Attack::Rend);
    assert!(!prepare_rider_dodge(&mut state, false));
}

#[test]
fn ground_rend_rejects_rider_actions_until_it_ends() {
    let mut state = State::default();
    assert!(supports_rider_action(&state));
    state.active = Some(Attack::Rend);
    assert!(!supports_rider_action(&state));
    state.active = Some(Attack::Beam);
    assert!(supports_rider_action(&state));
}

fn dash_speed(age: i32, distance: f64) -> f64 {
    distance * 0.9_f64.powi(age - 1) / (0..27).map(|i| 0.9_f64.powi(i)).sum::<f64>()
}

fn rider_start(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    state: &mut State,
    attack: Attack,
) {
    if !rider_ready(state)
        || crate::rider_flight::landing_locked(mob.id(), moddedmc_api::tick_count())
        || air::rider_dodging(mob)
        || state.rider_cooldowns[attack.index()] > 0
        || (attack == Attack::Rend
            && (!view.on_ground
                || matches!(
                    world.fluid_id(flight::cell(view.position)).as_deref(),
                    Some("minecraft:water" | "minecraft:flowing_water")
                )))
    {
        return;
    }
    if attack == Attack::Beam && (state.depleted || state.energy <= 0.01) {
        return;
    }
    let yaw = f64::from(view.yaw).to_radians();
    state.start(attack, 0, [-yaw.sin(), 0.0, yaw.cos()]);
    if attack == Attack::Rend {
        state.ascend = false;
        state.descend = false;
        state.accelerate = false;
    }
    if attack == Attack::Dash {
        state.rider_cooldowns[attack.index()] = 30;
        if cfg!(feature = "original-assets") {
            crate::audio::moving(world, mob, "saintsdragons:raevyx_dash", 1.6, 1.0);
        }
        return;
    }
    if attack == Attack::Beam {
        state.burst = 400;
    }
    if attack == Attack::Roar {
        let current_target = MOB_AI.get().and_then(|ai| ai.target(mob));
        start_roar(world, mob, state, view, current_target);
    }
    sound(
        world,
        mob,
        match attack {
            Attack::Beam => "lightning_beam_start",
            Attack::Bite => "bite",
            Attack::Gore => "horngore",
            Attack::Roar => "roar",
            Attack::Rend => "ground_rend",
            _ => return,
        },
        1.3,
    );
}

/// Raevyx.getSecondaryRiderDualAbility: six ticks selects rend, a shorter press selects storm.
fn secondary_is_hold(start: u64, now: u64) -> bool {
    now.saturating_sub(start) >= 6
}

pub fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    use moddedmc_api::player_actions::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED};
    if !taming::is_owner(mob, player)
        || crate::eggs::is_juvenile(mob)
        || !MOBS
            .get()
            .is_some_and(|m| m.passengers(mob).first() == Some(&player.id()))
    {
        return;
    }
    let Some(view) = mob.view() else {
        return;
    };
    let Some(look) = player.view() else {
        return;
    };
    let mut state = State::load(mob);
    let now = moddedmc_api::tick_count();
    if state.rider != Some(player.id()) {
        stop_rider_beam(world, mob, &mut state);
        state.active = None;
        state.rider = Some(player.id());
        state.secondary_since = None;
        state.secondary_triggered = false;
        state.ascend = false;
        state.descend = false;
        state.accelerate = false;
        state.key_pitch = false;
    }
    if !supports_rider_action(&state) {
        return;
    }
    let locked = state.flex_ticks > 0
        || state
            .storm_age
            .is_some_and(|age| age < storm_timing(state.storm_air).1)
        || crate::rider_flight::landing_locked(mob.id(), now)
        || air::rider_dodging(mob);
    if locked {
        state.ascend = false;
        state.descend = false;
        state.accelerate = false;
        state.secondary_since = None;
        if phase != ACTION_RELEASED {
            state.save(mob);
            return;
        }
    }
    match action {
        "moddedmc:double_tap/forward"
            if phase == ACTION_PRESSED
                && view.on_ground
                && !crate::swim_route::wet(world, view.position)
                && !air::rider_dodging(mob) =>
        {
            rider_start(world, mob, view, &mut state, Attack::Dash);
        }
        "moddedmc:double_tap/left" | "moddedmc:double_tap/right" | "moddedmc:double_tap/back"
            if phase == ACTION_PRESSED
                && (rider_ready(&state) || state.active == Some(Attack::Dash)) =>
        {
            let wet = mob.water_contact().map_or_else(
                || crate::swim_route::wet(world, view.position),
                |(water, _, _)| water,
            );
            if prepare_rider_dodge(&mut state, wet) {
                let direction = match action {
                    "moddedmc:double_tap/left" => "left",
                    "moddedmc:double_tap/right" => "right",
                    _ => "back",
                };
                air::start_rider_dodge(world, mob, view, direction);
            }
        }
        "saintsdragons:ability_tertiary" => match phase {
            ACTION_PRESSED => {
                rider_start(world, mob, view, &mut state, Attack::Beam);
                if state.active == Some(Attack::Beam) {
                    state.beam_seen = now;
                    state.direction = rider_beam_aim(view, look, None);
                }
            }
            ACTION_HELD => state.beam_seen = now,
            ACTION_RELEASED => stop_rider_beam(world, mob, &mut state),
            _ => {}
        },
        "saintsdragons:ability_primary" if phase == ACTION_PRESSED => {
            rider_start(world, mob, view, &mut state, Attack::Roar)
        }
        "moddedmc:mounted_attack" if phase == ACTION_PRESSED => {
            let attack = if state.melee_mode {
                Attack::Gore
            } else {
                Attack::Bite
            };
            rider_start(world, mob, view, &mut state, attack)
        }
        "saintsdragons:ability_secondary" => match phase {
            ACTION_PRESSED => {
                state.secondary_since = rider_ready(&state).then_some(now);
                state.secondary_triggered = false;
                state.secondary_seen = now;
            }
            ACTION_HELD => state.secondary_seen = now,
            ACTION_RELEASED => {
                if let Some(start) = state.secondary_since.take()
                    && !state.secondary_triggered
                {
                    if secondary_is_hold(start, now) {
                        rider_start(world, mob, view, &mut state, Attack::Rend);
                    } else if rider_ready(&state) {
                        state.save(mob);
                        start_storm(world, mob);
                        return;
                    }
                }
                state.secondary_triggered = false;
            }
            _ => {}
        },
        "saintsdragons:toggle_melee" if phase == ACTION_PRESSED && rider_ready(&state) => {
            state.melee_mode = !state.melee_mode
        }
        "saintsdragons:flex"
            if phase == ACTION_PRESSED
                && rider_can_flex(
                    &state,
                    view.on_ground,
                    mob.water_contact().map_or_else(
                        || crate::swim_route::wet(world, view.position),
                        |(water, _, _)| water,
                    ),
                    matches!(
                        crate::rider_flight::visual_clip(mob.id(), now),
                        Some("takeoff" | "landing" | "landed" | "fly_idle")
                    ),
                    locked,
                ) =>
        {
            state.flex_ticks = 65;
            state.flex_cooldown = 120;
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
            sound(world, mob, "flex", 1.4);
        }
        "saintsdragons:ascend" => {
            state.ascend = phase != ACTION_RELEASED;
            state.movement_seen[0] = now;
        }
        "saintsdragons:descend" => {
            state.descend = phase != ACTION_RELEASED;
            state.movement_seen[1] = now;
        }
        "saintsdragons:accelerate" => {
            state.accelerate = phase != ACTION_RELEASED;
            state.movement_seen[2] = now;
        }
        "moddedmc:mounted_use" => state.update_pitch_request(phase, locked),
        _ => {}
    }
    state.save(mob);
}

pub fn rider_movement(mob: Entity<'_>) -> (bool, bool, bool, bool) {
    let state = State::load(mob);
    (
        state.ascend,
        state.descend,
        state.accelerate,
        matches!(state.active, Some(Attack::Rend | Attack::Dash))
            || air::rider_dodging(mob)
            || state.flex_ticks > 0
            || state
                .storm_age
                .is_some_and(|age| age < storm_timing(state.storm_air).1),
    )
}

pub(crate) fn rider_key_pitch(mob: Entity<'_>) -> bool {
    State::load(mob).key_pitch
}

pub(crate) fn beaming(mob: Entity<'_>) -> bool {
    State::load(mob).beaming()
}

#[test]
fn beam_state_tracks_active_section_and_interruption() {
    let mut state = State::default();
    state.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
    state.age = 19;
    assert!(!state.beaming());
    state.age = 20;
    assert!(state.beaming());
    state.age = 21;
    assert!(state.beaming());
    state.finish(false);
    assert!(!state.beaming());
    state.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
    assert!(!state.beaming());
}

pub(crate) fn ambient_blocks(mob: Entity<'_>) -> (bool, bool) {
    let state = State::load(mob);
    let locked = matches!(state.active, Some(Attack::Rend | Attack::Dash))
        || air::rider_dodging(mob)
        || state.flex_ticks > 0
        || state
            .storm_age
            .is_some_and(|age| age < storm_timing(state.storm_air).1);
    (
        locked
            || crate::stun::raevyx_stunned(mob)
            || crate::rider_flight::landing_locked(mob.id(), moddedmc_api::tick_count()),
        state.active.is_some() || state.storm_age.is_some(),
    )
}

/// The taming stun handler interrupts combat and clears aerial controllers.
pub(crate) fn interrupt_for_stun(world: World<'_>, mob: Entity<'_>) {
    air::cancel_for_stun(mob);
    flight::forget(mob.id());
    crate::rider_flight::forget(mob.id());
    learning::clear(mob);
    let mut state = State::load(mob);
    if state.active == Some(Attack::Beam) {
        beam_stop_effects(world, mob, &mut state);
    }
    state.clear_for_stun();
    state.save(mob);
}

pub(crate) fn flying_for_sit(mob: Entity<'_>) -> bool {
    flight::active(mob.id()) || State::load(mob).saved_flying
}

pub(crate) fn clear_aerial_for_sit(mob: Entity<'_>) {
    air::cancel_for_stun(mob);
    flight::forget(mob.id());
    crate::rider_flight::forget(mob.id());
    crate::combat::air::stop(mob);
    let mut state = State::load(mob);
    state.clear_saved_flight();
    state.save(mob);
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
}

impl State {
    fn clear_saved_flight(&mut self) {
        self.ai_airborne_tick = None;
        self.landed_recovery_until = 0;
        self.saved_flying = false;
        self.saved_landed_ticks = 0;
    }

    fn clear_for_stun(&mut self) {
        self.finish(true);
        self.target = 0;
        self.beam_retreat = 0;
        self.beam_stop_ticks = 0;
        self.storm_age = None;
        self.temp_invuln_ticks = Some(0);
        self.flex_ticks = 0;
        self.clear_saved_flight();
        self.dive_ticks = 0;
        self.dive_drop = 0.0;
        self.dive_peak = 0.0;
        self.dive_rider = None;
        self.rider_diving = false;
        self.dive_ring_cooldown = 0;
        self.dive_sample_position = None;
        self.rider = None;
        self.secondary_since = None;
        self.secondary_triggered = false;
        self.ascend = false;
        self.descend = false;
        self.accelerate = false;
        self.key_pitch = false;
    }
}

fn stun_motion(on_ground: bool) -> [f64; 3] {
    if on_ground {
        [0.0; 3]
    } else {
        [0.0, -0.42, 0.0]
    }
}

pub(crate) fn ground_for_stun(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    if !view.on_ground {
        interrupt_for_stun(world, mob);
    }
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

#[test]
fn raevyx_stun_cancels_active_flight_and_abilities() {
    let mut state = State {
        active: Some(Attack::Beam),
        beam_retreat: 4,
        storm_age: Some(5),
        dive_ticks: 10,
        dive_peak: 2.0,
        ai_airborne_tick: Some(1),
        landed_recovery_until: 30,
        ..State::default()
    };
    state.clear_for_stun();
    assert!(state.active.is_none() && state.storm_age.is_none());
    assert_eq!(
        (
            state.beam_retreat,
            state.dive_ticks,
            state.landed_recovery_until
        ),
        (0, 0, 0)
    );
    assert_eq!(state.ai_airborne_tick, None);
    assert_eq!(stun_motion(false), [0.0, -0.42, 0.0]);
    assert_eq!(stun_motion(true), [0.0; 3]);
}

#[test]
fn raevyx_flex_vocal_pitch_matches_release() {
    assert_eq!(sound_parameters("flex", 1.0, 0.0), (1.4, 0.95));
    assert_eq!(sound_parameters("flex", 1.0, 1.0), (1.4, 1.0));
}

pub(crate) fn rescue_blocked(mob: Entity<'_>) -> bool {
    rescue_state(mob).0
}

pub(crate) fn rescue_state(mob: Entity<'_>) -> (bool, bool) {
    let state = State::load(mob);
    let blocked = state.active.is_some()
        || state.flex_ticks > 0
        || state.storm_age.is_some()
        || state.landing_recovery_active(moddedmc_api::tick_count())
        || air::rider_dodging(mob)
        || crate::stun::raevyx_stunned(mob);
    (
        blocked,
        state.saved_flying || air::course_landing(mob).is_some(),
    )
}

/// Operator command bridge for the custom rider key, which the stock client cannot send.
pub fn storm_nodes(nodes: &mut Vec<moddedmc_api::commands::Node<'static>>) {
    let base = nodes.len() as u32;
    nodes.extend([
        crate::literal("storm"),
        crate::number(Some(base), "x", None),
        crate::number(Some(base + 1), "y", None),
        crate::number(Some(base + 2), "z", Some(STORM_COMMAND)),
    ]);
}

pub fn command_storm(world: World<'_>, at: [f64; 3], command: &moddedmc_api::Command<'_>) -> i32 {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return 0;
    };
    let nearest = entities
        .entities_in(world, at.map(|v| v - 4.0), at.map(|v| v + 4.0), -1)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |mob| {
                    (mobs.kind(mob) == Some("saintsdragons:raevyx"))
                        .then(|| mob.view().map(|v| (id, distance(v.position, at))))
                        .flatten()
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let started = nearest.is_some_and(|(id, _)| {
        entities
            .with_entity(world, id, |mob| start_storm(world, mob))
            .unwrap_or(false)
    });
    command.reply(if started {
        "Raevyx storm casting"
    } else {
        "Raevyx storm unavailable"
    });
    i32::from(started)
}

fn start_storm(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(view) = mob.view() else {
        return false;
    };
    let mut state = State::load(mob);
    if state.storm_cooldown > 0
        || state.storm_age.is_some()
        || state.active.is_some()
        || crate::eggs::is_juvenile(mob)
    {
        return false;
    }
    state.storm_age = Some(0);
    state.storm_air = !view.on_ground
        && (flight::active(mob.id())
            || state.ai_airborne_tick.is_some()
            || crate::rider_flight::airborne(mob.id(), moddedmc_api::tick_count()));
    state.temp_invuln_ticks = Some(
        state
            .temporary_invulnerability()
            .max(storm_timing(state.storm_air).1),
    );
    state.ascend = false;
    state.descend = false;
    state.accelerate = false;
    state.save(mob);
    sound(
        world,
        mob,
        if state.storm_air {
            "summon_storm_air"
        } else {
            "summon_storm"
        },
        1.6,
    );
    true
}

/// RaevyxSummonStormAbility commits the buff mid-cast and weather at the end of startup.
fn storm_timing(air: bool) -> (i32, i32) {
    if air { (47, 110) } else { (60, 125) }
}

fn storm_config_ticks(value: f64) -> i32 {
    // Java Math.round before the twenty-tick minimum.
    ((value + 0.5).floor() as i32).max(20)
}

fn countdown(ticks: i32, age: Option<i32>) -> i32 {
    let decrement = age.map_or(1, |age| if age % 5 == 0 { 5 } else { 0 });
    (ticks - decrement).max(0)
}

#[test]
fn temporary_storm_invulnerability_uses_its_own_five_tick_timer() {
    let mut state = State {
        storm_age: Some(121),
        ..State::default()
    };
    assert_eq!(state.temporary_invulnerability(), 4);
    state.tick_temporary_invulnerability(Some(9));
    assert_eq!(state.temporary_invulnerability(), 4);
    state.tick_temporary_invulnerability(Some(10));
    assert_eq!(state.temporary_invulnerability(), 0);
    assert_eq!(state.storm_age, Some(121));
}

pub(crate) fn storm_casting(mob: Entity<'_>) -> bool {
    let state = State::load(mob);
    state
        .storm_age
        .is_some_and(|age| age < storm_timing(state.storm_air).1)
}

fn sync_supercharge_health(mob: Entity<'_>, charged: bool) {
    use moddedmc_api::mobs::AttributeOperation;
    if let Some(modifiers) = crate::ATTRIBUTE_MODIFIERS.get() {
        if charged {
            modifiers.set(
                mob,
                MAX_HEALTH,
                SUPERCHARGE_HEALTH,
                1.0,
                AttributeOperation::AddMultipliedBase,
                false,
            );
        } else {
            modifiers.remove(mob, MAX_HEALTH, SUPERCHARGE_HEALTH);
        }
    }
}

/// Reapply the transient modifier after a load, migrating saves that doubled the base.
pub(crate) fn on_load(mob: Entity<'_>) {
    let mut state = State::load(mob);
    state.reset_after_load();
    if let (Some(view), Some(mobs)) = (mob.view(), MOBS.get()) {
        let wet = mob
            .water_contact()
            .is_some_and(|(water, _, lava)| water || lava);
        let flying = state.restore_flight(
            moddedmc_api::tick_count(),
            view.on_ground,
            wet,
            crate::stun::raevyx_stunned(mob),
        );
        if flying && mobs.passengers(mob).is_empty() {
            // The saved flight has no live route or target after a reload.
            // Hand it to the normal safe landing controller.
            flight::released(mob);
        }
        mobs.set_no_gravity(mob, flying);
    }
    if state.precharge_max > 0.0
        && (state.supercharge == 0
            || crate::MOB_HEALTH.get().is_some_and(|health| {
                health.set_attribute(mob, MAX_HEALTH, f64::from(state.precharge_max))
            }))
    {
        state.precharge_max = 0.0;
    }
    if state.supercharge > 0 {
        sync_supercharge_health(mob, true);
    }
    state.save(mob);
}

#[test]
fn raevyx_reload_restores_only_saved_dry_flight_and_remaining_recovery() {
    let saved = State {
        saved_flying: true,
        saved_landed_ticks: 12,
        ..State::default()
    };
    let nbt = fastnbt::to_bytes(&saved).unwrap();
    let mut flying: State = fastnbt::from_bytes(&nbt).unwrap();
    flying.reset_after_load();
    assert!(flying.restore_flight(100, false, false, false));
    assert_eq!(flying.landed_recovery_until, 0);
    let mut grounded: State = fastnbt::from_bytes(&nbt).unwrap();
    grounded.reset_after_load();
    assert!(!grounded.restore_flight(100, true, false, false));
    assert_eq!(grounded.landed_recovery_until, 112);
    let mut wet: State = fastnbt::from_bytes(&nbt).unwrap();
    assert!(!wet.restore_flight(100, false, true, false));
}

#[test]
fn raevyx_sleep_interrupt_discards_flight_without_losing_durable_combat() {
    let mut state = State {
        saved_flying: true,
        saved_landed_ticks: 12,
        ai_airborne_tick: Some(20),
        landed_recovery_until: 32,
        energy: 0.6,
        supercharge: 90,
        ..State::default()
    };
    state.clear_saved_flight();
    assert!(!state.restore_flight(40, false, false, false));
    assert_eq!(state.saved_landed_ticks, 0);
    assert_eq!(state.ai_airborne_tick, None);
    assert_eq!(state.landed_recovery_until, 0);
    assert_eq!(state.energy, 0.6);
    assert_eq!(state.supercharge, 90);
}

#[test]
fn raevyx_locked_rider_clears_ground_movement_without_forcing_air_descent() {
    let mut state = State {
        accelerate: true,
        ascend: true,
        descend: true,
        ..State::default()
    };
    state.clear_locked_movement(true);
    assert!(!state.accelerate && state.ascend && state.descend);
    state.clear_locked_movement(false);
    assert!(!state.ascend && !state.descend);
}

#[test]
fn raevyx_reload_preserves_cooldowns_and_energy_but_not_active_combat() {
    let mut state = State {
        active: Some(Attack::Beam),
        target: 42,
        rider: Some(7),
        ascend: true,
        recent_aggro: vec![RecentAggro {
            id: 42,
            expires: 500,
        }],
        cooldowns: [10, -1, 3, 0, 0, 0],
        energy: 0.4,
        depleted: true,
        supercharge: 120,
        temp_invuln_ticks: Some(30),
        ..State::default()
    };
    state.reset_after_load();
    assert_eq!(state.cooldowns, [10, 0, 3, 0, 0, 0]);
    assert_eq!(state.energy, 0.4);
    assert!(state.depleted);
    assert_eq!(state.supercharge, 120);
    assert_eq!(state.temporary_invulnerability(), 30);
    assert!(state.active.is_none() && state.rider.is_none() && !state.ascend);
    assert_eq!(state.target, 0);
    assert!(state.recent_aggro.is_empty());
}

fn tick_charge(mob: Entity<'_>, state: &mut State, age: Option<i32>) {
    if state.tick_supercharge(age) {
        sync_supercharge_health(mob, false);
        if let (Some(health), Some((hp, max))) = (
            crate::MOB_HEALTH.get(),
            MOBS.get().and_then(|mobs| mobs.health(mob)),
        ) && hp > max
        {
            health.set(mob, max);
        }
    }
}

fn tick_storm(world: World<'_>, mob: Entity<'_>, state: &mut State) -> Option<&'static str> {
    state.storm_cooldown = (state.storm_cooldown - 1).max(0);
    let age = state.storm_age? + 1;
    let (charge, cast) = storm_timing(state.storm_air);
    state.storm_age = Some(age);
    if let Some(effects) = EFFECTS.get() {
        if !state.storm_air && age == 38 {
            crate::config::screen_shake(effects, world, mob.id(), 25.0, 1.8, 0, 0.34);
        }
        if age >= if state.storm_air { 35 } else { 49 } && age < cast {
            crate::config::screen_shake(effects, world, mob.id(), 25.0, 1.5, 0, 0.34);
        }
    }
    if age == charge
        && state.extend_supercharge(storm_config_ticks(crate::dragon_config::extra(
            "raevyx",
            "summon_storm_supercharge_ticks",
            f64::from(STORM_DURATION),
        )))
    {
        sync_supercharge_health(mob, true);
        if let (Some(health), Some((_, max))) = (
            crate::MOB_HEALTH.get(),
            MOBS.get().and_then(|mobs| mobs.health(mob)),
        ) {
            health.set(mob, max);
        }
    }
    if age == cast {
        crate::raevyx_weather::summon(
            world,
            storm_config_ticks(crate::dragon_config::extra(
                "raevyx",
                "summon_storm_duration_ticks",
                f64::from(STORM_DURATION),
            )),
        );
        if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
            // Vanilla sound source ordinal 3 is WEATHER.
            effects.play_sound(
                world,
                view.position.map(|coordinate| coordinate.floor()),
                "minecraft:entity.lightning_bolt.thunder",
                3,
                6.0,
                0.9,
            );
        }
    }
    if age >= cast + 20 {
        state.storm_age = None;
        state.temp_invuln_ticks = Some(0);
        state.storm_cooldown = storm_config_ticks(crate::dragon_config::extra(
            "raevyx",
            "summon_storm_cooldown_ticks",
            f64::from(STORM_COOLDOWN),
        ));
    }
    (age < cast).then_some(if state.storm_air {
        "summon_storm_air"
    } else {
        "summon_storm"
    })
}

/// Tick energy and cooldowns even outside the combat goal.
pub fn ambient(world: World<'_>, mob: Entity<'_>, view: EntityView) -> Option<&'static str> {
    let mut state = State::load(mob);
    let timers_active = state.supercharge > 0 || state.temporary_invulnerability() > 0;
    if timers_active {
        let age = Some(state.storm_timer_age(mob.perception_state().map(|info| info.age)));
        tick_charge(mob, &mut state, age);
        state.tick_temporary_invulnerability(age);
    }
    if crate::stun::raevyx_stunned(mob) {
        if timers_active {
            state.save(mob);
        }
        return None;
    }
    let dodge_clip = air::tick_dodge(world, mob, view);
    state
        .recent_aggro
        .retain(|entry| entry.expires >= moddedmc_api::tick_count());
    let storm_clip = tick_storm(world, mob, &mut state);
    state.beam_stop_ticks = (state.beam_stop_ticks - 1).max(0);
    state.flex_ticks = (state.flex_ticks - 1).max(0);
    state.flex_cooldown = (state.flex_cooldown - 1).max(0);
    for cooldown in &mut state.rider_cooldowns {
        *cooldown = (*cooldown - 1).max(0);
    }
    for cooldown in &mut state.cooldowns {
        *cooldown = (*cooldown - 1).max(0);
    }
    state.cadence = (state.cadence - 1).max(0);
    state.major = (state.major - 1).max(0);
    state.decision = (state.decision - 1).max(0);
    state.mode_ticks = (state.mode_ticks - 1).max(0);
    state.recent_damage = (state.recent_damage - 1).max(0);
    state.mobility_lock = (state.mobility_lock - 1).max(0);
    state.beam_lock = (state.beam_lock - 1).max(0);
    state.ai_dodge_cooldown = (state.ai_dodge_cooldown - 1).max(0);
    state.mobility = (state.mobility + 0.025).min(1.0);
    if state.active != Some(Attack::Beam) || state.age < 20 {
        state.energy = (state.energy
            + crate::dragon_config::extra("raevyx", "beam_regen_per_tick", 0.0025).max(0.0) as f32)
            .min(1.0);
        if state.energy >= 0.999 {
            state.depleted = false;
        }
    }
    let rider = MOBS
        .get()
        .and_then(|mobs| mobs.passengers(mob).first().copied())
        .filter(|id| {
            ENTITIES.get().is_some_and(|e| {
                e.with_entity(world, *id, |r| taming::is_owner(mob, r))
                    .unwrap_or(false)
            })
        });
    if state.rider != rider {
        learning::clear(mob);
        stop_rider_beam(world, mob, &mut state);
        if state.rider.is_some() {
            state.active = None;
        }
        state.active = None;
        state.rider = rider;
        state.secondary_since = None;
        state.secondary_triggered = false;
        state.ascend = false;
        state.descend = false;
        state.accelerate = false;
        state.key_pitch = false;
    }
    if let Some(id) = rider {
        let now = moddedmc_api::tick_count();
        if matches!(state.active, Some(Attack::Rend | Attack::Dash))
            || air::rider_dodging(mob)
            || state.flex_ticks > 0
            || storm_clip.is_some()
            || crate::rider_flight::landing_locked(mob.id(), now)
        {
            state.clear_locked_movement(crate::rider_flight::airborne(mob.id(), now));
        }
        if now.saturating_sub(state.movement_seen[0]) > 12 {
            state.ascend = false;
        }
        if now.saturating_sub(state.movement_seen[1]) > 12 {
            state.descend = false;
        }
        if now.saturating_sub(state.movement_seen[2]) > 12 {
            state.accelerate = false;
        }
        if now.saturating_sub(state.secondary_seen) > 12 {
            state.secondary_since = None;
        }
        if state
            .secondary_since
            .is_some_and(|start| secondary_is_hold(start, now))
            && !state.secondary_triggered
        {
            state.secondary_triggered = true;
            rider_start(world, mob, view, &mut state, Attack::Rend);
        }
        if let Some(attack) = state.active {
            if attack == Attack::Beam {
                if moddedmc_api::tick_count().saturating_sub(state.beam_seen) > 12 {
                    stop_rider_beam(world, mob, &mut state);
                } else if let Some(look) = ENTITIES
                    .get()
                    .and_then(|e| e.with_entity(world, id, |p| p.view()).flatten())
                {
                    state.direction = rider_beam_aim(view, look, Some(state.direction));
                    let facing = rider_beam_facing(view, state.direction);
                    mob.change(&EntityChange {
                        mask: SET_HEAD_YAW | SET_YAW | SET_BODY_YAW,
                        yaw: facing.yaw,
                        body_yaw: facing.body_yaw,
                        head_yaw: facing.head_yaw,
                        ..Default::default()
                    });
                    mob.set_pitch(facing.pitch);
                }
            }
            if state.active.is_some() {
                tick_attack(world, mob, &mut state, attack, view, view, 0.0);
            }
        }
        if state.flex_ticks > 0
            || state
                .storm_age
                .is_some_and(|age| age < storm_timing(state.storm_air).1)
        {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
        }
    }
    let now = moddedmc_api::tick_count();
    let occupied =
        MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty()) || mob.vehicle().is_some();
    let fighting = MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some());
    if state.update_landed_recovery(
        now,
        view.on_ground,
        crate::swim_route::wet(world, view.position),
        flight::active(mob.id()),
        occupied,
        fighting,
    ) {
        crate::roost::wake(mob, true, 60);
    }
    let recovering = state.landing_recovery_active(now);
    if recovering {
        hold_landed_recovery(mob, view);
    }
    let movement = state
        .dive_sample_position
        .replace(view.position)
        .filter(|_| state.dive_sample_tick.checked_add(1) == Some(now))
        .map(|p| flight::offset(view.position, p));
    state.dive_sample_tick = now;
    if state.beam_needs_followup {
        let target = MOB_AI
            .get()
            .and_then(|ai| ai.target(mob))
            .and_then(|id| target_view(world, mob, id).map(|target| (id, target)));
        let aerial = !occupied
            && !view.on_ground
            && !crate::swim_route::wet(world, view.position)
            && (flight::active(mob.id())
                || state
                    .ai_airborne_tick
                    .is_some_and(|last| now >= last && now - last <= 1));
        state.tick_beam_pursuit(
            target.is_some_and(|(id, _)| air::uses_air_target_pacing(world, mob, id, aerial)),
            movement.filter(|_| !occupied),
            target.map(|(_, target)| flight::offset(target.position, view.position)),
        );
    }
    let (wet, dive_wet) = dive_water_flags(mob.water_contact(), || {
        world
            .fluid_id(flight::cell(view.position))
            .is_some_and(|id| id.ends_with("water"))
    });
    let flight_diving = !dive_wet
        && !view.on_ground
        && state.flex_ticks == 0
        && state.active != Some(Attack::Rend)
        && storm_clip.is_none()
        && !air::rider_dodging(mob)
        && !crate::rider_flight::landing_locked(mob.id(), now)
        && !state.key_pitch
        && rider.is_some_and(|id| {
            ENTITIES.get().is_some_and(|entities| {
                entities.with_entity(world, id, |player| {
                    player.body().is_some_and(|b| {
                        let forward = b.input[2];
                        forward > 0.01
                            && player.view().is_some_and(|v| {
                                crate::rider_flight::biased_pitch(
                                    f64::from(v.pitch),
                                    forward,
                                    state.ascend,
                                    state.descend,
                                ) > 30.0
                            })
                    })
                }) == Some(true)
            })
        });
    if state.update_rider_dive(rider, flight_diving)
        && let Some(owner) = taming::owner(mob)
    {
        crate::advancements::award_uuid(world, owner, "raevyx_dive_exit", "raevyx_dive_exit");
    }
    if dive_wet || view.on_ground {
        if !dive_wet && state.dive_armed() {
            let speed = state.dive_peak;
            impact(world, mob, &mut state, speed);
        }
        state.clear_dive_charge();
    } else if rider.is_none() {
        // Upstream preserves an armed charge when the controlling owner dismounts in midair.
    } else if state.charge_dive(
        flight_diving && crate::rider_flight::diving(mob.id(), now),
        movement,
    ) && let Some(delta) = movement
    {
        crate::particles::dive_sonic_ring(world, mob, view, dive_ring_direction(view, delta));
    }
    let clip = dodge_clip
        .or(storm_clip)
        .or_else(|| (state.beam_retreat > 0).then_some("dash_backward"))
        .or_else(|| {
            state.active.map(|attack| {
                if attack == Attack::Dash && !state.dash_left {
                    "dash_forward_right"
                } else {
                    attack.clip(state.age)
                }
            })
        })
        .or_else(|| (state.beam_stop_ticks > 0).then_some("lightning_beam_stop"))
        .or_else(|| (state.flex_ticks > 0).then_some("flex"))
        .or_else(|| recovering.then_some("landed"));
    state.saved_flying = !view.on_ground
        && !wet
        && (flight::active(mob.id())
            || crate::rider_flight::airborne(mob.id(), now)
            || state.ai_airborne_tick == Some(now));
    state.saved_landed_ticks = state.landed_recovery_until.saturating_sub(now);
    state.save(mob);
    clip
}

pub(crate) fn visual_combat_landing(mob: Entity<'_>, now: u64) -> Option<bool> {
    State::load(mob)
        .ai_airborne_tick
        .filter(|&last| now >= last && now - last <= 1)
        .map(|_| air::course_landing(mob) == Some(true))
}

pub fn before_hurt(mob: Entity<'_>, damage_type: &str) -> bool {
    let state = State::load(mob);
    let lightning = matches!(
        damage_type,
        "minecraft:lightning_bolt" | "saintsdragons:raevyx_lightning"
    ) || crate::combat::damage_tag(damage_type, "minecraft:is_lightning");
    let (wake, proceed) = hurt_gate(
        lightning,
        air::dodge_immune(mob) || state.active == Some(Attack::Rend),
        damage_type == "minecraft:fall",
    );
    if wake && crate::roost::sleep_clip(mob.id()).is_some() {
        crate::roost::wake(mob, true, 200);
    }
    proceed
}

pub fn temporarily_invulnerable(world: World<'_>, mob: Entity<'_>, damage_type: &str) -> bool {
    State::load(mob).temporary_invulnerability() > 0
        && !crate::combat::damage_tag(damage_type, "minecraft:bypasses_invulnerability")
        && !creative_attacker(world)
}

fn creative_attacker(world: World<'_>) -> bool {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    ai.damage_source().is_some_and(|(causing, _)| {
        causing >= 0
            && entities.with_entity(world, causing, |source| mobs.game_mode(source))
                == Some(Some(1))
    })
}

fn hurt_gate(lightning: bool, evading: bool, fall: bool) -> (bool, bool) {
    let reaches_sleep = !lightning && !evading;
    (reaches_sleep, reaches_sleep && !fall)
}

#[test]
fn damage_wakes_after_lightning_and_dodge_checks_but_before_fall_immunity() {
    assert_eq!(hurt_gate(false, false, true), (true, false));
    assert_eq!(hurt_gate(true, false, false), (false, false));
    assert_eq!(hurt_gate(false, true, true), (false, false));
    assert_eq!(hurt_gate(false, false, false), (true, true));
}

pub fn reactive_air_evade(world: World<'_>, mob: Entity<'_>, amount: f32) -> bool {
    let (Some(ai), Some(entities), Some(mobs), Some(view)) =
        (MOB_AI.get(), ENTITIES.get(), MOBS.get(), mob.view())
    else {
        return false;
    };
    let mut state = State::load(mob);
    if amount <= 0.0
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
        || (if view.on_ground {
            state.active == Some(Attack::Beam)
        } else {
            matches!(state.active, Some(Attack::Rend | Attack::Dash)) || state.beam_retreat > 0
        })
        || state.ai_dodge_cooldown > 0
        || (!taming::is_tamed(mob)
            && mob
                .data("saintsdragons:taming_stun")
                .is_some_and(|d| !d.is_empty()))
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
                (e.view()?.kind & moddedmc_api::abi::ENTITY_LIVING != 0).then_some(id)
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
    }) || random(100) >= 35
    {
        return false;
    }
    let dodged = if view.on_ground {
        let distance_squared = attacker
            .and_then(|id| entities.with_entity(world, id, |e| e.view()).flatten())
            .map(|v| flight::length_squared(flight::offset(v.position, view.position)));
        air::start_ground_dodge(world, mob, view, distance_squared)
    } else {
        air::start_dodge(world, mob, view)
    };
    if !dodged {
        return false;
    }
    if view.on_ground && state.active == Some(Attack::Dash) {
        state.active = None;
        state.hit_ids.clear();
        state.hit_ticks.clear();
    }
    state.ai_dodge_cooldown = 60;
    state.save(mob);
    ai.stop(mob);
    if let Some(id) = attacker
        && entities.with_entity(world, id, |e| enemy(world, mob, e)) == Some(true)
    {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rider_dash_integrates_released_distance() {
        let distance: f64 = (1..=27).map(|age| dash_speed(age, 32.0)).sum();
        assert!((distance - 32.0).abs() < 1e-9);
        assert!(dash_speed(1, 32.0) > dash_speed(27, 32.0));
    }

    #[test]
    fn ai_dash_integrates_released_distance_with_drag() {
        let distance: f64 = (1..=27).map(|age| dash_speed(age, 30.0)).sum();
        assert!((distance - 30.0).abs() < 1e-9);
        assert!((dash_speed(2, 30.0) / dash_speed(1, 30.0) - 0.9).abs() < 1e-9);
    }

    #[test]
    fn roar_targets_prioritize_chasers_then_recent_aggro_and_cap_at_six() {
        assert_eq!(
            roar_target_order(vec![(2, 9.0), (1, 4.0)], vec![(3, 1.0), (1, 0.0)], Some(4)),
            vec![1, 2, 3, 4]
        );
        assert_eq!(
            roar_target_order(
                vec![(1, 1.0), (2, 2.0), (3, 3.0), (4, 4.0), (5, 5.0), (6, 6.0)],
                vec![],
                Some(7)
            ),
            vec![1, 2, 3, 4, 5, 6]
        );
        assert_eq!(roar_strike_count(1, 0, false), 2);
        assert_eq!(roar_strike_count(0, 1, true), 6);
        assert_eq!(roar_strike_count(2, 0, true), 8);
        assert_eq!(roar_strike_count(6, 0, true), 12);
    }

    #[test]
    fn roar_arc_and_sound_match_release() {
        let at = [1.0, 2.0, 3.0];
        let from = roar_arc_endpoint(at, 2.0, 0.0, 0.5, 0.0);
        let to = roar_arc_endpoint(at, 2.0, 0.5, 0.5, 1.0);
        assert!((distance(from, at) - 0.8).abs() < 1e-9);
        assert!((distance(to, at) - 2.0).abs() < 1e-9);
        let (volume, pitch) = sound_parameters("roar", 1.3, 0.5);
        assert!((volume - 1.4).abs() < 1e-6);
        assert!((pitch - 0.975).abs() < 1e-6);
    }

    #[test]
    fn passive_prey_excludes_retaliation_targets() {
        assert!(passive_prey("minecraft:pig", false));
        assert!(!passive_prey("minecraft:pig", true));
        assert!(!passive_prey("minecraft:zombie", false));
    }

    #[test]
    fn requested_pitch_mode_changes_only_on_input_edges() {
        use moddedmc_api::player_actions::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED};
        let mut s = State::default();
        s.update_pitch_request(ACTION_PRESSED, true);
        s.update_pitch_request(ACTION_HELD, false);
        assert!(!s.key_pitch);
        s.update_pitch_request(ACTION_PRESSED, false);
        s.clear_locked_movement(true);
        s.update_pitch_request(ACTION_HELD, true);
        assert!(s.key_pitch);
        s.update_pitch_request(ACTION_RELEASED, true);
        assert!(!s.key_pitch);
    }

    #[test]
    fn rider_dive_exit_is_independent_of_impact_charge() {
        let mut s = State::default();
        assert!(!s.update_rider_dive(Some(1), true));
        assert_eq!(s.dive_ticks, 0);
        assert!(s.update_rider_dive(Some(1), false));
        assert!(!s.update_rider_dive(Some(1), false));
        assert!(!s.update_rider_dive(Some(1), true));
        assert!(!s.update_rider_dive(Some(2), false));
        assert!(!s.update_rider_dive(Some(2), true));
        assert!(!s.update_rider_dive(None, false));
    }

    #[test]
    fn sonic_ring_uses_look_angle_for_near_zero_movement() {
        let view = EntityView {
            yaw: 90.0,
            pitch: 30.0,
            ..EntityView::default()
        };
        for delta in [[0.0, -0.001, 0.0], [0.0, -0.01, 0.0]] {
            let direction = dive_ring_direction(view, delta);
            assert!((direction[0] + 3.0_f64.sqrt() / 2.0).abs() < 1e-9);
            assert!((direction[1] + 0.5).abs() < 1e-9);
            assert!(direction[2].abs() < 1e-9);
        }
        let direction = dive_ring_direction(view, [0.0, -0.02, 0.0]);
        assert!(direction[0].abs() < 1e-9);
        assert!((direction[1] + 1.0).abs() < 1e-9);
        assert!(direction[2].abs() < 1e-9);
    }

    #[test]
    fn sonic_ring_requires_armed_descent_and_resets_when_dive_ends() {
        let mut s = State::default();
        let falling = Some([0.0, -1.5, 0.0]);
        for _ in 0..7 {
            assert!(!s.charge_dive(true, falling));
        }
        assert!(!s.dive_armed());
        assert!(s.charge_dive(true, falling));
        assert!(s.dive_armed());
        for _ in 0..3 {
            assert!(!s.charge_dive(true, falling));
        }
        assert!(s.charge_dive(true, falling));
        assert!(!s.charge_dive(false, falling));
        assert!(!s.dive_armed());
        assert_eq!(s.dive_ring_cooldown, 0);
        assert!(!s.charge_dive(true, falling));
        assert!(!s.charge_dive(true, Some([0.0, 0.1, 0.0])));
        assert_eq!(s.dive_ticks, 0);
    }

    #[test]
    fn beam_energy_depletes_at_one_percent_and_latches() {
        let mut s = State {
            energy: 0.025,
            ..State::default()
        };
        assert!(s.drain_beam(0.014));
        assert!((s.energy - 0.011).abs() < 1e-6);
        assert!(!s.drain_beam(0.002));
        assert!(s.depleted);
        assert!((s.energy - 0.009).abs() < 1e-6);
    }

    #[test]
    fn beam_visual_starts_on_active_entry_and_renews_its_lease() {
        assert!(!(0..20).any(beam_visual_due));
        assert_eq!(
            (20..30)
                .filter(|age| beam_visual_due(*age))
                .collect::<Vec<_>>(),
            vec![20, 23, 26, 29]
        );
    }

    #[test]
    fn ground_beam_requires_followup_or_sixty_consecutive_pursuit_ticks() {
        let mut s = State::default();
        s.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
        s.beam_firing = 1;
        s.finish(false);
        s.cooldowns = [0; 6];
        s.cadence = 0;
        s.major = 0;
        assert!(!s.ready(Attack::Beam));
        let movement = Some([0.1, 0.0, 0.0]);
        let toward = Some([1.0, 0.0, 0.0]);
        for _ in 0..59 {
            s.tick_beam_pursuit(false, movement, toward);
        }
        assert!(!s.ready(Attack::Beam));
        s.tick_beam_pursuit(false, Some([-0.1, 0.0, 0.0]), toward);
        for _ in 0..60 {
            s.tick_beam_pursuit(false, movement, toward);
        }
        assert!(s.ready(Attack::Beam));
        s.beam_needs_followup = true;
        s.start(Attack::Roar, 1, [0.0, 0.0, 1.0]);
        assert!(s.beam_needs_followup);
        s.start(Attack::Bite, 1, [0.0, 0.0, 1.0]);
        assert!(!s.beam_needs_followup);
        s.beam_needs_followup = true;
        s.tick_beam_pursuit(true, None, None);
        assert!(!s.beam_needs_followup);
    }

    #[test]
    fn beam_damage_source_respects_active_shields_and_dragon_precedence() {
        assert_eq!(beam_damage_source(false, true), "minecraft:mob_projectile");
        assert_eq!(
            beam_damage_source(false, false),
            "saintsdragons:raevyx_lightning"
        );
        assert_eq!(beam_damage_source(true, true), "minecraft:mob_attack");
        assert_eq!(beam_damage_source(true, false), "minecraft:mob_attack");
    }

    #[test]
    fn beam_cooldown_depends_on_firing_ticks() {
        let mut s = State::default();
        s.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
        s.age = 21;
        s.finish(false);
        assert_eq!(s.cooldowns[Attack::Beam.index()], 40);
        s.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
        s.beam_firing = 1;
        s.beam_air_pacing = true;
        s.finish(false);
        assert!((160..=240).contains(&s.cooldowns[Attack::Beam.index()]));
        assert!(s.cadence >= 10);
        s.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
        s.beam_firing = 1;
        s.finish(true);
        assert!((300..=400).contains(&s.cooldowns[Attack::Beam.index()]));
    }

    #[test]
    fn air_target_pacing_uses_current_target_and_leaves_bite_and_roar_timers_unchanged() {
        for (aerial, confirmed, wet, short) in [
            (false, Some(1), false, false),
            (false, None, true, false),
            (true, None, false, false),
            (true, Some(2), false, false),
            (true, Some(1), false, true),
            (true, None, true, true),
        ] {
            let mut s = State::default();
            s.start(Attack::Beam, 1, [0.0, 0.0, 1.0]);
            s.beam_air_pacing = air::air_target_pacing(aerial, 1, confirmed, wet);
            s.beam_firing = 1;
            s.finish(aerial);
            let range = if short { 160..=240 } else { 300..=400 };
            assert!(range.contains(&s.cooldowns[Attack::Beam.index()]));
            assert_eq!(s.beam_needs_followup, !short);
            s.start(Attack::Bite, 1, [0.0, 0.0, 1.0]);
            assert_eq!((s.cadence, s.cooldowns[Attack::Bite.index()]), (20, 20));
            s.start(Attack::Roar, 1, [0.0, 0.0, 1.0]);
            assert_eq!(
                (s.cadence, s.cooldowns[Attack::Roar.index()], s.major),
                (24, 70, 80)
            );
            let ai_timers = (s.cooldowns, s.cadence, s.major);
            s.rider = Some(3);
            for attack in [Attack::Beam, Attack::Bite, Attack::Roar] {
                s.start(attack, 0, [0.0, 0.0, 1.0]);
                s.finish(aerial);
                assert_eq!((s.cooldowns, s.cadence, s.major), ai_timers);
            }
        }
    }

    #[test]
    fn flight_pass_cancellation_requires_active_dry_aerial_beam() {
        assert!(!flight_pass_cancellable(true, true, false, 19));
        assert!(!flight_pass_cancellable(true, true, false, 20));
        assert!(flight_pass_cancellable(true, true, false, 21));
        assert!(!flight_pass_cancellable(false, true, false, 21));
        assert!(!flight_pass_cancellable(true, false, false, 21));
        assert!(!flight_pass_cancellable(true, true, true, 21));
    }

    #[test]
    fn beam_pass_cancels_after_overshoot_but_not_on_parallel_course() {
        let origin = [0.0; 3];
        let forward = [0.0, 0.0, 1.0];
        let motion = [0.0, 0.0, 2.0];
        assert!(flight_pass_overextended(
            origin,
            [0.0, 0.0, -3.0],
            [0.0, 0.0, -3.0],
            [0.0; 3],
            forward,
            5.0
        ));
        assert!(flight_pass_overextended(
            origin,
            [0.0, 0.0, -3.0],
            [0.0, 0.0, -3.0],
            motion,
            [0.0, 0.0, -1.0],
            5.0
        ));
        assert!(flight_pass_overextended(
            origin,
            [0.0, 0.0, 9.0],
            [0.0, 0.0, 9.0],
            motion,
            forward,
            5.0
        ));
        assert!(!flight_pass_overextended(
            origin,
            [0.0, 0.0, 9.0],
            [0.0, 0.0, 17.0],
            motion,
            forward,
            5.0
        ));
        assert!(!flight_pass_overextended(
            origin,
            [8.0, 0.0, 9.0],
            [8.0, 0.0, 9.0],
            motion,
            forward,
            5.0
        ));
    }

    #[test]
    fn beam_knockback_uses_the_entry_point_and_fixed_lift() {
        let entry = segment_entry(
            [0.0; 3],
            [0.0, 0.0, 10.0],
            [-1.0, -1.0, 4.0],
            [1.0, 1.0, 5.0],
        )
        .unwrap();
        assert!((entry[2] - 4.0).abs() < 1e-9);
        let push = beam_push([0.0, 0.0, 5.0], entry);
        for (actual, expected) in push.into_iter().zip([0.0, 0.08, 0.15]) {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn beam_endpoint_overlap_uses_origin_and_excludes_max_face() {
        let min = [0.0, -1.0, -1.0];
        let max = [2.0, 1.0, 1.0];
        let from = [-3.0, 0.0, 0.0];
        let hit = beam_target_entry(from, [0.0, 0.0, 0.0], min, max).unwrap();
        for (actual, expected) in hit.into_iter().zip(from) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert!(beam_target_entry([3.0, 0.0, 0.0], [2.0, 0.0, 0.0], min, max).is_none());
        let hit = beam_target_entry(from, [3.0, 0.0, 0.0], min, max).unwrap();
        assert!(hit[0].abs() < 1e-9);
        let hit = beam_target_entry([1.0, 0.0, 0.0], [3.0, 0.0, 0.0], min, max).unwrap();
        assert!((hit[0] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bite_sweep_is_offset_from_body_and_inflated() {
        let (origin, min, max) = melee_sweep([0.0; 3], 0.0, 4.0, 2.0, 6.0, 3.75, 3.4);
        for (actual, expected) in origin
            .into_iter()
            .chain(min)
            .chain(max)
            .zip([0.0, 1.04, 3.4, -3.75, -2.36, -0.35, 3.75, 4.44, 13.15])
        {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn beam_and_bite_sound_profiles_match_release() {
        for (name, volume, low, high) in [
            ("bite", 1.0, 0.95, 1.05),
            ("lightning_beam_start", 1.8, 0.9, 1.1),
            ("lightning_beam_stop", 1.6, 0.95, 1.10),
        ] {
            let (v, p) = sound_parameters(name, 0.0, 0.0);
            assert!((v - volume).abs() < 1e-6);
            assert!((p - low).abs() < 1e-6);
            assert!((sound_parameters(name, 0.0, 1.0).1 - high).abs() < 1e-6);
        }
    }

    #[test]
    fn beam_aim_turns_at_most_nine_degrees_and_grace_recovers() {
        let initial = [0.0, 0.0, 1.0];
        let wanted = [1.0, 0.0, 0.0];
        let next = turn_aim(initial, wanted, 9.0);
        assert!((dot(initial, next).acos().to_degrees() - 9.0).abs() < 1e-8);
        let mut state = State::default();
        for _ in 0..9 {
            assert!(shot_grace(&mut state, false, true, false));
        }
        assert!(shot_grace(&mut state, true, false, false));
        for _ in 0..9 {
            assert!(shot_grace(&mut state, false, true, false));
        }
        assert!(!shot_grace(&mut state, false, true, false));
        assert!(shot_grace(&mut state, true, false, true));
        for _ in 0..19 {
            assert!(shot_grace(&mut state, false, false, true));
        }
        assert!(!shot_grace(&mut state, false, false, true));
    }

    #[test]
    fn rider_hold_threshold_and_beam_geometry() {
        assert!(!secondary_is_hold(100, 105));
        assert!(secondary_is_hold(100, 106));
        assert!(segment_hits(
            [0.0; 3],
            [0.0, 0.0, 10.0],
            [-1.0, -1.0, 4.0],
            [1.0, 1.0, 5.0]
        ));
        assert!(!segment_hits(
            [0.0; 3],
            [0.0, 0.0, 10.0],
            [2.0, -1.0, 4.0],
            [3.0, 1.0, 5.0]
        ));
    }

    #[test]
    fn combat_state_roundtrips() {
        let mut state = State::default();
        let initial = fastnbt::to_bytes(&state).unwrap();
        let _: State = fastnbt::from_bytes(&initial).unwrap();
        state.start(Attack::Bite, 42, [1.0, 0.0, 0.0]);
        state.hit_ids.push(42);
        state.hit_ticks.push(3);
        let encoded = fastnbt::to_bytes(&state).unwrap();
        let restored: State = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(restored.active, Some(Attack::Bite));
        assert_eq!(restored.target, 42);
        assert_eq!(restored.hit_ids, vec![42]);
        state.start(Attack::Rend, 42, [1.0, 0.0, 0.0]);
        state.rend_trail_left = Some([1.0, 2.0, 3.0]);
        let restored: State = fastnbt::from_bytes(&fastnbt::to_bytes(&state).unwrap()).unwrap();
        assert_eq!(restored.rend_trail_left, Some([1.0, 2.0, 3.0]));
        assert_eq!(restored.rend_trail_right, None);
        state.finish(false);
        assert_eq!(state.rend_trail_left, None);
    }

    #[test]
    fn raevyx_landing_recovery_matches_combat_and_idle_durations() {
        for (fighting, duration) in [(true, 8), (false, 38)] {
            let mut state = State::default();
            assert!(!state.update_landed_recovery(100, false, false, true, false, fighting));
            assert!(state.update_landed_recovery(101, true, false, false, false, fighting));
            assert!(!state.update_landed_recovery(102, true, false, false, false, fighting));
            assert!(state.landing_recovery_active(101 + duration - 1));
            assert!(!state.landing_recovery_active(101 + duration));
        }
    }

    #[test]
    fn recovery_requires_recent_ai_flight_and_dry_unmounted_contact() {
        let mut state = State::default();
        assert!(!state.update_landed_recovery(100, false, false, false, false, true));
        assert!(!state.update_landed_recovery(101, true, false, false, false, true));
        for (wet, occupied, gap) in [(true, true, 1), (false, true, 1), (false, false, 5)] {
            state.update_landed_recovery(110, false, false, true, false, true);
            assert!(!state.update_landed_recovery(110 + gap, true, wet, false, occupied, true));
            assert!(!state.landing_recovery_active(110 + gap));
        }
    }

    #[test]
    fn raevyx_water_touchdown_suppresses_sleep_without_landed_recovery() {
        let mut state = State::default();
        assert!(!state.update_landed_recovery(100, false, false, true, false, false));
        assert!(state.update_landed_recovery(101, false, true, false, false, false));
        assert!(!state.landing_recovery_active(101));
        assert!(!state.update_landed_recovery(102, false, true, false, false, false));
    }

    #[test]
    fn ground_and_air_selection_respects_ranges_and_cooldowns() {
        let mut s = State::default();
        assert_eq!(choose(&s, 2.0, false, true, 99), Some(Attack::Bite));
        assert_eq!(choose(&s, 5.0, false, true, 99), Some(Attack::Rend));
        s.cooldowns[Attack::Rend.index()] = 400;
        assert_eq!(choose(&s, 4.0, false, true, 99), Some(Attack::Gore));
        assert_eq!(choose(&s, 6.0, true, true, 99), Some(Attack::Bite));
        assert_eq!(choose(&s, 20.0, true, true, 0), Some(Attack::Beam));
        assert_eq!(choose(&s, 20.0, true, false, 99), None);
        s.energy = 0.5;
        assert_ne!(choose(&s, 20.0, true, true, 0), Some(Attack::Beam));
    }

    #[test]
    fn dive_stats_match_released_minimum_and_cap() {
        for (speed, expected) in [(1.45, [0.0, 8.0, 7.0, 0.8]), (3.25, [1.0, 40.0, 12.0, 2.0])] {
            let (power, damage, radius, knockback) = impact_stats(speed);
            for (actual, expected) in [power, f64::from(damage), radius, knockback]
                .into_iter()
                .zip(expected)
            {
                assert!((actual - expected).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn dive_impact_sound_uses_dragon_block_position() {
        let view = EntityView {
            position: [-0.2, 64.9, 3.9],
            ..Default::default()
        };
        let origin = [0.1, 63.9, 4.1];
        for (actual, expected) in [
            (
                dive_impact_sound_position(Some(view), origin),
                [-1.0, 64.0, 3.0],
            ),
            (dive_impact_sound_position(None, origin), [0.0, 63.0, 4.0]),
        ] {
            assert!(
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-6)
            );
        }
    }

    #[test]
    fn dive_impact_centered_targets_push_south() {
        let actual = impact_outward([0.005, 4.0, 0.005]);
        assert!(
            actual
                .into_iter()
                .zip([0.0, 0.0, 1.0])
                .all(|(a, b)| (a - b).abs() < 1.0e-6)
        );
        let (_, pitch) = sound_parameters("dive_impact", 2.0, 0.5);
        assert!((pitch - 0.975).abs() < 1.0e-6);
    }

    #[test]
    fn armor_compensation_matches_release_damage() {
        let raw = gore_raw(15.0, 20.0, 8.0, 2.0);
        assert!(
            (damage_after_armor(raw, 20.0, 8.0) - damage_after_armor(15.0, 18.0, 8.0)).abs()
                < 0.001
        );
        let raw = rend_raw(5.0, 20.0, 8.0);
        assert!((damage_after_armor(raw, 20.0, 8.0) - 5.0).abs() < 0.005);
    }

    #[test]
    fn horn_gore_active_window_and_supercharged_knockback_match_release() {
        assert!(!gore_active(2));
        assert!(gore_active(3));
        assert!(gore_active(4));
        assert!(!gore_active(5));
        let (pen, strength, lift) = gore_parameters(true);
        assert!((pen - 4.0).abs() < 1.0e-6);
        assert!((strength - 2.8).abs() < 1.0e-6);
        assert!((lift - 0.7).abs() < 1.0e-6);
        let mut motion = knockback_motion([0.4, 0.9, 0.0], [0.0, 0.8, 0.6], strength, 0.5, false);
        motion[1] = motion[1].max(lift);
        assert!(
            motion
                .into_iter()
                .zip([0.2, 0.9, 1.4])
                .all(|(a, b)| (a - b).abs() < 1.0e-6)
        );
        let (volume, pitch) = sound_parameters("horngore", 1.0, 0.5);
        assert!((volume - 1.3).abs() < 1.0e-6);
        assert!((pitch - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn rend_stops_at_55_and_sweeps_the_entire_body_and_mouth() {
        assert!((rend_speed(20, true) - 2.0).abs() < 1.0e-6);
        assert!((rend_speed(40, false) - 0.50625).abs() < 1.0e-6);
        assert!(rend_speed(54, true) > 0.25);
        assert!(rend_speed(55, false).abs() < 1.0e-6);
        assert!(!rend_trail_active(19));
        assert!(rend_trail_active(20));
        assert!(rend_trail_active(39));
        assert!(!rend_trail_active(40));
        let (min, max) = rend_bounds(
            [-2.0, 0.0, -2.0],
            [2.0, 3.0, 2.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
        );
        assert!((min[2] + 2.9).abs() < 1.0e-6);
        assert!((max[2] - 2.9).abs() < 1.0e-6);
        let motion = knockback_motion([1.0, 0.0, -0.2], [0.0, 0.0, 1.0], 0.55, 0.5, true);
        assert!(
            motion
                .into_iter()
                .zip([0.5, 0.275, 0.175])
                .all(|(a, b)| (a - b).abs() < 1.0e-6)
        );
        let mut state = State::default();
        state.note_aggro(7, 20);
        state.note_aggro(7, 21);
        assert_eq!(state.recent_aggro.len(), 1);
        assert_eq!(state.recent_aggro[0].expires, 221);
    }

    #[test]
    fn chain_aggro_refreshes_all_discharge_targets() {
        let mut state = State::default();
        state.note_chain_aggro([7, 8, 9], 20);
        state.note_chain_aggro([8, 10], 21);
        assert_eq!(state.recent_aggro.len(), 4);
        assert_eq!(
            state
                .recent_aggro
                .iter()
                .find(|entry| entry.id == 8)
                .unwrap()
                .expires,
            221
        );
        assert_eq!(
            state
                .recent_aggro
                .iter()
                .find(|entry| entry.id == 7)
                .unwrap()
                .expires,
            220
        );
    }

    #[test]
    fn storm_release_timings() {
        assert_eq!(storm_timing(false), (60, 125));
        assert_eq!(storm_timing(true), (47, 110));
        let mut state = State::default();
        assert_eq!(state.damage_multiplier(), 1.0);
        state.supercharge = STORM_DURATION;
        assert_eq!(state.damage_multiplier(), 2.0);
    }

    #[test]
    fn storm_timers_decrement_in_five_tick_batches_and_saturate() {
        let mut state = State {
            supercharge: 7,
            temp_invuln_ticks: Some(6),
            ..State::default()
        };
        for tick in 1..=11 {
            let age = Some(state.storm_timer_age(None));
            assert_eq!(state.tick_supercharge(age), tick == 10);
            state.tick_temporary_invulnerability(age);
            assert_eq!(state.supercharge, (7_i32 - tick / 5 * 5).max(0));
            assert_eq!(
                state.temporary_invulnerability(),
                (6_i32 - tick / 5 * 5).max(0)
            );
        }
    }

    #[test]
    fn storm_config_rounds_and_enforces_twenty_tick_minimum() {
        for (value, expected) in [
            (-4.0, 20),
            (0.0, 20),
            (19.49, 20),
            (20.49, 20),
            (20.5, 21),
            (1200.5, 1201),
            (4800.0, 4800),
        ] {
            assert_eq!(storm_config_ticks(value), expected);
        }
    }

    #[test]
    fn supercharge_heals_once_per_activation_and_only_extends_the_timer() {
        let mut state = State::default();
        assert!(!state.extend_supercharge(-1));
        assert!(state.extend_supercharge(2));
        assert!(!state.tick_supercharge(None));
        assert!(!state.extend_supercharge(0));
        assert!(!state.extend_supercharge(2));
        assert!(!state.tick_supercharge(Some(4)));
        assert!(state.tick_supercharge(Some(5)));
        assert!(!state.tick_supercharge(Some(10)));
        assert!(state.extend_supercharge(1));
    }
}
