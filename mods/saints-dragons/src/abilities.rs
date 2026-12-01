//! Cindervane's double bite, slash grab, Magma Volley and Fire Body.

pub(crate) mod terrain;

use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    tick_count,
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS,
    flight::{add, length_squared, offset},
    taming,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attack {
    Bite,
    DoubleBite,
    SlashGrab,
    MagmaVolley,
}

impl Attack {
    const fn major_lock(self) -> u64 {
        match self {
            Self::SlashGrab => 90,
            Self::MagmaVolley => 140,
            _ => 0,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Bite => "bite",
            Self::DoubleBite => "double-bite",
            Self::SlashGrab => "slash-grab",
            Self::MagmaVolley => "magma-volley",
        }
    }

    pub fn timers(self) -> (u64, u64, u64) {
        match self {
            Self::Bite => (12, 20, 24),
            Self::DoubleBite => (20, 28, 80),
            Self::SlashGrab => (40, 40, 140),
            Self::MagmaVolley => (29, 55, magma_cooldown()),
        }
    }
}

const ATTACKS: [Attack; 4] = [
    Attack::Bite,
    Attack::DoubleBite,
    Attack::SlashGrab,
    Attack::MagmaVolley,
];

fn configured_damage(key: &str, fallback: f32) -> f32 {
    crate::dragon_config::damage("cindervane", key, fallback)
}

fn magma_cooldown() -> u64 {
    (crate::dragon_config::extra("cindervane", "magma_volley_cooldown_seconds", 20.0).max(0.0)
        * 20.0) as u64
}

fn configured_enabled(attack: Attack) -> bool {
    match attack {
        Attack::Bite => crate::dragon_config::enabled("cindervane", "bite"),
        Attack::DoubleBite => crate::dragon_config::enabled("cindervane", "double_bite"),
        Attack::SlashGrab => {
            crate::dragon_config::enabled("cindervane", "slash_grab_hit1")
                && crate::dragon_config::enabled("cindervane", "slash_grab_hit2")
        }
        Attack::MagmaVolley => crate::dragon_config::enabled("cindervane", "magma_volley"),
    }
}

fn slash_ticks() -> (u64, u64, u64) {
    let ticks =
        |key, fallback| crate::dragon_config::extra("cindervane", key, fallback).round() as u64;
    let hit = ticks("slash_grab_hit_tick", 16.0).clamp(1, 80);
    let dismount = ticks("slash_grab_dismount_tick", 26.0).clamp(hit + 1, 100);
    let mount = ticks("slash_grab_mount_tick", 16.0).clamp(1, dismount - 1);
    (mount, hit, dismount)
}

/// CindervaneGroundCombatBehaviour.CombatSnapshot.
#[derive(Clone, Copy)]
pub struct CombatSnapshot {
    pub gap: f64,
    pub facing: bool,
    pub away_speed: f64,
    pub target_speed: f64,
    pub nearby_enemies: usize,
    pub health_ratio: f64,
}

impl CombatSnapshot {
    fn score(self, kind: Attack) -> Option<f64> {
        let gap = self.gap;
        if !self.facing {
            return None;
        }
        Some(match kind {
            Attack::Bite if gap <= 4.5 => 56.0 + (4.5 - gap) * 3.0,
            Attack::DoubleBite if gap <= 4.75 => {
                92.0 + (4.75 - gap) * 6.0
                    + self.away_speed.max(0.0) * 18.0
                    + self.health_ratio * 8.0
            }
            Attack::SlashGrab if (2.0..=6.25).contains(&gap) => {
                84.0 + self.health_ratio * 12.0 + if gap >= 3.0 { 8.0 } else { -8.0 }
                    - self.away_speed.max(0.0) * 10.0
            }
            Attack::MagmaVolley if (8.0..=32.0).contains(&gap) => {
                68.0 + ((gap - 8.0) * 0.8).min(18.0)
                    + self.nearby_enemies.saturating_sub(1) as f64 * 10.0
                    + if self.target_speed < 0.25 { 10.0 } else { 0.0 }
            }
            _ => return None,
        })
    }
}

#[derive(Default)]
pub struct Abilities {
    running: Option<Running>,
    last_attack_tick: Option<u64>,
    cooldown: [u64; 4],
    ai_cooldown: [u64; 4],
    recovery_until: u64,
    cadence: u64,
    major_until: u64,
    fire_until: u64,
    fire_cooldown: u64,
    ai_fire_cooldown: u64,
    ai_fire_started: Option<u64>,
    ai_fire_ticks: u16,
    rider_fire: Option<i32>,
    crash_height: Option<f64>,
    shots: Vec<Shot>,
    pub last: Option<Attack>,
    decision_last: Option<Attack>,
    previous: Option<Attack>,
}

struct Running {
    kind: Attack,
    target: i32,
    strike_target: Option<i32>,
    start: u64,
    held: bool,
    applied_hits: u8,
    rider: Option<i32>,
    first_hits: Vec<i32>,
}

pub struct Shot {
    position: [f64; 3],
    motion: [f64; 3],
}

pub fn enemy(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(mobs), Some(view)) = (MOBS.get(), target.view()) else {
        return false;
    };
    target.id() != mob.id()
        && view.kind & ENTITY_LIVING != 0
        && target.flags() & ENTITY_ALIVE != 0
        && !matches!(mobs.game_mode(target), Some(1 | 3))
        && !crate::allies::is_ally(world, mob, target)
        && !mob.has_indirect_passenger(target.id())
}

impl Abilities {
    pub fn debug_snapshot(&self, now: u64) -> serde_json::Value {
        let cooldowns: std::collections::BTreeMap<_, _> = ATTACKS
            .iter()
            .enumerate()
            .map(|(i, attack)| {
                (
                    attack.name(),
                    self.cooldown[i]
                        .max(self.ai_cooldown[i])
                        .saturating_sub(now),
                )
            })
            .collect();
        serde_json::json!({
            "ability":self.running.as_ref().map(|a| a.kind.name()),
            "age":self.running.as_ref().map(|a| now.saturating_sub(a.start)),
            "last":self.last.map(Attack::name),
            "decisionLast":self.decision_last.map(Attack::name),
            "previous":self.previous.map(Attack::name),
            "cooldowns":cooldowns,"cadence":self.cadence.saturating_sub(now),
            "majorCooldown":self.major_until.saturating_sub(now),
            "globalRecovery":self.recovery_until.saturating_sub(now),
            "fireCooldown":self.fire_cooldown.max(self.ai_fire_cooldown).saturating_sub(now),"fire":now<self.fire_until
        })
    }

    pub const fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn active(&self) -> Option<Attack> {
        self.running.as_ref().map(|action| action.kind)
    }

    pub const fn holding(&self, id: i32) -> bool {
        matches!(&self.running, Some(action) if action.held && action.target == id)
    }

    pub fn fire_active(&self) -> bool {
        tick_count() < self.fire_until
    }

    pub fn fire_rider(&self) -> Option<i32> {
        self.rider_fire.filter(|_| self.fire_active())
    }

    pub fn suppress_fire(&mut self) {
        self.fire_until = 0;
        self.ai_fire_started = None;
        self.ai_fire_ticks = 0;
        self.rider_fire = None;
        self.crash_height = None;
        self.fire_cooldown = self.fire_cooldown.max(tick_count() + 100);
    }

    pub fn choose(&mut self, now: u64, target: i32, snapshot: CombatSnapshot) -> bool {
        if !snapshot.facing || !self.ai_ready(now) {
            return false;
        }
        let index = [
            Attack::DoubleBite,
            Attack::SlashGrab,
            Attack::MagmaVolley,
            Attack::Bite,
        ]
        .into_iter()
        .filter_map(|kind| ATTACKS.iter().position(|&a| a == kind).map(|i| (i, kind)))
        .filter_map(|(i, kind)| {
            if !self.ai_attack_available(now, i, kind) || !configured_enabled(kind) {
                return None;
            }
            let penalty = self.decision_penalty(kind);
            let score = snapshot.score(kind)? - penalty
                + (crate::ai::random(10_000) as f64 / 10_000.0 - 0.5) * 4.0;
            Some((i, score))
        })
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i);
        let Some(i) = index else { return false };
        self.start_ai_attack(now, target, i);
        self.remember_decision(ATTACKS[i]);
        true
    }

    pub(super) fn ai_ready(&self, now: u64) -> bool {
        !self.busy() && now >= self.cadence && now >= self.recovery_until
    }

    pub(super) fn ground_prey_bite(&mut self, now: u64, target: i32, gap: f64) -> bool {
        if !self.ai_ready(now)
            || gap > 4.5
            || !self.ai_attack_available(now, 0, Attack::Bite)
            || !configured_enabled(Attack::Bite)
        {
            return false;
        }
        self.start_ai_attack(now, target, 0);
        self.remember_decision(Attack::Bite);
        true
    }

    fn start_ai_attack(&mut self, now: u64, target: i32, i: usize) {
        let kind = ATTACKS[i];
        let (_, cadence, cooldown) = kind.timers();
        self.running = Some(Running {
            kind,
            target,
            strike_target: None,
            start: now,
            held: false,
            applied_hits: 0,
            rider: None,
            first_hits: Vec::new(),
        });
        self.record_ai_attack(now, i, kind, cadence, cooldown);
        self.last = Some(kind);
    }

    // Each released ground/air behavior starts with empty choice history.
    // Cooldowns and the last actual attack are entity-owned instead.
    pub(super) fn reset_decision_history(&mut self) {
        self.decision_last = None;
        self.previous = None;
    }

    pub(super) fn reset_fire_decision_age(&mut self, now: u64) {
        if self.ai_fire_started.is_some() {
            self.ai_fire_started = Some(now);
            self.ai_fire_ticks = 0;
        }
    }

    fn remember_decision(&mut self, kind: Attack) {
        self.previous = self.decision_last;
        self.decision_last = Some(kind);
    }

    fn decision_penalty(&self, kind: Attack) -> f64 {
        if self.decision_last == Some(kind) {
            26.0
        } else if self.previous == Some(kind) {
            10.0
        } else {
            0.0
        }
    }

    /// The release shares the major lock across ground and air behaviors.
    /// Its repeat lockouts are shorter than the corresponding AI cooldowns.
    fn ai_attack_available(&self, now: u64, index: usize, kind: Attack) -> bool {
        now >= self.cooldown[index]
            && now >= self.ai_cooldown[index]
            && (kind.major_lock() == 0 || now >= self.major_until)
    }

    fn record_ai_attack(
        &mut self,
        now: u64,
        index: usize,
        kind: Attack,
        cadence: u64,
        cooldown: u64,
    ) {
        self.cadence = now + cadence;
        let ai_minimum = if kind == Attack::MagmaVolley {
            400
        } else {
            cooldown
        };
        self.ai_cooldown[index] = now.saturating_add(ai_minimum);
        self.major_until = self.major_until.max(now + kind.major_lock());
    }

    fn start_ai_fire(&mut self, now: u64) -> bool {
        if self.rider_fire.is_some()
            || now < self.fire_until
            || self.busy()
            || now < self.cadence
            || now < self.recovery_until
            || now < self.major_until
            || now < self.fire_cooldown
            || now < self.ai_fire_cooldown
            || !crate::dragon_config::enabled("cindervane", "fire_body")
        {
            return false;
        }
        self.ai_fire_started = Some(now);
        self.ai_fire_ticks = 0;
        self.fire_until = now + 1001;
        self.ai_fire_cooldown = now + 240;
        self.cadence = now + 10;
        self.major_until = now + 100;
        true
    }

    pub(crate) fn end_ai_fire(&mut self, now: u64) {
        if self.ai_fire_started.take().is_some() {
            self.fire_until = 0;
            self.ai_fire_ticks = 0;
            self.fire_cooldown = self.fire_cooldown.max(now + 40);
        }
    }

    /// The release updates its overlay separately from the committed attack.
    pub(crate) fn update_ai_fire(
        &mut self,
        now: u64,
        gap: f64,
        visible: bool,
        wet: bool,
        airborne: bool,
    ) {
        if self.ai_fire_started.is_some() {
            self.ai_fire_ticks = self.ai_fire_ticks.saturating_add(1);
            let age = self.ai_fire_ticks;
            let max_age = if airborne { 160 } else { 180 };
            if wet || !self.busy() && (age >= max_age || age >= 60 && (gap > 11.0 || !visible)) {
                self.end_ai_fire(now);
            }
        }
    }

    pub(crate) fn ground_fire(&mut self, now: u64, gap: f64, nearby_enemies: usize) -> bool {
        (gap <= 3.25 || (nearby_enemies >= 2 && gap <= 6.5)) && self.start_ai_fire(now)
    }

    pub(crate) fn air_fire(&mut self, now: u64, gap: f64, wet: bool) -> bool {
        !wet && gap <= 3.5 && self.start_ai_fire(now)
    }

    pub(crate) fn air_attack(
        &mut self,
        now: u64,
        target: i32,
        gap: f64,
        facing: bool,
        prey: bool,
        bomb: bool,
    ) -> bool {
        if !self.ai_ready(now) || !facing || (prey && bomb) {
            return false;
        }
        let choices = if bomb {
            [(Attack::MagmaVolley, 100.0), (Attack::Bite, 0.0)]
        } else {
            [
                (
                    Attack::DoubleBite,
                    if !prey && gap <= 5.25 {
                        92.0 + (5.25 - gap) * 6.0
                    } else {
                        0.0
                    },
                ),
                (
                    Attack::Bite,
                    if gap <= 5.75 {
                        58.0 + (5.75 - gap) * 3.0
                    } else {
                        0.0
                    },
                ),
            ]
        };
        let Some((_, index, _)) = choices
            .into_iter()
            .filter_map(|(kind, score)| {
                let index = ATTACKS.iter().position(|&a| a == kind)?;
                if score <= 0.0
                    || !self.ai_attack_available(now, index, kind)
                    || !configured_enabled(kind)
                {
                    return None;
                }
                let penalty = self.decision_penalty(kind);
                Some((
                    kind,
                    index,
                    score - penalty + (crate::ai::random(10000) as f64 / 10000.0 - 0.5) * 4.0,
                ))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
        else {
            return false;
        };
        self.start_ai_attack(now, target, index);
        // Surface bombardment is an opportunity, not a scored melee choice.
        if !bomb {
            self.remember_decision(ATTACKS[index]);
        }
        true
    }

    // DragonAbility.end and DragonCombatHandler apply the same intrinsic
    // cooldown and ten-tick recovery on completion and forced interruption.
    fn end_attack(&mut self, now: u64) {
        if let Some(action) = self.running.take() {
            let index = ATTACKS.iter().position(|&a| a == action.kind).unwrap();
            self.cooldown[index] = now.saturating_add(rider_timers(action.kind).1);
            self.recovery_until = self.recovery_until.max(now.saturating_add(10));
        }
    }

    pub(super) fn stop_ai_goal(&mut self, now: u64, airborne: bool) {
        if airborne && !self.rider_attack() {
            self.end_attack(now);
        }
        self.end_ai_fire(now);
    }

    // DragonCombatHandler's prey gate recognizes both bite ability names.
    // It interrupts only the primary non-bite ability, not an existing overlay.
    pub(super) fn enforce_prey_bite(&mut self, now: u64) {
        if matches!(self.active(), Some(Attack::SlashGrab | Attack::MagmaVolley)) {
            self.end_attack(now);
        }
    }

    /// The release starts its cooldown when the ability ends.
    pub fn start_rider(&mut self, now: u64, rider: i32, kind: Attack) -> bool {
        let index = ATTACKS.iter().position(|&a| a == kind).unwrap();
        if self.busy()
            || now < self.recovery_until
            || now < self.cooldown[index]
            || !configured_enabled(kind)
        {
            return false;
        }
        self.running = Some(Running {
            kind,
            target: -1,
            strike_target: None,
            start: now,
            held: false,
            applied_hits: 0,
            rider: Some(rider),
            first_hits: Vec::new(),
        });
        self.last = Some(kind);
        true
    }

    pub fn rider_attack(&self) -> bool {
        self.running.as_ref().is_some_and(|a| a.rider.is_some())
    }

    pub fn start_fire(&mut self, now: u64, rider: i32) -> bool {
        if now < self.fire_until
            || now < self.fire_cooldown
            || now < self.recovery_until
            || !crate::dragon_config::enabled("cindervane", "fire_body")
        {
            return false;
        }
        self.rider_fire = Some(rider);
        self.fire_until = now + 1001;
        true
    }

    pub fn stop_fire(&mut self, now: u64) {
        if self.rider_fire.take().is_some() {
            self.fire_until = 0;
            self.fire_cooldown = now + 40;
            self.crash_height = None;
        }
    }

    pub fn rider_tick(&mut self, world: World<'_>, mob: Entity<'_>, rider: Option<i32>) {
        let now = tick_count();
        if self.rider_attack() {
            if self.running.as_ref().and_then(|a| a.rider) == rider {
                self.tick_attack(world, mob);
            } else {
                self.end_attack(now);
            }
        }
        if let Some(owner) = self.rider_fire {
            let Some(view) = mob.view() else { return };
            if rider != Some(owner)
                || now >= self.fire_until
                || mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
                || world
                    .fluid_id(crate::flight::cell(view.position))
                    .is_some_and(|f| f.ends_with("water"))
            {
                self.stop_fire(now);
                return;
            }
            fire_aura(world, mob);
            let forward_crash = if !view.on_ground {
                let horizontal = view.motion[0].hypot(view.motion[2]);
                let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
                let direction = if horizontal > 0.01 {
                    [
                        view.motion[0] / horizontal,
                        0.0,
                        view.motion[2] / horizontal,
                    ]
                } else {
                    [-sin, 0.0, cos]
                };
                let origin = add(view.position, [0.0, 1.375, 0.0]);
                let reach = (2.5 * 0.75 + horizontal * 2.0 + 0.75).clamp(1.5, 4.0);
                world
                    .raycast(
                        origin,
                        add(origin, direction.map(|v| v * reach)),
                        Some(mob.id()),
                    )
                    .and_then(|(block, _)| block)
                    .map(|b| {
                        [
                            f64::from(b.x) + 0.5,
                            f64::from(b.y) + 0.5,
                            f64::from(b.z) + 0.5,
                        ]
                    })
            } else {
                None
            };
            if let Some(impact) = forward_crash {
                fire_crash(world, mob, impact);
                self.stop_fire(now);
                self.end_attack(now);
            } else if !view.on_ground {
                self.crash_height = Some(
                    self.crash_height
                        .map_or(view.position[1], |h| h.max(view.position[1])),
                );
            } else if self
                .crash_height
                .take()
                .is_some_and(|h| h - view.position[1] >= 7.0)
            {
                fire_crash(world, mob, view.position);
                self.stop_fire(now);
                self.end_attack(now);
            }
        }
    }

    pub fn tick_attack(&mut self, world: World<'_>, mob: Entity<'_>) {
        let now = tick_count();
        if self.last_attack_tick == Some(now) {
            return;
        }
        let Some(action) = self.running.as_mut() else {
            return;
        };
        self.last_attack_tick = Some(now);
        let age = now.saturating_sub(action.start);
        if action.kind == Attack::SlashGrab {
            tick_slash(world, mob, action, age);
            if age >= 40 {
                self.end_attack(now);
            }
            return;
        }
        if matches!(action.kind, Attack::Bite | Attack::DoubleBite) {
            let damage = match action.kind {
                Attack::Bite => configured_damage("bite", 12.0),
                _ => configured_damage("double_bite", 15.0),
            };
            let outputs = bite_outputs(action.kind, age, &mut action.applied_hits);
            for index in 0..2 {
                if outputs & (1 << index) == 0 {
                    continue;
                }
                if action.rider.is_some() {
                    rider_bite(world, mob, damage, &mut action.first_hits, index == 1);
                } else {
                    ai_bite(world, mob, damage, &mut action.first_hits, index == 1);
                }
            }
            if age >= action.kind.timers().0 {
                self.end_attack(now);
            }
            return;
        }
        if let Some(rider) = action.rider {
            match (action.kind, age) {
                (Attack::MagmaVolley, age) if volley_due(age) => {
                    self.shots.extend(volley(world, mob, Some(rider)));
                    crate::audio::volley(world, mob);
                }
                _ => {}
            }
            if age >= rider_timers(action.kind).0 {
                self.end_attack(now);
            }
            return;
        }
        match (action.kind, age) {
            (Attack::MagmaVolley, age) if volley_due(age) => {
                let shots = volley(world, mob, None);
                if !shots.is_empty() {
                    crate::audio::volley(world, mob);
                    self.shots.extend(shots);
                }
            }
            _ => {}
        }
        if age >= action.kind.timers().0 {
            self.end_attack(now);
        }
    }

    pub fn take_effects(&mut self) -> (Vec<Shot>, bool) {
        (
            std::mem::take(&mut self.shots),
            self.fire_active() && self.rider_fire.is_none(),
        )
    }

    pub fn keep_shots(&mut self, shots: Vec<Shot>) {
        self.shots = shots;
    }
}

/// Fire Body cooking runs in the serial content tick, outside parallel mob AI islands.
pub fn cook(world: World<'_>, mob: Entity<'_>, rider: i32) {
    let Some(view) = mob.view() else { return };
    // shortcut: match the port's ridden ground mode (on ground and not ascending),
    // until the controller tracks all of Java's flight transitions and support probe.
    if !view.on_ground
        || view.motion[1] > 0.0
        || world
            .fluid_id(crate::flight::cell(view.position))
            .is_some_and(|fluid| fluid.ends_with("water") || fluid.ends_with("lava"))
    {
        return;
    }
    if terrain::cook(world, view.position)
        && let Some(entities) = ENTITIES.get()
    {
        entities.with_entity(world, rider, |player| {
            crate::advancements::award(player, "cook_with_fire_dragon", "cook_with_fire_dragon");
        });
    }
}

fn rider_timers(kind: Attack) -> (u64, u64) {
    match kind {
        Attack::Bite => (12, 15),
        Attack::DoubleBite => (20, 20),
        Attack::SlashGrab => (40, 7),
        Attack::MagmaVolley => (29, magma_cooldown()),
    }
}

// Bite emits once during its active section; Double Bite emits each
// outstanding output during startup, then has four ticks of recovery.
fn bite_outputs(kind: Attack, age: u64, applied: &mut u8) -> u8 {
    let due = match kind {
        Attack::Bite if (5..7).contains(&age) => 1,
        Attack::DoubleBite if (4..16).contains(&age) => {
            if age >= 11 {
                3
            } else {
                1
            }
        }
        _ => 0,
    };
    let pending = due & !*applied;
    *applied |= pending;
    pending
}

fn melee_candidate(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    enemy(world, mob, target)
        && !village_defender(target.type_id())
        && target.is_attackable() == Some(true)
}

fn rider_bite(
    world: World<'_>,
    mob: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    let (Some(entities), Some(body), Some(view)) = (ENTITIES.get(), mob.body(), mob.view()) else {
        return;
    };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let range = if view.on_ground { 4.0 } else { 4.6 };
    // CindervaneBiteAbility.selectTargets: body-forward swept box, using the released width.
    let forward = 5.0 + (body.max[0] - body.min[0]) * 0.35;
    let height = (body.max[1] - body.min[1]) * 0.52;
    let origin = add(view.position, [-sin * forward, height, cos * forward]);
    let end = add(origin, [-sin * range, 0.0, cos * range]);
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - range);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + range);
    crate::debug::ability_box(world, mob, min, max, 0xFF5533);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if melee_candidate(world, mob, target) {
                bite_hit(world, mob, target, damage, first_hits, repeat);
            }
        });
    }
}

fn look(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [-sy * cp, -sp, cy * cp]
}

fn slash_point(
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
    side: f64,
    forward: f64,
    height: f64,
) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    add(
        add(position, [-cos * side, height, -sin * side]),
        look(yaw, pitch).map(|v| v * forward),
    )
}

fn rider_grab_candidate(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (entities, mobs, view) = (ENTITIES.get()?, MOBS.get()?, mob.view()?);
    let center = slash_point(view.position, view.yaw, view.pitch, 1.6, 5.25, 1.15);
    let width =
        crate::dragon_config::extra("cindervane", "slash_grab_max_target_width", 4.3).max(0.1);
    let height =
        crate::dragon_config::extra("cindervane", "slash_grab_max_target_height", 4.3).max(0.1);
    entities
        .entities_in(
            world,
            add(center, [-3.0; 3]),
            add(center, [3.0; 3]),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    let body = target.body()?;
                    let at = target.view()?;
                    (melee_candidate(world, mob, target)
                        && target.vehicle().is_none()
                        && mobs.passengers(target).is_empty()
                        && !mobs
                            .kind(target)
                            .is_some_and(|k| k.starts_with("saintsdragons:"))
                        && body.max[0] - body.min[0] <= width
                        && body.max[2] - body.min[2] <= width
                        && body.max[1] - body.min[1] <= height)
                        .then_some((id, length_squared(offset(at.position, center))))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn hold_rider_grab(world: World<'_>, mob: Entity<'_>, id: i32) {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
        return;
    };
    // Java holdGrabbedTarget uses the controlling owner's animated locator, with this
    // neutral anchor when a fresh sample is unavailable.
    let fallback = slash_point(view.position, view.yaw, view.pitch, 1.2, 1.0, 1.0);
    let hold = grab_bone(mob).unwrap_or(fallback);
    entities.with_entity(world, id, |target| {
        if let Some(at) = target.view() {
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion: offset(hold, at.position),
                ..EntityChange::default()
            });
            target.reset_fall_distance();
        }
    });
}

fn grab_bone(mob: Entity<'_>) -> Option<[f64; 3]> {
    let mobs = MOBS.get()?;
    let owner = taming::owner(mob)?;
    let view = mob.view()?;
    let reported = mobs.rig_bone_position(mob, "automountBoneRight", Some(&owner))?;
    // Keep a valid sample within the dragon's grab reach even if a client lies.
    Some(clamp_grab_bone(view.position, reported))
}

fn clamp_grab_bone(origin: [f64; 3], position: [f64; 3]) -> [f64; 3] {
    let delta = offset(position, origin);
    let distance = length_squared(delta).sqrt();
    if distance > 8.0 {
        add(origin, delta.map(|v| v * (8.0 / distance)))
    } else {
        position
    }
}

fn tick_slash(world: World<'_>, mob: Entity<'_>, action: &mut Running, age: u64) {
    let (mount, hit, dismount) = slash_ticks();
    if action
        .strike_target
        .is_none_or(|id| !strike_alive(world, mob, id))
    {
        action.strike_target = strike_candidate(world, mob);
    }
    if action.held && !strike_alive(world, mob, action.target) {
        action.held = false;
    }
    if (mount..dismount).contains(&age) {
        if !action.held
            && let Some(id) = rider_grab_candidate(world, mob)
        {
            action.target = id;
            action.held = true;
        }
        if action.held {
            hold_rider_grab(world, mob, action.target);
        }
    }
    let primary = if action.held {
        action.target
    } else {
        action.strike_target.unwrap_or(-1)
    };
    if age >= hit && action.applied_hits & 1 == 0 {
        rider_slash(
            world,
            mob,
            primary,
            configured_damage("slash_grab_hit1", 5.0),
        );
        action.applied_hits |= 1;
    }
    if age >= dismount && action.applied_hits & 2 == 0 {
        rider_slash(
            world,
            mob,
            primary,
            configured_damage("slash_grab_hit2", 7.0),
        );
        if action.held
            && let Some(entities) = ENTITIES.get()
        {
            entities.with_entity(world, primary, |target| {
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0, -0.65, 0.0],
                    ..EntityChange::default()
                });
            });
        }
        action.held = false;
        action.applied_hits |= 2;
    }
}

fn rider_slash(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    if let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) {
        entities.with_entity(world, primary, |target| {
            if enemy(world, mob, target) && !village_defender(target.type_id()) {
                ai.attack(
                    world,
                    mob,
                    primary,
                    damage * crate::hunger::melee_multiplier(mob),
                );
            }
        });
    }
    slash(world, mob, primary, damage);
}

const fn volley_due(age: u64) -> bool {
    matches!(age, 3 | 13 | 23)
}

fn volley(world: World<'_>, mob: Entity<'_>, rider: Option<i32>) -> Vec<Shot> {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return Vec::new();
    };
    let rider_look = rider.and_then(|id| ENTITIES.get()?.with_entity(world, id, |p| p.view())?);
    let (yaw, head_yaw, pitch) = rider_look.map_or((view.yaw, view.head_yaw, view.pitch), |look| {
        (look.yaw, look.yaw, look.pitch)
    });
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    // FIREBALL_MOUTH_EVENT triggers one 18-spark burst in the released client.
    // The host has no animated head locator here, so use the volley origin
    // with stock flame/smoke particles in place of the custom emitter.
    if let Some(effects) = EFFECTS.get() {
        let (sy, cy) = f64::from(head_yaw).to_radians().sin_cos();
        let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
        let at = add(
            add(center, [0.0, 1.5, 0.0]),
            [-sy * cp, -sp, cy * cp].map(|v| v * ((body.max[0] - body.min[0]) * 0.75 + 1.2)),
        );
        effects.particles(world, "minecraft:flame", at, [0.15; 3], 0.15, 8);
        effects.particles(world, "minecraft:smoke", at, [0.15; 3], 0.15, 10);
    }
    volley_shots(
        center,
        body.max[0] - body.min[0],
        yaw,
        head_yaw,
        pitch,
        |range| (crate::ai::random(1001) as f64 / 1000.0 - 0.5) * range,
    )
}

/// CindervaneFireballVolleyAbility: three blocks from the mouth, fired along
/// head yaw and pitch with independent yaw/pitch jitter, in every combat mode.
fn volley_shots(
    center: [f64; 3],
    width: f64,
    yaw: f32,
    head_yaw: f32,
    pitch: f32,
    mut jitter: impl FnMut(f64) -> f64,
) -> Vec<Shot> {
    let direction = |yaw: f64, pitch: f64| {
        let (s, c) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        [-s * cp, -sp, c * cp]
    };
    let forward = direction(f64::from(yaw), f64::from(pitch));
    let origin = add(
        add(center, [0.0, 1.5, 0.0]),
        forward.map(|v| v * width * 0.75),
    );
    [-9.5, 0.0, 9.5]
        .into_iter()
        .map(|spread| {
            let d = direction(
                f64::from(head_yaw) + spread + jitter(6.0),
                f64::from(pitch) + jitter(4.0),
            );
            Shot {
                position: add(origin, d.map(|v| v * 5.0)),
                motion: add(d.map(|v| v * 0.55), [0.0, -0.15, 0.0]),
            }
        })
        .collect()
}

/// CindervaneFireBodyAbility applies the same aura whether ridden or autonomous.
fn fire_aura(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(mobs), Some(view), Some(body)) =
        (ENTITIES.get(), MOBS.get(), mob.view(), mob.body())
    else {
        return;
    };
    terrain::aura(world, view.position);
    let (min, max) = fire_aura_bounds(body.min, body.max, true);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                && target.flags() & ENTITY_ALIVE != 0
                && (impact_ally(world, mob, target) || mob.has_indirect_passenger(id))
            {
                if let Some(effects) = EFFECTS.get() {
                    effects.add_effect_with_flags(
                        target,
                        "minecraft:fire_resistance",
                        60,
                        0,
                        true,
                        false,
                        false,
                    );
                    effects.add_effect_with_flags(
                        target,
                        "minecraft:resistance",
                        40,
                        4,
                        true,
                        false,
                        false,
                    );
                }
                mobs.set_on_fire(target, 0);
            }
        });
    }
    let (min, max) = fire_aura_bounds(body.min, body.max, false);
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if !enemy(world, mob, target)
                || impact_ally(world, mob, target)
                || fire_immune(target)
                || target.is_attackable() != Some(true)
            {
                return;
            }
            target.hurt(
                "minecraft:dragon_breath",
                configured_damage("fire_body", 3.0),
            );
            mobs.set_on_fire(target, 80);
            if let Some(at) = target.view() {
                let delta = offset(at.position, center);
                let length = length_squared(delta).sqrt();
                if length > 0.01 {
                    target.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: add(
                            at.motion,
                            [delta[0] / length * 0.15, 0.05, delta[2] / length * 0.15],
                        ),
                        ..EntityChange::default()
                    });
                }
            }
        });
    }
    if tick_count().is_multiple_of(5)
        && let Some(effects) = EFFECTS.get()
    {
        effects.particles(
            world,
            "minecraft:flame",
            add(view.position, [0.0, 1.0, 0.0]),
            [1.3, 0.8, 1.3],
            0.06,
            12,
        );
    }
}

fn fire_aura_bounds(min: [f64; 3], max: [f64; 3], allies: bool) -> ([f64; 3], [f64; 3]) {
    let inflation = if allies {
        [5.0, 3.25, 5.0]
    } else {
        [3.5, 2.5, 3.5]
    };
    (offset(min, inflation), add(max, inflation))
}

/// DragonEntity.isAlly also protects village defenders from area effects.
pub(crate) fn impact_ally(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    crate::allies::is_ally(world, mob, target) || village_defender(target.type_id())
}

fn village_defender(kind: &str) -> bool {
    matches!(
        kind.trim_start_matches("minecraft:"),
        "iron_golem" | "villager" | "wandering_trader"
    )
}

#[test]
fn village_defenders_are_protected_from_dragon_impacts() {
    assert!(village_defender("minecraft:iron_golem"));
    assert!(village_defender("minecraft:villager"));
    assert!(village_defender("wandering_trader"));
    assert!(!village_defender("minecraft:pillager"));
    assert!(!village_defender("minecraft:zombie_villager"));
}

pub(crate) fn fire_immune(entity: Entity<'_>) -> bool {
    crate::TAGS.get().is_some_and(|tags| {
        tags.contains(
            "entity_type",
            "saintsdragons:immune_to/fire",
            MOBS.get()
                .and_then(|m| m.kind(entity))
                .unwrap_or_else(|| entity.type_id()),
        )
    })
}

fn fire_crash(world: World<'_>, mob: Entity<'_>, pos: [f64; 3]) {
    let damage = crate::dragon_config::extra("cindervane", "fire_body_explosion_damage", 200.0)
        .max(0.0) as f32;
    let self_damage =
        crate::dragon_config::extra("cindervane", "fire_body_self_damage_on_crash", 40.0).max(0.0)
            as f32;
    if let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) {
        if let Some(effects) = EFFECTS.get() {
            for id in mobs.passengers(mob) {
                entities.with_entity(world, id, |target| {
                    effects.add_effect_with_flags(
                        target,
                        "minecraft:resistance",
                        20,
                        4,
                        true,
                        false,
                        false,
                    );
                });
            }
            for id in
                entities.entities_in(world, add(pos, [-19.0; 3]), add(pos, [19.0; 3]), mob.id())
            {
                entities.with_entity(world, id, |target| {
                    if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                        && target.flags() & ENTITY_ALIVE != 0
                        && impact_ally(world, mob, target)
                    {
                        effects.add_effect_with_flags(
                            target,
                            "minecraft:resistance",
                            40,
                            4,
                            true,
                            false,
                            false,
                        );
                        effects.add_effect_with_flags(
                            target,
                            "minecraft:fire_resistance",
                            200,
                            0,
                            true,
                            false,
                            false,
                        );
                        mobs.set_on_fire(target, 0);
                    }
                });
            }
        }
        // The native explosion is performed before this additional direct damage pass.
        terrain::crash_explosion(world, mob, pos);
        let responsible = mobs
            .passengers(mob)
            .first()
            .and_then(|&rider| {
                entities
                    .with_entity(world, rider, |entity| {
                        entity.as_player()?;
                        mobs.uuid(entity)
                    })
                    .flatten()
            })
            .or_else(|| taming::owner(mob));
        if let Some(owner) = responsible {
            crate::advancements::award_uuid(world, owner, "tactical_nuke", "tactical_nuke");
        }
        let passengers = mobs.passengers(mob);
        for id in entities.entities_in(world, add(pos, [-17.5; 3]), add(pos, [17.5; 3]), mob.id()) {
            entities.with_entity(world, id, |target| {
                if target.id() != mob.id()
                    && target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                    && target.flags() & ENTITY_ALIVE != 0
                    && !passengers.contains(&id)
                    && !impact_ally(world, mob, target)
                    && !fire_immune(target)
                    && target
                        .hurt_by(mob.id(), "minecraft:player_explosion", damage)
                        .unwrap_or(false)
                {
                    mobs.set_on_fire(target, 160);
                }
            });
        }
    }
    if self_damage > 0.0 {
        mob.hurt_by(mob.id(), "minecraft:player_explosion", self_damage);
    }
    terrain::crash_imprint(world, pos);
    crate::vfx::cindervane_crash(world, pos, mob.id());
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            pos,
            "saintsdragons:cindervane_fire_body_explosion",
            moddedmc_api::effects::SOUND_NEUTRAL,
            2.0,
            1.0,
        );
    }
    terrain::crash_ignite(world, pos);
}

fn ai_bite(
    world: World<'_>,
    mob: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    // The release resolves the current AI target at each output tick,
    // including after it moves out of the initial selection range.
    if let Some(id) = ai.target(mob) {
        entities.with_entity(world, id, |target| {
            bite_hit(world, mob, target, damage, first_hits, repeat);
        });
    }
}

fn bite_hit(
    world: World<'_>,
    mob: Entity<'_>,
    target: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    let (Some(ai), Some(mobs), Some(view)) = (MOB_AI.get(), MOBS.get(), mob.view()) else {
        return;
    };
    if !enemy(world, mob, target) || village_defender(target.type_id()) {
        return;
    }
    let id = target.id();
    if repeat && first_hits.contains(&id) {
        mobs.reset_hurt_cooldown(target);
    }
    if ai.attack(
        world,
        mob,
        id,
        damage * crate::hunger::melee_multiplier(mob),
    ) && !repeat
    {
        first_hits.push(id);
    }
    // Java applies the push even when damage is rejected.
    if let Some(at) = target.view() {
        let [x, _, z] = look(view.yaw, view.pitch);
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: add(
                at.motion,
                [x * 0.3, if view.on_ground { 0.05 } else { 0.15 }, z * 0.3],
            ),
            ..EntityChange::default()
        });
    }
}

fn strike_alive(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    ENTITIES.get().is_some_and(|entities| {
        entities.with_entity(world, id, |target| {
            enemy(world, mob, target)
                && !village_defender(target.type_id())
                && target.vehicle().is_none()
        }) == Some(true)
    })
}

fn strike_candidate(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (entities, view) = (ENTITIES.get()?, mob.view()?);
    let center = slash_point(view.position, view.yaw, view.pitch, 1.6, 5.25, 1.15);
    entities
        .entities_in(
            world,
            add(center, [-3.0; 3]),
            add(center, [3.0; 3]),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    let at = target.view()?;
                    (melee_candidate(world, mob, target) && target.vehicle().is_none())
                        .then_some((id, length_squared(offset(at.position, center))))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn slash(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let center = slash_point(view.position, view.yaw, view.pitch, 1.6, 5.25, 1.15);
    for id in entities.entities_in(
        world,
        add(center, [-3.0; 3]),
        add(center, [3.0; 3]),
        mob.id(),
    ) {
        if id == primary {
            continue;
        }
        entities.with_entity(world, id, |target| {
            if !melee_candidate(world, mob, target) || target.vehicle().is_some() {
                return;
            }
            ai.attack(
                world,
                mob,
                id,
                damage * crate::hunger::melee_multiplier(mob),
            );
        });
    }
}

pub fn effects(world: World<'_>, mob: Entity<'_>, shots: &mut Vec<Shot>, fire: bool) {
    if fire
        && let Some(view) = mob.view()
        && !world
            .fluid_id(crate::flight::cell(view.position))
            .is_some_and(|fluid| fluid.ends_with("water"))
    {
        fire_aura(world, mob);
    }
    for shot in shots.drain(..) {
        crate::effect_actors::fireball(world, mob, shot.position, shot.motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bite_outputs_are_once_only_and_double_bite_has_recovery() {
        let mut applied = 0;
        assert_eq!(bite_outputs(Attack::Bite, 4, &mut applied), 0);
        assert_eq!(bite_outputs(Attack::Bite, 6, &mut applied), 1);
        assert_eq!(bite_outputs(Attack::Bite, 6, &mut applied), 0);
        assert_eq!(bite_outputs(Attack::Bite, 7, &mut 0), 0);
        let mut applied = 0;
        assert_eq!(bite_outputs(Attack::DoubleBite, 3, &mut applied), 0);
        assert_eq!(bite_outputs(Attack::DoubleBite, 4, &mut applied), 1);
        assert_eq!(bite_outputs(Attack::DoubleBite, 10, &mut applied), 0);
        assert_eq!(bite_outputs(Attack::DoubleBite, 11, &mut applied), 2);
        assert_eq!(bite_outputs(Attack::DoubleBite, 15, &mut applied), 0);
        assert_eq!(bite_outputs(Attack::DoubleBite, 12, &mut 0), 3);
        assert_eq!(bite_outputs(Attack::DoubleBite, 16, &mut 0), 0);
        assert_eq!(Attack::DoubleBite.timers().0, 20);
        assert_eq!(rider_timers(Attack::DoubleBite).0, 20);
    }

    #[test]
    fn slash_search_and_fallback_follow_pitch() {
        let origin = [10.0, 20.0, 30.0];
        let flat = slash_point(origin, 0.0, 0.0, 1.6, 5.25, 1.15);
        assert_eq!(flat, [8.4, 21.15, 35.25]);
        let down = slash_point(origin, 0.0, 30.0, 1.6, 5.25, 1.15);
        assert!((down[1] - (21.15 - 2.625)).abs() < 1e-9);
        assert!(down[2] < flat[2]);
        let up = slash_point(origin, 90.0, -30.0, 1.2, 1.0, 1.0);
        assert!((up[1] - 21.5).abs() < 1e-9);
        assert!((up[2] - 28.8).abs() < 1e-9);
    }

    #[test]
    fn volley_bursts_and_shared_major_lock_have_release_boundaries() {
        assert_eq!(
            (0..=29).filter(|&age| volley_due(age)).collect::<Vec<_>>(),
            vec![3, 13, 23]
        );
        let mut state = Abilities::default();
        assert!(state.ground_fire(10, 3.0, 1));
        assert!(!state.air_attack(20, 1, 10.0, true, false, true));
        assert!(state.ai_attack_available(20, 0, Attack::Bite));
        assert!(state.air_attack(110, 1, 10.0, true, false, true));
        assert_eq!(state.major_until, 250);
        assert_eq!(state.ai_cooldown[3], 510);
        state.end_attack(139);
        assert_eq!(state.cooldown[3], 539);
        assert!(!state.ai_attack_available(249, 2, Attack::SlashGrab));
        assert!(state.ai_attack_available(250, 2, Attack::SlashGrab));
        assert!(!state.ai_attack_available(538, 3, Attack::MagmaVolley));
        assert!(state.ai_attack_available(539, 3, Attack::MagmaVolley));
    }

    #[test]
    fn ai_fire_respects_medium_duration_and_committed_attack() {
        let mut ground = Abilities::default();
        assert!(ground.ground_fire(10, 3.0, 1));
        assert_eq!(ground.cadence, 20);
        for now in 11..70 {
            ground.update_ai_fire(now, 20.0, false, false, false);
        }
        assert_eq!(ground.ai_fire_started, Some(10));
        ground.update_ai_fire(70, 20.0, false, false, false);
        assert_eq!(ground.ai_fire_started, None);
        assert!(!ground.ground_fire(249, 3.0, 1));
        assert!(ground.ground_fire(250, 5.0, 2));
        for now in 251..430 {
            ground.update_ai_fire(now, 2.0, true, false, false);
        }
        assert_eq!(ground.ai_fire_started, Some(250));
        ground.update_ai_fire(430, 2.0, true, false, false);
        assert_eq!(ground.ai_fire_started, None);

        let mut air = Abilities::default();
        assert!(air.air_fire(10, 3.5, false));
        for now in 11..170 {
            air.update_ai_fire(now, 2.0, true, false, true);
        }
        assert_eq!(air.ai_fire_started, Some(10));
        assert!(air.air_attack(169, 1, 2.0, true, false, false));
        air.update_ai_fire(170, 2.0, true, false, true);
        assert_eq!(air.ai_fire_started, Some(10));
        air.update_ai_fire(171, 2.0, true, true, true);
        assert_eq!(air.ai_fire_started, None);

        let mut surface = Abilities::default();
        assert!(surface.air_fire(10, 3.5, false));
        let expiration = surface.fire_until;
        // The surface helper calls the overlay update only while repositioning.
        surface.update_ai_fire(80, 2.0, true, false, true);
        assert_eq!(surface.ai_fire_ticks, 1);
        surface.reset_fire_decision_age(100);
        assert_eq!(surface.fire_until, expiration);
        assert_eq!(surface.ai_fire_cooldown, 250);
        for now in 101..260 {
            surface.update_ai_fire(now, 2.0, true, false, true);
        }
        assert_eq!(surface.ai_fire_started, Some(100));
        surface.update_ai_fire(260, 2.0, true, false, true);
        assert_eq!(surface.ai_fire_started, None);
    }

    #[test]
    fn ground_goal_stop_preserves_primary_but_air_stop_ends_it() {
        let mut state = Abilities::default();
        assert!(state.ground_fire(10, 3.0, 1));
        assert!(state.air_attack(20, 1, 2.0, true, false, false));
        state.stop_ai_goal(25, false);
        assert_eq!(state.active(), Some(Attack::DoubleBite));
        assert_eq!(state.ai_fire_started, None);
        assert_eq!(state.fire_cooldown, 65);
        assert_eq!(state.recovery_until, 0);
        state.stop_ai_goal(26, true);
        assert!(!state.busy());
        assert_eq!(state.recovery_until, 36);
        assert_eq!(state.fire_cooldown, 65);

        let mut ridden = Abilities::default();
        assert!(ridden.start_rider(10, 1, Attack::Bite));
        ridden.stop_ai_goal(12, true);
        assert_eq!(ridden.active(), Some(Attack::Bite));
    }

    #[test]
    fn magma_volley_uses_release_mouth_offsets_and_downward_velocity() {
        let shots = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 0.0, 0.0, |_| 0.0);
        assert_eq!(shots.len(), 3);
        assert_eq!(shots[1].position, [0.0, 12.75, 6.875]);
        assert_eq!(shots[1].motion, [0.0, -0.15, 0.55]);
        assert!(shots[0].motion[0] > 0.0 && shots[2].motion[0] < 0.0);
        let downward = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 0.0, 30.0, |_| 0.0);
        assert!(downward.iter().all(|shot| shot.motion[1] < -0.4));
        let turned = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 90.0, 0.0, |_| 0.0);
        assert!((turned[1].position[0] + 5.0).abs() < 1e-9);
        assert!((turned[1].position[2] - 1.875).abs() < 1e-9);
    }

    #[test]
    fn fire_body_inflates_the_dragon_box_and_protects_a_wider_area() {
        let min = [8.75, 20.0, 28.75];
        let max = [11.25, 22.5, 31.25];
        assert_eq!(
            fire_aura_bounds(min, max, false),
            ([5.25, 17.5, 25.25], [14.75, 25.0, 34.75])
        );
        assert_eq!(
            fire_aura_bounds(min, max, true),
            ([3.75, 16.75, 23.75], [16.25, 25.75, 36.25])
        );
    }

    #[test]
    fn grab_locator_is_clamped_relative_to_the_dragon() {
        let origin = [10.0, 20.0, 30.0];
        assert_eq!(
            clamp_grab_bone(origin, [11.0, 22.0, 33.0]),
            [11.0, 22.0, 33.0]
        );
        assert_eq!(
            clamp_grab_bone(origin, [26.0, 20.0, 30.0]),
            [18.0, 20.0, 30.0]
        );
    }

    #[test]
    fn rider_cooldowns_begin_at_ability_end() {
        for (kind, duration, cooldown) in [
            (Attack::Bite, 12, 15u64),
            (Attack::DoubleBite, 20, 20),
            (Attack::SlashGrab, 40, 7),
            (Attack::MagmaVolley, 29, 400),
        ] {
            let mut state = Abilities::default();
            assert!(state.start_rider(10, 1, kind));
            assert!(state.rider_attack());
            assert!(!state.start_rider(11, 1, kind));
            state.end_attack(10 + duration);
            let ready = 10 + duration + cooldown.max(10);
            assert!(!state.start_rider(ready - 1, 1, kind));
            assert!(state.start_rider(ready, 1, kind));
        }
    }

    #[test]
    fn interrupted_attacks_start_intrinsic_cooldown_and_global_recovery_at_end() {
        let mut state = Abilities::default();
        state.start_ai_attack(10, 1, 2);
        state.end_attack(15);
        assert_eq!(state.cooldown[2], 22);
        assert_eq!(state.ai_cooldown[2], 150);
        assert!(!state.start_rider(24, 1, Attack::Bite));
        assert!(!state.start_fire(24, 1));
        assert!(state.start_rider(25, 1, Attack::SlashGrab));
        state.end_attack(30);
        assert_eq!(state.recovery_until, 40);
        assert!(!state.ai_attack_available(149, 2, Attack::SlashGrab));
        assert!(state.ai_attack_available(150, 2, Attack::SlashGrab));

        let mut late = Abilities::default();
        assert!(late.start_rider(10, 1, Attack::Bite));
        late.end_attack(30);
        assert!(!late.start_rider(44, 1, Attack::Bite));
        assert!(late.start_rider(45, 1, Attack::Bite));
    }

    #[test]
    fn prey_transition_preserves_double_bite_and_overlay_but_interrupts_non_bites() {
        let mut state = Abilities::default();
        assert!(state.ground_fire(10, 3.0, 1));
        assert!(state.air_attack(20, 1, 2.0, true, false, false));
        state.enforce_prey_bite(25);
        assert!(!state.ground_prey_bite(25, 2, 2.0));
        assert!(!state.air_attack(25, 2, 2.0, true, true, false));
        assert_eq!(state.active(), Some(Attack::DoubleBite));
        assert_eq!(state.ai_fire_started, Some(10));
        assert_eq!(state.ai_fire_cooldown, 250);

        let mut slash = Abilities::default();
        slash.start_ai_attack(10, 1, 2);
        slash.enforce_prey_bite(15);
        assert!(!slash.busy());
        assert_eq!(slash.cooldown[2], 22);
        assert_eq!(slash.recovery_until, 25);

        let mut volley = Abilities::default();
        assert!(volley.ground_fire(10, 3.0, 1));
        assert!(volley.air_attack(110, 1, 12.0, true, false, true));
        volley.enforce_prey_bite(115);
        assert!(!volley.busy());
        assert_eq!(volley.cooldown[3], 515);
        assert_eq!(volley.recovery_until, 125);
        assert_eq!(volley.ai_fire_started, Some(10));

        let mut overlay = Abilities::default();
        assert!(overlay.ground_fire(10, 3.0, 1));
        overlay.end_ai_fire(20);
        assert_eq!(overlay.recovery_until, 0);
        assert!(overlay.start_rider(20, 1, Attack::Bite));
        assert!(!overlay.start_fire(59, 1));
        assert!(overlay.start_fire(60, 1));

        let mut late = Abilities::default();
        assert!(late.ground_fire(10, 3.0, 1));
        late.end_ai_fire(240);
        assert!(!late.ground_fire(279, 3.0, 1));
        assert!(late.ground_fire(280, 3.0, 1));
    }

    #[test]
    fn decision_history_resets_without_erasing_attack_telemetry_or_cooldowns() {
        let mut state = Abilities::default();
        assert!(state.ground_prey_bite(10, 1, 2.0));
        state.end_attack(22);
        assert_eq!(state.decision_penalty(Attack::Bite), 26.0);
        assert!(state.air_attack(100, 1, 12.0, true, false, true));
        assert_eq!(state.last, Some(Attack::MagmaVolley));
        assert_eq!(state.decision_penalty(Attack::MagmaVolley), 0.0);
        assert_eq!(state.decision_penalty(Attack::Bite), 26.0);
        state.end_attack(129);
        assert!(state.start_rider(140, 1, Attack::DoubleBite));
        assert_eq!(state.decision_penalty(Attack::DoubleBite), 0.0);
        state.end_attack(160);
        state.remember_decision(Attack::DoubleBite);
        assert_eq!(state.decision_penalty(Attack::Bite), 10.0);
        let cooldowns = state.cooldown;
        let ai_cooldowns = state.ai_cooldown;
        state.reset_decision_history();
        assert_eq!(state.last, Some(Attack::DoubleBite));
        assert_eq!(state.decision_penalty(Attack::Bite), 0.0);
        assert_eq!(state.decision_penalty(Attack::DoubleBite), 0.0);
        assert_eq!(state.cooldown, cooldowns);
        assert_eq!(state.ai_cooldown, ai_cooldowns);
    }

    #[test]
    fn rider_fire_is_hold_with_cooldown_on_release() {
        let mut state = Abilities::default();
        assert!(state.start_fire(10, 1));
        assert_eq!(state.fire_until, 1011);
        assert!(!state.start_fire(11, 1));
        state.stop_fire(20);
        assert_eq!(state.fire_until, 0);
        assert!(!state.start_fire(59, 1));
        assert!(state.start_fire(60, 1));
    }

    #[test]
    fn range_selects_all_primary_attacks_with_cooldown() {
        let snapshot = |gap| CombatSnapshot {
            gap,
            facing: true,
            away_speed: 0.0,
            target_speed: 0.0,
            nearby_enemies: 1,
            health_ratio: 1.0,
        };
        for (gap, expected) in [
            (1.0, Attack::DoubleBite),
            (5.0, Attack::SlashGrab),
            (12.0, Attack::MagmaVolley),
        ] {
            let mut state = Abilities::default();
            assert!(state.choose(0, 1, snapshot(gap)));
            assert_eq!(state.last, Some(expected));
            assert!(!state.choose(0, 1, snapshot(gap)));
        }
        let mut state = Abilities::default();
        assert!(state.choose(0, 1, snapshot(1.0)));
        assert!(!state.choose(28, 1, snapshot(1.0)));
        state.end_attack(20);
        assert!(!state.choose(29, 1, snapshot(1.0)));
        assert!(state.choose(30, 1, snapshot(1.0)));
        assert_eq!(state.last, Some(Attack::Bite));
    }

    #[test]
    fn prey_bite_observes_intrinsic_cooldown_and_committed_attack() {
        let mut state = Abilities::default();
        assert!(!state.ground_prey_bite(0, 1, 4.51));
        assert!(state.ground_prey_bite(0, 1, 4.5));
        assert_eq!(state.last, Some(Attack::Bite));
        assert!(!state.ai_ready(20));
        state.end_attack(12);
        assert!(!state.ai_ready(21));
        assert!(state.ai_ready(22));
        assert!(!state.ground_prey_bite(26, 1, 4.5));
        assert!(state.ground_prey_bite(27, 1, 4.5));
        let mut air = Abilities::default();
        assert!(!air.air_attack(0, 1, 4.0, true, true, true));
        assert!(air.air_attack(0, 1, 4.0, true, true, false));
        assert_eq!(air.last, Some(Attack::Bite));
    }

    #[test]
    fn target_motion_and_group_change_attack_scores() {
        let mut snapshot = CombatSnapshot {
            gap: 4.5,
            facing: true,
            away_speed: 0.0,
            target_speed: 0.0,
            nearby_enemies: 1,
            health_ratio: 1.0,
        };
        assert!(snapshot.score(Attack::SlashGrab) > snapshot.score(Attack::DoubleBite));
        snapshot.away_speed = 0.4;
        assert!(snapshot.score(Attack::DoubleBite) > snapshot.score(Attack::SlashGrab));
        snapshot.gap = 12.0;
        let baseline = snapshot.score(Attack::MagmaVolley).unwrap();
        snapshot.nearby_enemies = 3;
        assert!((snapshot.score(Attack::MagmaVolley).unwrap() - baseline - 20.0).abs() < 1e-9);
    }
}
