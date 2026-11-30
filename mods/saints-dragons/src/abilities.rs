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
            Self::Bite => (12, 20, 24),
            Self::DoubleBite => (16, 28, 80),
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
    cooldown: [u64; 4],
    cadence: u64,
    fire_until: u64,
    fire_cooldown: u64,
    rider_fire: Option<i32>,
    crash_height: Option<f64>,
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
        tick_count() < self.fire_until
    }

    pub fn fire_rider(&self) -> Option<i32> {
        self.rider_fire.filter(|_| self.fire_active())
    }

    pub fn suppress_fire(&mut self) {
        self.fire_until = 0;
        self.rider_fire = None;
        self.crash_height = None;
        self.fire_cooldown = self.fire_cooldown.max(tick_count() + 100);
    }

    pub fn choose(&mut self, now: u64, target: i32, snapshot: CombatSnapshot) -> bool {
        if (snapshot.gap <= 3.25 || (snapshot.nearby_enemies >= 2 && snapshot.gap <= 6.5))
            && now >= self.fire_cooldown
            && crate::dragon_config::enabled("cindervane", "fire_body")
        {
            self.fire_until = now + 100;
            self.fire_cooldown = now + 240;
        }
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
            if now < self.cooldown[i] || !configured_enabled(kind) {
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
        self.previous = self.last;
        self.last = Some(kind);
        true
    }

    pub(crate) fn air_fire(&mut self, now: u64, gap: f64, visible: bool, wet: bool) -> bool {
        if self.rider_fire.is_some() {
            return false;
        }
        if self.fire_active() {
            let age = 160 - self.fire_until.saturating_sub(now).min(160);
            if wet || (!self.busy() && age >= 60 && (gap > 11.0 || !visible)) {
                self.fire_until = 0;
            }
            return false;
        }
        if wet
            || gap > 3.5
            || self.busy()
            || now < self.cadence
            || now < self.fire_cooldown
            || !crate::dragon_config::enabled("cindervane", "fire_body")
        {
            return false;
        }
        self.fire_until = now + 160;
        self.fire_cooldown = now + 240;
        self.cadence = now + 10;
        true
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
                if score <= 0.0 || now < self.cooldown[index] || !configured_enabled(kind) {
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
        self.previous = self.last;
        self.last = Some(kind);
        true
    }

    pub fn cancel(&mut self, _world: World<'_>, _mob: Entity<'_>) {
        self.running = None;
        if self.rider_fire.is_none() {
            self.fire_until = 0;
        }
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
            self.crash_height = None;
        }
    }

    pub fn rider_tick(&mut self, world: World<'_>, mob: Entity<'_>, rider: Option<i32>) {
        let now = tick_count();
        if self.rider_attack() {
            if self.running.as_ref().and_then(|a| a.rider) == rider {
                self.tick_attack(world, mob);
            } else {
                self.running = None;
            }
        }
        if let Some(owner) = self.rider_fire {
            let Some(view) = mob.view() else { return };
            if rider != Some(owner)
                || now >= self.fire_until
                || world
                    .fluid_id(crate::flight::cell(view.position))
                    .is_some_and(|f| f.ends_with("water"))
            {
                self.stop_fire(now);
                return;
            }
            rider_fire_aura(world, mob);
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
                self.running = None;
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
                self.running = None;
            }
        }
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
        if let Some(rider) = action.rider {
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
                    self.shots.extend(rider_volley(world, mob, rider));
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
            (Attack::Bite, 5) => melee(
                world,
                mob,
                action.target,
                configured_damage("bite", 12.0),
                4.5,
                false,
            ),
            (Attack::DoubleBite, 4 | 11) => melee(
                world,
                mob,
                action.target,
                configured_damage("double_bite", 15.0),
                4.75,
                age == 11,
            ),
            (Attack::MagmaVolley, 3 | 13 | 23) => {
                let shots = volley(world, mob, action.target);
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

fn rider_bite(
    world: World<'_>,
    mob: Entity<'_>,
    damage: f32,
    first_hits: &mut Vec<i32>,
    repeat: bool,
) {
    let (Some(entities), Some(ai), Some(mobs), Some(view)) =
        (ENTITIES.get(), MOB_AI.get(), MOBS.get(), mob.view())
    else {
        return;
    };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let range = if view.on_ground { 4.0 } else { 4.6 };
    // CindervaneBiteAbility.selectTargets: body-forward swept box, using the released width.
    let origin = add(view.position, [-sin * 5.875, 1.3, cos * 5.875]);
    let end = add(origin, [-sin * range, 0.0, cos * range]);
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - range);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + range);
    crate::debug::ability_box(world, mob, min, max, 0xFF5533);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if !enemy(world, mob, target) {
                return;
            }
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
            if let Some(at) = target.view() {
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: add(
                        at.motion,
                        [
                            -sin * 0.3,
                            if view.on_ground { 0.05 } else { 0.15 },
                            cos * 0.3,
                        ],
                    ),
                    ..EntityChange::default()
                });
            }
        });
    }
}

fn rider_grab_candidate(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (entities, mobs, view) = (ENTITIES.get()?, MOBS.get()?, mob.view()?);
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let center = add(
        view.position,
        [-sin * 5.25 - cos * 1.6, 1.15, cos * 5.25 - sin * 1.6],
    );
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
                    (enemy(world, mob, target)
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
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    // Java holdGrabbedTarget uses the controlling owner's animated locator, with this
    // neutral anchor when a fresh sample is unavailable.
    let fallback = add(view.position, [-cos * 1.2 - sin, 1.0, -sin * 1.2 + cos]);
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
        action.slash_hits |= 2;
    }
}

fn rider_slash(world: World<'_>, mob: Entity<'_>, primary: i32, damage: f32) {
    if let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) {
        entities.with_entity(world, primary, |target| {
            if enemy(world, mob, target) {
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

fn rider_volley(world: World<'_>, mob: Entity<'_>, rider: i32) -> Vec<Shot> {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
        return Vec::new();
    };
    let look = entities
        .with_entity(world, rider, |p| p.view())
        .flatten()
        .unwrap_or(view);
    let direction = |yaw: f64, pitch: f64| {
        let (s, c) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        [-s * cp, -sp, c * cp]
    };
    let forward = direction(f64::from(look.yaw), f64::from(look.pitch));
    let origin = add(
        add(view.position, [0.0, 2.75, 0.0]),
        forward.map(|v| v * 1.875),
    );
    [-9.5, 0.0, 9.5]
        .into_iter()
        .map(|spread| {
            let jitter = |range: f64| (crate::ai::random(1001) as f64 / 1000.0 - 0.5) * range;
            let d = direction(
                f64::from(look.yaw) + spread + jitter(6.0),
                f64::from(look.pitch) + jitter(4.0),
            );
            Shot {
                position: add(origin, d.map(|v| v * 5.0)),
                motion: add(d.map(|v| v * 0.55), [0.0, -0.15, 0.0]),
            }
        })
        .collect()
}

fn rider_fire_aura(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(mobs), Some(view)) = (ENTITIES.get(), MOBS.get(), mob.view()) else {
        return;
    };
    terrain::aura(world, view.position);
    for id in entities.entities_in(
        world,
        add(view.position, [-6.5, -3.25, -6.5]),
        add(view.position, [6.5, 6.0, 6.5]),
        mob.id(),
    ) {
        entities.with_entity(world, id, |target| {
            if crate::allies::is_ally(world, mob, target) || mob.has_indirect_passenger(id) {
                target.add_effect("minecraft:fire_resistance", 60, 0, true, false);
                target.add_effect("minecraft:resistance", 40, 4, true, false);
                mobs.set_on_fire(target, 0);
            }
        });
    }
    for id in entities.entities_in(
        world,
        add(view.position, [-4.75, -2.5, -4.75]),
        add(view.position, [4.75, 5.0, 4.75]),
        mob.id(),
    ) {
        entities.with_entity(world, id, |target| {
            if !enemy(world, mob, target) || fire_immune(target) {
                return;
            }
            target.hurt(
                "minecraft:dragon_breath",
                configured_damage("fire_body", 3.0),
            );
            mobs.set_on_fire(target, 80);
            if let Some(at) = target.view() {
                let delta = offset(at.position, add(view.position, [0.0, 1.25, 0.0]));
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

fn melee(world: World<'_>, mob: Entity<'_>, id: i32, damage: f32, reach: f64, repeat: bool) {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    entities.with_entity(world, id, |target| {
        let (Some(at), Some(body)) = (target.view(), target.body()) else {
            return;
        };
        let gap = length_squared(offset(at.position, view.position)).sqrt()
            - (2.5 + body.max[0] - body.min[0]) * 0.5;
        if !enemy(world, mob, target) || gap > reach {
            return;
        }
        if repeat {
            mobs.reset_hurt_cooldown(target);
        }
        if ai.attack(
            world,
            mob,
            id,
            damage * crate::hunger::melee_multiplier(mob),
        ) {
            let angle = f64::from(view.yaw).to_radians();
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion: add(at.motion, [-angle.sin() * 0.3, 0.05, angle.cos() * 0.3]),
                ..EntityChange::default()
            });
        }
    });
}

fn strike_alive(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    ENTITIES.get().is_some_and(|entities| {
        entities.with_entity(world, id, |target| {
            enemy(world, mob, target) && target.vehicle().is_none()
        }) == Some(true)
    })
}

fn strike_candidate(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (entities, view) = (ENTITIES.get()?, mob.view()?);
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let center = add(
        view.position,
        [-sin * 5.25 - cos * 1.6, 1.15, cos * 5.25 - sin * 1.6],
    );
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
                    (enemy(world, mob, target) && target.vehicle().is_none())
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
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let center = add(
        view.position,
        [-sin * 5.25 - cos * 1.6, 1.15, cos * 5.25 - sin * 1.6],
    );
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
            if !enemy(world, mob, target) || target.vehicle().is_some() {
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

fn volley(world: World<'_>, mob: Entity<'_>, id: i32) -> Vec<Shot> {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
        return Vec::new();
    };
    let Some(at) = entities.with_entity(world, id, |e| e.view()).flatten() else {
        return Vec::new();
    };
    let [dx, dy, dz] = offset(at.position, view.position);
    let angle = dz.atan2(dx);
    // shortcut: a ballistic lead from the current position. The Java AI takes off first.
    let duration = (dx.hypot(dz) / 0.50).clamp(4.0, 70.0);
    let vertical = ((dy - 1.5) / duration + 0.022 * duration).clamp(-0.4, 1.4);
    [-0.18, 0.0, 0.18]
        .into_iter()
        .map(|spread| {
            let (sin, cos) = (angle + spread).sin_cos();
            Shot {
                position: add(view.position, [cos * 2.0, 1.5, sin * 2.0]),
                motion: [cos * 0.55, vertical, sin * 0.55],
            }
        })
        .collect()
}

fn area(
    world: World<'_>,
    mob: Entity<'_>,
    center: [f64; 3],
    radius: f64,
    vertical: f64,
    damage: f32,
    fire: u32,
) {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return;
    };
    for id in entities.entities_in(
        world,
        add(center, [-radius, -vertical, -radius]),
        add(center, [radius, vertical, radius]),
        mob.id(),
    ) {
        entities.with_entity(world, id, |entity| {
            if enemy(world, mob, entity)
                && entity.view().is_some_and(|view| {
                    let [x, y, z] = offset(view.position, center);
                    x.hypot(z) <= radius && y.abs() <= vertical
                })
            {
                ai.attack(
                    world,
                    mob,
                    id,
                    damage * crate::hunger::melee_multiplier(mob),
                );
                if fire > 0 {
                    mobs.set_on_fire(entity, fire);
                }
            }
        });
    }
}

pub fn effects(world: World<'_>, mob: Entity<'_>, shots: &mut Vec<Shot>, fire: bool) {
    let Some(visuals) = EFFECTS.get() else { return };
    if fire
        && let Some(view) = mob.view()
        && !world
            .fluid_id(crate::flight::cell(view.position))
            .is_some_and(|fluid| fluid.ends_with("water"))
    {
        terrain::aura(world, view.position);
        if tick_count().is_multiple_of(5) {
            visuals.particles(
                world,
                "minecraft:flame",
                add(view.position, [0.0, 1.0, 0.0]),
                [1.3, 0.8, 1.3],
                0.06,
                12,
            );
            area(
                world,
                mob,
                view.position,
                3.5,
                2.5,
                configured_damage("fire_body", 3.0),
                80,
            );
        }
    }
    for shot in shots.drain(..) {
        crate::effect_actors::fireball(world, mob, shot.position, shot.motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(state.choose(28, 1, snapshot(1.0)));
        assert_eq!(state.last, Some(Attack::Bite));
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
