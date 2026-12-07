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
            Self::Bite => (12, 20, 27),
            Self::DoubleBite => (20, 28, 80),
            Self::SlashGrab => (40, 40, 140),
            Self::MagmaVolley => (29, 55, 29 + magma_cooldown()),
        }
    }

    fn major_cooldown(self) -> u64 {
        match self {
            Self::SlashGrab => 90,
            Self::MagmaVolley => 140,
            Self::Bite | Self::DoubleBite => 0,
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
    magma_cooldown_ticks(crate::dragon_config::extra(
        "cindervane",
        "magma_volley_cooldown_seconds",
        20.0,
    ))
}

fn magma_cooldown_ticks(seconds: f64) -> u64 {
    (seconds * 20.0).round().clamp(0.0, f64::from(i32::MAX)) as u64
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
    cooldown: [u64; 4],
    cadence: u64,
    major_until: u64,
    fire_until: u64,
    fire_cooldown: u64,
    ai_fire_started: Option<u64>,
    rider_fire: Option<i32>,
    crash: FireCrash,
    dive_ring: DiveRing,
    shots: Vec<Shot>,
    pub last: Option<Attack>,
    previous: Option<Attack>,
}

struct Running {
    kind: Attack,
    target: i32,
    strike_target: Option<i32>,
    start: u64,
    held: bool,
    slash_hits: u8,
    rider: Option<i32>,
    first_hits: Vec<i32>,
}

#[derive(Default)]
struct DiveRing {
    previous: Option<[f64; 3]>,
    cooldown: u8,
}

#[derive(Default)]
struct FireCrash {
    height: Option<f64>,
}

impl FireCrash {
    fn tick(&mut self, active: bool, grounded: bool, y: f64) -> bool {
        if active && !grounded {
            self.height = Some(self.height.map_or(y, |h| h.max(y)));
        }
        if grounded {
            return self.height.take().is_some_and(|h| active && h - y >= 7.0);
        }
        false
    }
}

fn crash_probe(motion: [f64; 3], yaw: f32, pitch: f32, width: f64) -> Option<([f64; 3], f64)> {
    let speed = motion[0].hypot(motion[2]);
    let direction = if speed >= 0.01 {
        [motion[0] / speed, 0.0, motion[2] / speed]
    } else {
        let horizontal = f64::from(pitch).to_radians().cos();
        if horizontal.abs() < 0.01 {
            return None;
        }
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        [-sin, 0.0, cos]
    };
    Some((
        direction,
        (width * 0.75 + speed * 2.0 + 0.75).clamp(1.5, 4.0),
    ))
}

fn forward_crash(
    world: World<'_>,
    mob: Entity<'_>,
    view: moddedmc_api::entities::EntityView,
) -> Option<[f64; 3]> {
    let body = mob.body()?;
    let width = body.max[0] - body.min[0];
    let (direction, reach) = crash_probe(view.motion, view.yaw, view.pitch, width)?;
    let origin = add(
        view.position,
        [0.0, (body.max[1] - body.min[1]) * 0.55, 0.0],
    );
    let shift = direction.map(|v| v * reach);
    if let Some(t) = crate::combat_volitans::collider_entry(world, origin, shift) {
        return Some(add(origin, shift.map(|v| v * t)));
    }
    let min = add(add(body.min, shift), [-0.08; 3]);
    let max = add(add(body.max, shift), [0.08; 3]);
    // The host reports combined horizontal/vertical collision, so use the
    // forward box probe rather than treating a ceiling collision as a crash.
    (mob.collision_box_clear(add(view.position, shift), min, max) == Some(false))
        .then(|| add(view.position, direction.map(|v| v * (width * 0.5 + 0.75))))
}

#[test]
fn fire_body_crash_tracks_peak_and_checks_actual_probe_dimensions() {
    let mut crash = FireCrash::default();
    assert!(!crash.tick(true, false, 10.0));
    assert!(!crash.tick(true, false, 15.0));
    assert!(!crash.tick(false, false, 12.0));
    assert!(crash.tick(true, true, 8.0));
    assert!(!crash.tick(true, true, 0.0));
    let (direction, reach) = crash_probe([0.03, -2.0, 0.04], 0.0, 0.0, 2.0).unwrap();
    assert!((direction[0] - 0.6).abs() < 1.0e-10);
    assert!((direction[2] - 0.8).abs() < 1.0e-10);
    assert!((reach - 2.35).abs() < 1.0e-10);
    assert!(crash_probe([0.0; 3], 0.0, 90.0, 2.0).is_none());
}

impl DiveRing {
    fn tick(
        &mut self,
        position: [f64; 3],
        active: bool,
        fire_can_continue: bool,
    ) -> Option<[f64; 3]> {
        let movement = self
            .previous
            .replace(position)
            .map_or([0.0; 3], |p| offset(position, p));
        let length_sq = length_squared(movement);
        // Cindervane.java:1097-1102 rejects the ring in the same water
        // conditions that interrupt Fire Body.
        if !active || !fire_can_continue || movement[1] >= 0.0 || length_sq < 1.0e-4 {
            self.cooldown = 0;
            return None;
        }
        if self.cooldown > 0 {
            self.cooldown -= 1;
            return None;
        }
        self.cooldown = 3;
        Some(movement.map(|v| v / length_sq.sqrt()))
    }
}

#[test]
fn fire_body_dive_ring_tracks_actual_movement_and_resets_cooldown() {
    let mut ring = DiveRing::default();
    assert!(ring.tick([0.0, 10.0, 0.0], true, true).is_none());
    let direction = ring.tick([3.0, 6.0, 0.0], true, true).unwrap();
    assert!((direction[0] - 0.6).abs() < 1.0e-10);
    assert!((direction[1] + 0.8).abs() < 1.0e-10);
    for y in [5.0, 4.0, 3.0] {
        assert!(ring.tick([3.0, y, 0.0], true, true).is_none());
    }
    assert!(ring.tick([3.0, 2.0, 0.0], true, true).is_some());
    assert!(ring.tick([3.0, 2.0, 0.0], false, true).is_none());
    assert!(ring.tick([3.0, 1.0, 0.0], true, true).is_some());
}

#[test]
fn fire_body_dive_ring_rejects_water_contact_and_resets_cooldown() {
    let mut ring = DiveRing::default();
    assert!(ring.tick([0.0, 10.0, 0.0], true, true).is_none());
    assert!(ring.tick([0.0, 9.0, 0.0], true, true).is_some());
    let wet = fire_body_environment_allows(true, Some(true), || false);
    for y in [8.0, 7.0, 6.0, 5.0] {
        assert!(ring.tick([0.0, y, 0.0], true, wet).is_none());
    }
    assert!(ring.tick([0.0, 4.0, 0.0], true, true).is_some());
}

pub struct Shot {
    position: [f64; 3],
    motion: [f64; 3],
}

pub fn enemy(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(mobs), Some(view)) = (MOBS.get(), target.view()) else {
        return false;
    };
    eligible_target(
        target.id() == mob.id(),
        view.kind & ENTITY_LIVING != 0 && target.flags() & ENTITY_ALIVE != 0,
        mobs.game_mode(target),
        impact_ally(world, mob, target),
        mob.has_indirect_passenger(target.id()),
    )
}

fn eligible_target(
    same: bool,
    living: bool,
    mode: Option<i32>,
    ally: bool,
    passenger: bool,
) -> bool {
    !same && living && !matches!(mode, Some(1 | 3)) && !ally && !passenger
}

impl Abilities {
    pub fn debug_snapshot(&self, now: u64) -> serde_json::Value {
        let cooldowns: std::collections::BTreeMap<_, _> = ATTACKS
            .iter()
            .enumerate()
            .map(|(i, attack)| (attack.name(), self.cooldown[i].saturating_sub(now)))
            .collect();
        serde_json::json!({
            "ability":self.running.as_ref().map(|a| a.kind.name()),
            "age":self.running.as_ref().map(|a| now.saturating_sub(a.start)),
            "last":self.last.map(Attack::name), "previous":self.previous.map(Attack::name),
            "cooldowns":cooldowns,"cadence":self.cadence.saturating_sub(now),
            "fireCooldown":self.fire_cooldown.saturating_sub(now),"fire":now<self.fire_until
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
        self.fire_active_at(tick_count())
    }

    pub(crate) fn fire_active_at(&self, now: u64) -> bool {
        now < self.fire_until
    }

    pub fn fire_rider(&self) -> Option<i32> {
        self.rider_fire.filter(|_| self.fire_active())
    }

    pub fn suppress_fire(&mut self) {
        self.fire_until = 0;
        self.ai_fire_started = None;
        self.rider_fire = None;
        self.crash.height = None;
        self.fire_cooldown = self.fire_cooldown.max(tick_count() + 100);
    }

    pub fn choose(
        &mut self,
        now: u64,
        target: i32,
        snapshot: CombatSnapshot,
        grounded: bool,
    ) -> bool {
        if !snapshot.facing || now < self.cadence {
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
            if now < self.cooldown[i]
                || !configured_enabled(kind)
                || (kind == Attack::SlashGrab && !grounded)
                || (kind.major_cooldown() != 0 && now < self.major_until)
            {
                return None;
            }
            let penalty = if self.last == Some(kind) {
                26.0
            } else if self.previous == Some(kind) {
                10.0
            } else {
                0.0
            };
            let score = snapshot.score(kind)? - penalty
                + (crate::ai::random(10_000) as f64 / 10_000.0 - 0.5) * 4.0;
            Some((i, score))
        })
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i);
        let Some(i) = index else { return false };
        let kind = ATTACKS[i];
        let (_, cadence, cooldown) = kind.timers();
        self.running = Some(Running {
            kind,
            target,
            strike_target: None,
            start: now,
            held: false,
            slash_hits: 0,
            rider: None,
            first_hits: Vec::new(),
        });
        self.cadence = now + cadence;
        self.cooldown[i] = now + cooldown;
        self.major_until = self.major_until.max(now + kind.major_cooldown());
        self.previous = self.last;
        self.last = Some(kind);
        true
    }

    fn start_ai_fire(&mut self, now: u64) -> bool {
        if self.rider_fire.is_some()
            || now < self.fire_until
            || self.busy()
            || now < self.cadence
            || now < self.major_until
            || now < self.fire_cooldown
            || !crate::dragon_config::enabled("cindervane", "fire_body")
        {
            return false;
        }
        self.ai_fire_started = Some(now);
        self.fire_until = now + 1001;
        self.fire_cooldown = now + 240;
        self.major_until = now + 100;
        self.cadence = now + 10;
        true
    }

    pub(crate) fn end_ai_fire(&mut self) {
        if self.ai_fire_started.take().is_some() {
            self.fire_until = 0;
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
        if let Some(start) = self.ai_fire_started {
            let age = now.saturating_sub(start);
            let max_age = if airborne { 160 } else { 180 };
            if wet || !self.busy() && (age >= max_age || age >= 60 && (gap > 11.0 || !visible)) {
                self.end_ai_fire();
            }
        }
    }

    pub(crate) fn ground_fire(&mut self, now: u64, gap: f64, nearby_enemies: usize) -> bool {
        (gap <= 3.25 || (nearby_enemies >= 2 && gap <= 6.5)) && self.start_ai_fire(now)
    }

    pub(crate) fn air_fire(&mut self, now: u64, gap: f64, visible: bool, wet: bool) -> bool {
        self.update_ai_fire(now, gap, visible, wet, true);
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
        if self.busy() || now < self.cadence || !facing {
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
        let Some((kind, index, _)) = choices
            .into_iter()
            .filter_map(|(kind, score)| {
                let index = ATTACKS.iter().position(|&a| a == kind)?;
                if score <= 0.0
                    || now < self.cooldown[index]
                    || !configured_enabled(kind)
                    || (kind.major_cooldown() != 0 && now < self.major_until)
                {
                    return None;
                }
                let penalty = if self.last == Some(kind) {
                    26.0
                } else if self.previous == Some(kind) {
                    10.0
                } else {
                    0.0
                };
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
        let (_, cadence, cooldown) = kind.timers();
        self.running = Some(Running {
            kind,
            target,
            strike_target: None,
            start: now,
            held: false,
            slash_hits: 0,
            rider: None,
            first_hits: Vec::new(),
        });
        self.cadence = now + cadence;
        self.cooldown[index] = now + cooldown;
        self.major_until = self.major_until.max(now + kind.major_cooldown());
        self.previous = self.last;
        self.last = Some(kind);
        true
    }

    pub fn cancel(&mut self, _world: World<'_>, _mob: Entity<'_>) {
        self.force_end(tick_count());
    }

    fn force_end(&mut self, now: u64) {
        self.running = None;
        self.stop_fire(now);
        self.end_ai_fire();
        self.fire_until = 0;
        self.crash.height = None;
    }

    /// The release starts its cooldown when the ability ends.
    pub fn start_rider(&mut self, now: u64, rider: i32, kind: Attack) -> bool {
        let index = ATTACKS.iter().position(|&a| a == kind).unwrap();
        if self.busy() || now < self.cooldown[index] || !configured_enabled(kind) {
            return false;
        }
        let (duration, cooldown) = rider_timers(kind);
        self.cooldown[index] = now + duration + cooldown;
        self.running = Some(Running {
            kind,
            target: -1,
            strike_target: None,
            start: now,
            held: false,
            slash_hits: 0,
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
        self.expire_rider_fire(now);
        if now < self.fire_until
            || now < self.fire_cooldown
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
        }
    }

    fn expire_rider_fire(&mut self, now: u64) {
        if self.rider_fire.is_some() && now >= self.fire_until {
            self.stop_fire(self.fire_until);
        }
    }

    pub fn rider_tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        rider: Option<i32>,
        aerial: bool,
    ) {
        let now = tick_count();
        let fire_active = self.fire_active_at(now);
        let fire_can_continue = !fire_active || fire_body_can_continue(world, mob);
        if let Some(view) = mob.view() {
            let active = fire_active
                && !view.on_ground
                && rider.is_some()
                && crate::rider_flight::diving(mob.id(), now);
            if let Some(direction) = self
                .dive_ring
                .tick(view.position, active, fire_can_continue)
            {
                crate::particles::dive_sonic_ring(world, mob, view, direction);
            }
        }
        if self.rider_attack() {
            if self.running.as_ref().and_then(|a| a.rider) == rider {
                self.tick_attack(world, mob);
            } else {
                self.running = None;
            }
        }
        if self.fire_active_at(now) && !fire_body_can_continue(world, mob) {
            self.stop_fire(now);
            self.end_ai_fire();
            return;
        }
        self.expire_rider_fire(now);
        if let Some(owner) = self.rider_fire {
            if rider != Some(owner) {
                self.stop_fire(now);
            } else {
                fire_aura(world, mob);
            }
        }
        let Some(view) = mob.view() else { return };
        let active = self.fire_active_at(now);
        if let (Some(rider), Some(entities), Some(effects)) = (
            self.fire_protected_rider(now, rider),
            ENTITIES.get(),
            EFFECTS.get(),
        ) {
            entities.with_entity(world, rider, |target| {
                effects.add_effect_with_flags(
                    target,
                    "minecraft:fire_resistance",
                    10,
                    0,
                    true,
                    false,
                    false,
                );
            });
        }
        let landed = self.crash.tick(active, view.on_ground, view.position[1]);
        let impact = if active && aerial && !view.on_ground {
            forward_crash(world, mob, view)
        } else {
            None
        };
        if let Some(impact) = impact.or_else(|| landed.then_some(view.position)) {
            fire_crash(world, mob, impact);
            self.crash.height = None;
            self.stop_fire(now);
            self.end_ai_fire();
            self.running = None;
        }
    }

    fn fire_protected_rider(&self, now: u64, rider: Option<i32>) -> Option<i32> {
        rider.filter(|_| self.fire_active_at(now))
    }

    pub fn tick_attack(&mut self, world: World<'_>, mob: Entity<'_>) {
        let Some(action) = self.running.as_mut() else {
            return;
        };
        let age = tick_count().saturating_sub(action.start);
        if action.kind == Attack::SlashGrab {
            tick_slash(world, mob, action, age);
            if age >= 40 {
                self.running = None;
            }
            return;
        }
        if action.rider.is_some() {
            match (action.kind, age) {
                (Attack::Bite, 5) => {
                    rider_bite(
                        world,
                        mob,
                        configured_damage("bite", 12.0),
                        &mut action.first_hits,
                        false,
                    );
                }
                (Attack::DoubleBite, 4 | 11) => rider_bite(
                    world,
                    mob,
                    configured_damage("double_bite", 15.0),
                    &mut action.first_hits,
                    age == 11,
                ),
                (Attack::MagmaVolley, 3 | 13 | 23) => {
                    self.shots.extend(volley(mob));
                    mob.broadcast_event(78);
                    crate::audio::volley(world, mob);
                }
                _ => {}
            }
            if age >= rider_timers(action.kind).0 {
                self.running = None;
            }
            return;
        }
        match (action.kind, age) {
            (Attack::Bite, 5) => ai_bite(
                world,
                mob,
                configured_damage("bite", 12.0),
                &mut action.first_hits,
                false,
            ),
            (Attack::DoubleBite, 4 | 11) => ai_bite(
                world,
                mob,
                configured_damage("double_bite", 15.0),
                &mut action.first_hits,
                age == 11,
            ),
            (Attack::MagmaVolley, 3 | 13 | 23) => {
                mob.broadcast_event(78);
                let shots = volley(mob);
                if !shots.is_empty() {
                    crate::audio::volley(world, mob);
                    self.shots.extend(shots);
                }
            }
            _ => {}
        }
        if age >= action.kind.timers().0 {
            self.running = None;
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
    if !grounded_for_action(world, mob, crate::combat::cindervane_combat_air(mob)) {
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

/// DragonMovementCapable.isGroundedForAction: ground locomotion and a shallow
/// support probe permit grounded actions even just above a collision shape.
pub(crate) fn grounded_for_action(world: World<'_>, mob: Entity<'_>, combat_air: bool) -> bool {
    let Some(view) = mob.view() else { return false };
    if combat_air
        || crate::flight::active(mob.id())
        || crate::rider_flight::airborne(mob.id(), tick_count())
        || !fire_body_can_continue(world, mob)
        || mob.water_contact().is_some_and(|(_, _, lava)| lava)
        || world
            .fluid_id(crate::flight::cell(view.position))
            .is_some_and(|f| f.ends_with("lava"))
    {
        return false;
    }
    if view.on_ground {
        return true;
    }
    let Some(body) = mob.body() else { return false };
    let (min, max) = support_probe(body.min, body.max);
    let from = crate::flight::cell(min);
    let to = crate::flight::cell(max);
    (from.x..=to.x).any(|x| {
        (from.y..=to.y).any(|y| {
            (from.z..=to.z).any(|z| {
                world
                    .collision_shape(moddedmc_api::Pos { x, y, z })
                    .is_some_and(|shapes| {
                        let block = [f64::from(x), f64::from(y), f64::from(z)];
                        shapes.into_iter().any(|shape| {
                            let lo = add(block, shape.min);
                            let hi = add(block, shape.max);
                            (0..3).all(|axis| lo[axis] < max[axis] && hi[axis] > min[axis])
                        })
                    })
            })
        })
    })
}

fn support_probe(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let inset = ((max[0] - min[0]) * 0.08).clamp(0.05, 0.5);
    (
        add(min, [inset, -0.35, inset]),
        [max[0] - inset, min[1] + 0.05, max[2] - inset],
    )
}

pub(crate) fn fire_body_can_continue(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(view) = mob.view() else { return false };
    fire_body_environment_allows(
        mob.flags() & ENTITY_ALIVE != 0,
        mob.water_contact().map(|(water, _, _)| water),
        || {
            mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
                || world
                    .fluid_id(crate::flight::cell(view.position))
                    .is_some_and(|f| f.ends_with("water"))
        },
    )
}

fn fire_body_environment_allows(
    alive: bool,
    touching_water: Option<bool>,
    fallback_water: impl FnOnce() -> bool,
) -> bool {
    alive && !touching_water.unwrap_or_else(fallback_water)
}

fn rider_timers(kind: Attack) -> (u64, u64) {
    match kind {
        Attack::Bite => (12, 15),
        Attack::DoubleBite => (20, 20),
        Attack::SlashGrab => (40, 7),
        Attack::MagmaVolley => (29, magma_cooldown()),
    }
}

type BiteSweep = ([f64; 3], [f64; 3], [f64; 3]);

fn bite_sweep(
    position: [f64; 3],
    body_yaw: f32,
    width: f64,
    height: f64,
    flying: bool,
) -> BiteSweep {
    let (sin, cos) = f64::from(body_yaw).to_radians().sin_cos();
    let range = if flying { 4.6 } else { 4.0 };
    let forward = 5.0 + width * 0.35;
    let origin = add(position, [-sin * forward, height * 0.52, cos * forward]);
    let end = add(origin, [-sin * range, 0.0, cos * range]);
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - range);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + range);
    (origin, min, max)
}

fn bite_push(yaw: f32, pitch: f32, flying: bool) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let horizontal = f64::from(pitch).to_radians().cos() * 0.3;
    [
        -sin * horizontal,
        if flying { 0.15 } else { 0.05 },
        cos * horizontal,
    ]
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
    // Java pushes even if the damage was rejected by hurt immunity.
    if let Some(at) = target.view() {
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: add(at.motion, bite_push(view.yaw, view.pitch, !view.on_ground)),
            ..EntityChange::default()
        });
    }
}

fn bite_bounds(mob: Entity<'_>) -> Option<BiteSweep> {
    let (view, body) = (mob.view()?, mob.body()?);
    Some(bite_sweep(
        view.position,
        view.body_yaw,
        body.max[0] - body.min[0],
        body.max[1] - body.min[1],
        !view.on_ground,
    ))
}

fn rider_bite(
    world: World<'_>,
    mob: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    let (Some(entities), Some((origin, min, max))) = (ENTITIES.get(), bite_bounds(mob)) else {
        return;
    };
    crate::debug::ability_box(world, mob, min, max, 0xFF5533);
    let mut targets: Vec<_> = entities
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    let body = target.body()?;
                    (enemy(world, mob, target) && target.is_attackable() != Some(false)).then(
                        || {
                            let nearest =
                                std::array::from_fn(|i| origin[i].clamp(body.min[i], body.max[i]));
                            (id, length_squared(offset(origin, nearest)))
                        },
                    )
                })
                .flatten()
        })
        .collect();
    targets.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (id, _) in targets {
        entities.with_entity(world, id, |target| {
            bite_hit(world, mob, target, damage, first_hits, repeat);
        });
    }
}

fn slash_point(
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
    side: f64,
    forward: f64,
    up: f64,
) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    add(
        position,
        [
            -sin * cp * forward - cos * side,
            up - sp * forward,
            cos * cp * forward - sin * side,
        ],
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
                    (slash_eligible(world, mob, target)
                        && mobs.passengers(target).is_empty()
                        && !crate::spawns::DRAGONS
                            .contains(&mobs.kind(target).unwrap_or_else(|| target.type_id()))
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
        .is_none_or(|id| !strike_alive(world, id))
    {
        action.strike_target = strike_candidate(world, mob);
    }
    if action.held && !strike_alive(world, action.target) {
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
    if age >= hit && action.slash_hits & 1 == 0 {
        rider_slash(
            world,
            mob,
            primary,
            configured_damage("slash_grab_hit1", 5.0),
        );
        action.slash_hits |= 1;
    }
    if age >= dismount && action.slash_hits & 2 == 0 {
        let damage = configured_damage("slash_grab_hit2", 7.0);
        slash_primary(world, mob, primary, damage);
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
        action.strike_target = None;
        slash(world, mob, primary, damage);
        action.slash_hits |= 2;
    }
}

fn rider_slash(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    slash_primary(world, mob, primary, damage);
    slash(world, mob, primary, damage);
}

fn slash_primary(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, primary, |target| {
            target.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                damage * crate::hunger::melee_multiplier(mob),
            );
        });
    }
}

fn volley(mob: Entity<'_>) -> Vec<Shot> {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return Vec::new();
    };
    let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
    volley_shots(
        center,
        body.max[0] - body.min[0],
        view.yaw,
        view.head_yaw,
        view.pitch,
        |range| (crate::ai::random(1 << 24) as f64 / f64::from(1 << 24) - 0.5) * range,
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
    let center = add(view.position, [0.0, (body.max[1] - body.min[1]) * 0.5, 0.0]);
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
            if let Some(at) = target.view()
                && let Some(push) = fire_aura_push(offset(at.position, center))
            {
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: add(at.motion, push),
                    ..EntityChange::default()
                });
            }
        });
    }
    terrain::aura(world, center);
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

fn fire_aura_push(delta: [f64; 3]) -> Option<[f64; 3]> {
    let squared = length_squared(delta);
    (squared > 1e-4).then(|| {
        let length = squared.sqrt();
        [delta[0] / length * 0.15, 0.05, delta[2] / length * 0.15]
    })
}

fn fire_aura_bounds(min: [f64; 3], max: [f64; 3], allies: bool) -> ([f64; 3], [f64; 3]) {
    let inflation = if allies {
        [5.0, 3.25, 5.0]
    } else {
        [3.5, 2.5, 3.5]
    };
    (offset(min, inflation), add(max, inflation))
}

/// DragonEntity.isAlly protects village defenders from targeting and impacts.
pub(crate) fn impact_ally(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    crate::allies::is_ally(world, mob, target)
        || village_defender(target.type_id())
        || MOBS.get().is_some_and(|mobs| mobs.allied(mob, target))
}

pub(crate) fn village_defender(kind: &str) -> bool {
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

#[test]
fn melee_targeting_excludes_defenders_and_invalid_targets() {
    for kind in [
        "minecraft:iron_golem",
        "minecraft:villager",
        "minecraft:wandering_trader",
    ] {
        assert!(!eligible_target(
            false,
            true,
            None,
            village_defender(kind),
            false
        ));
    }
    assert!(eligible_target(
        false,
        true,
        None,
        village_defender("minecraft:pillager"),
        false
    ));
    assert!(!eligible_target(false, true, Some(1), false, false));
    assert!(!eligible_target(false, true, Some(3), false, false));
    assert!(!eligible_target(false, false, None, false, false));
    assert!(!eligible_target(true, true, None, false, false));
    assert!(!eligible_target(false, true, None, false, true));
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
    terrain::crash_imprint(world, mob, pos);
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
    crate::vfx::cindervane_crash(world, pos, mob.id());
    terrain::crash_ignite(world, pos);
}

fn ai_bite(
    world: World<'_>,
    mob: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    if let Some((_, min, max)) = bite_bounds(mob) {
        crate::debug::ability_box(world, mob, min, max, 0xFF5533);
    }
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    // Both bites reselect the current AI target at the hit frame. The release
    // deliberately accepts a living non-ally even if it moved out of melee range.
    let Some(id) = ai.target(mob) else { return };
    entities.with_entity(world, id, |target| {
        if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
            && target.flags() & ENTITY_ALIVE != 0
            && !crate::allies::is_ally(world, mob, target)
        {
            bite_hit(world, mob, target, damage, first_hits, repeat);
        }
    });
}

fn strike_alive(world: World<'_>, id: i32) -> bool {
    ENTITIES.get().is_some_and(|entities| {
        entities.with_entity(world, id, |target| {
            target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                && target.flags() & ENTITY_ALIVE != 0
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
                    slash_eligible(world, mob, target)
                        .then_some((id, length_squared(offset(at.position, center))))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn slash(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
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
            if !slash_eligible(world, mob, target) {
                return;
            }
            target.hurt_by(
                mob.id(),
                "minecraft:mob_attack",
                damage * crate::hunger::melee_multiplier(mob),
            );
        });
    }
}

fn slash_eligible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    enemy(world, mob, target)
        && !impact_ally(world, mob, target)
        && target.is_attackable() == Some(true)
        && target.vehicle().is_none()
}

pub fn effects(world: World<'_>, mob: Entity<'_>, shots: &mut Vec<Shot>, fire: bool) {
    if fire && fire_body_can_continue(world, mob) {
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
    fn fire_body_ends_on_death_or_water_contact_but_not_lava() {
        assert!(fire_body_environment_allows(true, Some(false), || false));
        assert!(!fire_body_environment_allows(true, Some(true), || false));
        assert!(!fire_body_environment_allows(true, None, || true));
        assert!(!fire_body_environment_allows(false, Some(false), || false));
    }

    #[test]
    fn fire_body_prefers_native_contact_to_water_cell_fallback() {
        assert!(fire_body_environment_allows(true, Some(false), || true));
        assert!(!fire_body_environment_allows(true, Some(true), || false));
        assert!(fire_body_environment_allows(true, None, || false));
    }

    #[test]
    fn fire_body_push_normalizes_three_axes_and_ignores_coincident_targets() {
        assert!(fire_aura_push([0.001, 0.0, 0.0]).is_none());
        let push = fire_aura_push([3.0, 4.0, 0.0]).unwrap();
        for (actual, expected) in push.into_iter().zip([0.09, 0.05, 0.0]) {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn slash_search_and_fallback_follow_the_full_look_vector() {
        let origin = [10.0, 20.0, 30.0];
        let point = slash_point(origin, 90.0, 30.0, 1.6, 5.25, 1.15);
        let expected = [10.0 - 5.25 * 3.0_f64.sqrt() / 2.0, 18.525, 28.4];
        for (actual, expected) in point.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let fallback = slash_point(origin, 0.0, -30.0, 1.2, 1.0, 1.0);
        for (actual, expected) in fallback
            .into_iter()
            .zip([8.8, 21.5, 30.0 + 3.0_f64.sqrt() / 2.0])
        {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn fire_body_protects_the_controlling_rider_while_active() {
        let mut abilities = Abilities::default();
        assert_eq!(abilities.fire_protected_rider(10, Some(7)), None);
        assert!(abilities.ground_fire(10, 3.0, 1));
        assert_eq!(abilities.fire_protected_rider(10, Some(7)), Some(7));
        assert_eq!(abilities.fire_protected_rider(10, None), None);
        abilities.end_ai_fire();
        assert_eq!(abilities.fire_protected_rider(11, Some(7)), None);
    }

    #[test]
    fn ai_fire_respects_medium_duration_and_committed_attack() {
        let mut ground = Abilities::default();
        assert!(ground.ground_fire(10, 3.0, 1));
        assert_eq!(ground.cadence, 20);
        ground.update_ai_fire(69, 20.0, false, false, false);
        assert_eq!(ground.ai_fire_started, Some(10));
        ground.update_ai_fire(70, 20.0, false, false, false);
        assert_eq!(ground.ai_fire_started, None);
        assert!(!ground.ground_fire(249, 3.0, 1));
        assert!(ground.ground_fire(250, 5.0, 2));
        ground.update_ai_fire(429, 2.0, true, false, false);
        assert_eq!(ground.ai_fire_started, Some(250));
        ground.update_ai_fire(430, 2.0, true, false, false);
        assert_eq!(ground.ai_fire_started, None);

        let mut air = Abilities::default();
        assert!(air.air_fire(10, 3.5, true, false));
        air.update_ai_fire(169, 2.0, true, false, true);
        assert_eq!(air.ai_fire_started, Some(10));
        assert!(air.air_attack(169, 1, 2.0, true, false, false));
        air.update_ai_fire(170, 2.0, true, false, true);
        assert_eq!(air.ai_fire_started, Some(10));
        air.update_ai_fire(171, 2.0, true, true, true);
        assert_eq!(air.ai_fire_started, None);
    }

    #[test]
    fn bite_sweep_uses_actual_body_dimensions_and_air_range() {
        let (origin, min, max) = bite_sweep([0.0, 10.0, 0.0], 0.0, 1.0, 2.0, true);
        for (actual, expected) in [
            (origin, [0.0, 11.04, 5.35]),
            (min, [-4.6, 6.44, 0.75]),
            (max, [4.6, 15.64, 14.55]),
        ] {
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn bite_knockback_uses_look_pitch_and_airborne_vertical_push() {
        let push = bite_push(90.0, 60.0, true);
        assert!((push[0] + 0.15).abs() < 1e-9);
        assert!((push[1] - 0.15).abs() < 1e-9);
        assert!(push[2].abs() < 1e-9);
        let ground = bite_push(0.0, 0.0, false);
        assert!((ground[1] - 0.05).abs() < 1e-9);
        assert!((ground[2] - 0.3).abs() < 1e-9);
    }

    #[test]
    fn magma_volley_uses_release_mouth_offsets_and_downward_velocity() {
        let shots = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 0.0, 0.0, |_| 0.0);
        assert_eq!(shots.len(), 3);
        for (actual, expected) in [
            (shots[1].position, [0.0, 12.75, 6.875]),
            (shots[1].motion, [0.0, -0.15, 0.55]),
        ] {
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-9);
            }
        }
        assert!(shots[0].motion[0] > 0.0 && shots[2].motion[0] < 0.0);
        let downward = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 0.0, 30.0, |_| 0.0);
        assert!(downward.iter().all(|shot| shot.motion[1] < -0.4));
        let turned = volley_shots([0.0, 11.25, 0.0], 2.5, 0.0, 90.0, 0.0, |_| 0.0);
        assert!((turned[1].position[0] + 5.0).abs() < 1e-9);
        assert!((turned[1].position[2] - 1.875).abs() < 1e-9);
    }

    #[test]
    fn magma_volley_applies_independent_yaw_and_pitch_jitter_to_every_shot() {
        let mut offsets = [1.0, 2.0, -1.0, -2.0, 0.0, 0.0].into_iter();
        let shots = volley_shots([0.0; 3], 0.0, 0.0, 90.0, 0.0, |_| offsets.next().unwrap());
        assert!(offsets.next().is_none());
        assert!(shots[0].motion[1] < -0.15);
        assert!(shots[1].motion[1] > -0.15);
        assert!((shots[2].motion[1] + 0.15).abs() < 1e-9);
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
    fn ai_attacks_allow_the_full_recovery_and_ability_cooldown() {
        assert_eq!(Attack::Bite.timers(), (12, 20, 27));
        assert_eq!(Attack::DoubleBite.timers(), (20, 28, 80));
        assert_eq!(Attack::MagmaVolley.timers(), (29, 55, 429));
        assert_eq!(magma_cooldown_ticks(1.03), 21);
        assert_eq!(magma_cooldown_ticks(-1.0), 0);
        assert_eq!(magma_cooldown_ticks(f64::MAX), i32::MAX as u64);
    }

    #[test]
    fn major_ai_attacks_share_cooldown_but_bites_do_not() {
        let mut state = Abilities::default();
        assert!(state.ground_fire(10, 3.0, 1));
        assert!(!state.air_attack(109, 1, 12.0, true, false, true));
        assert!(state.air_attack(110, 1, 12.0, true, false, true));
        state.running = None;
        assert!(!state.ground_fire(249, 3.0, 1));
        state.end_ai_fire();
        assert!(state.ground_fire(250, 3.0, 1));
        assert!(state.air_attack(260, 1, 2.0, true, false, false));
    }

    #[test]
    fn rider_cooldowns_begin_at_ability_end() {
        for (kind, duration, cooldown) in [
            (Attack::Bite, 12, 15),
            (Attack::DoubleBite, 20, 20),
            (Attack::SlashGrab, 40, 7),
            (Attack::MagmaVolley, 29, 400),
        ] {
            let mut state = Abilities::default();
            assert!(state.start_rider(10, 1, kind));
            assert!(state.rider_attack());
            assert!(!state.start_rider(11, 1, kind));
            state.running = None;
            assert!(!state.start_rider(10 + duration + cooldown - 1, 1, kind));
            assert!(state.start_rider(10 + duration + cooldown, 1, kind));
        }
    }

    #[test]
    fn force_end_disarms_fire_body_crash_and_stops_breathing_fire() {
        let mut state = Abilities::default();
        assert!(state.start_fire(10, 1));
        assert!(!state.crash.tick(true, false, 20.0));
        assert!(state.start_rider(10, 1, Attack::Bite));
        state.force_end(11);
        assert!(!state.fire_active_at(11));
        assert!(!state.busy());
        assert_eq!(state.rider_fire, None);
        assert!(!state.crash.tick(true, true, 0.0));
        assert!(!state.start_fire(50, 1));
        assert!(state.start_fire(51, 1));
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
    fn rider_fire_expiry_enforces_cooldown_before_the_next_tick() {
        let mut state = Abilities::default();
        assert!(state.start_fire(10, 1));
        assert!(!state.start_fire(1010, 1));
        assert!(!state.start_fire(1011, 1));
        assert_eq!(state.rider_fire, None);
        assert!(!state.start_fire(1050, 1));
        assert!(state.start_fire(1051, 1));

        let mut delayed = Abilities::default();
        assert!(delayed.start_fire(10, 1));
        assert!(delayed.start_fire(1051, 1));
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
            assert!(state.choose(0, 1, snapshot(gap), true));
            assert_eq!(state.last, Some(expected));
            assert!(!state.choose(0, 1, snapshot(gap), true));
        }
        let mut state = Abilities::default();
        assert!(state.choose(0, 1, snapshot(1.0), true));
        assert!(state.choose(28, 1, snapshot(1.0), true));
        assert_eq!(state.last, Some(Attack::Bite));
        let mut airborne = Abilities::default();
        airborne.choose(0, 1, snapshot(5.0), false);
        assert_ne!(airborne.last, Some(Attack::SlashGrab));
    }

    #[test]
    fn grounded_action_support_probe_is_inset_and_shallow() {
        let (min, max) = support_probe([0.0, 10.0, 0.0], [2.5, 12.75, 2.5]);
        for (actual, expected) in min
            .into_iter()
            .chain(max)
            .zip([0.2, 9.65, 0.2, 2.3, 10.05, 2.3])
        {
            assert!((actual - expected).abs() < 1e-9);
        }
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
