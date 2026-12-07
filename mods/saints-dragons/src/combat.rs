//! Cindervane retaliation, attack selection and navigation.
pub(crate) mod air;
mod cinder_air;

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_BODY_YAW, SET_YAW},
    mob_ai::goal_phase,
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    abilities::{self, Abilities, Attack, CombatSnapshot},
};

pub const TARGETING: u64 = 3;
pub const GROUND_COMBAT: u64 = 4;

/// `Cindervane.hurt` ignores these.
const IMMUNE: &[&str] = &[
    "minecraft:in_fire",
    "minecraft:on_fire",
    "minecraft:lava",
    "minecraft:hot_floor",
    "minecraft:fall",
];

/// `CindervaneTargetingBehaviour.followRange`: `max(32, FOLLOW_RANGE)`; the attribute is 64.
const FOLLOW_RANGE: f64 = 64.0;
/// Cindervane's box width; its carrier's is narrower.
const WIDTH: f64 = 2.5;
/// `CindervaneStatProfile.GroundCombatBehaviour`.
const CHASE_SPEED: f64 = 1.15;
const MELEE_STOP_RANGE: f64 = 5.0;
const TURN_RANGE: f64 = 32.0;
const CLOSE_FACING_DOT: f64 = 0.35;
const DECISION_INTERVAL: i32 = 6;
const TURN_DEGREES: f32 = 12.0;
/// How often a chase re-paths to where the target is now.
const REPATH_TICKS: i32 = 5;

#[derive(Default)]
struct Combat {
    seen: u64,
    /// The last `getLastHurtByMobTimestamp` acted on.
    last_hurt: Option<i32>,
    decision: i32,
    repath: i32,
    chase_commit: i32,
    previous_gap: Option<(i32, f64)>,
    abilities: Abilities,
    slash_mode: bool,
    flex_until: u64,
    flex_cooldown: u64,
    sitting: SitTransition,
    air: cinder_air::Course,
    bank: FlightBank,
    raevyx_pitch: f64,
}

#[derive(Default)]
struct FlightBank {
    yaw: Option<f32>,
    smoothed_yaw: f64,
    angle: f64,
    previous_angle: f64,
    tail: [f64; 4],
}

impl FlightBank {
    fn tick(&mut self, flying: bool, collided: bool, yaw: f32) {
        self.previous_angle = self.angle;
        let previous = self.yaw.replace(yaw).unwrap_or(yaw);
        if !flying {
            self.smoothed_yaw = 0.0;
            self.angle = 0.0;
            self.previous_angle = 0.0;
        } else if collided {
            self.smoothed_yaw *= 0.45;
            self.angle *= 0.45;
        } else {
            self.smoothed_yaw = self.smoothed_yaw * 0.70 + f64::from(wrap(yaw - previous)) * 0.30;
            self.angle += ((self.smoothed_yaw * 5.5).clamp(-90.0, 90.0) - self.angle) * 0.32;
        }
        if self.angle.abs() < 0.01 {
            self.angle = 0.0;
        }
        let previous = self.tail;
        for (i, follow) in self.tail.iter_mut().enumerate() {
            let target = if i == 0 {
                (self.angle / 90.0).clamp(-1.0, 1.0)
            } else {
                previous[i - 1]
            };
            *follow += (target - *follow) * 0.45;
        }
    }

    fn tail_angles(&self) -> [f64; 4] {
        std::array::from_fn(|i| (self.tail[i] * [2.0, 3.0, 4.0, 3.0][i]).to_radians())
    }
}

pub(crate) fn visual_bank(mob: Entity<'_>, view: moddedmc_api::entities::EntityView) -> (f64, f64) {
    let now = moddedmc_api::tick_count();
    let rider_clip = crate::rider_flight::visual_clip(mob.id(), now);
    let flight = crate::flight::landing(mob.id());
    let rider_flying = crate::rider_flight::airborne(mob.id(), now);
    let collided = MOBS
        .get()
        .and_then(|m| m.movement_collided(mob))
        .unwrap_or(false);
    with_combat(mob, |c| {
        let flying = !view.on_ground
            && (rider_flying || flight.is_some() || c.air.active())
            && flight != Some(true)
            && !matches!(rider_clip, Some("landing" | "fly_idle"));
        c.bank.tick(flying, collided, view.yaw);
        // The fallback carrier has a single tail display, not four articulated bones.
        (c.bank.angle.to_radians(), c.bank.tail_angles()[0])
    })
}

fn raevyx_bank_active(grounded: bool, flying: bool, landing: bool, hovering: bool) -> bool {
    !grounded && flying && !landing && !hovering
}

pub(crate) fn raevyx_bank_sample(mob: Entity<'_>) -> [f32; 2] {
    with_combat(mob, |c| [c.bank.previous_angle as f32, c.bank.angle as f32])
}

fn raevyx_ai_pitch_target(motion: [f64; 3], landing: bool) -> f64 {
    let [x, y, z] = motion;
    let mut pitch = 0.0;
    if y.abs() >= 0.06 && crate::flight::length_squared(motion) > 0.06_f64.powi(2) {
        pitch = y.atan2(x.hypot(z).max(0.08));
        if pitch.abs() < 4_f64.to_radians() {
            pitch = 0.0;
        }
    }
    if landing {
        pitch.min(-24_f64.to_radians())
    } else {
        pitch
    }
}

pub(crate) fn raevyx_visual_angles(
    mob: Entity<'_>,
    view: moddedmc_api::entities::EntityView,
) -> (f64, f64) {
    let now = moddedmc_api::tick_count();
    let rider_clip = crate::rider_flight::visual_clip(mob.id(), now);
    let rider_pitch = crate::rider_flight::raevyx_pitch(mob.id(), now);
    let rider_flying = rider_pitch.is_some();
    let flight = crate::combat_raevyx::visual_combat_landing(mob, now)
        .or_else(|| crate::flight::landing(mob.id()));
    let flying = rider_flying || flight.is_some();
    let landing = flight == Some(true) || rider_clip == Some("landing");
    let hovering = rider_clip == Some("fly_idle")
        || (!rider_flying && view.motion[0].hypot(view.motion[2]) <= 0.035);
    let collided = MOBS
        .get()
        .and_then(|m| m.movement_collided(mob))
        .unwrap_or(false);
    with_combat(mob, |c| {
        c.bank.tick(
            raevyx_bank_active(view.on_ground, flying, landing, hovering),
            collided,
            view.yaw,
        );
        if view.on_ground || !flying || rider_clip == Some("takeoff") {
            c.raevyx_pitch = 0.0;
        } else if let Some(pitch) = rider_pitch {
            c.raevyx_pitch = pitch;
        } else {
            let target = raevyx_ai_pitch_target(view.motion, landing);
            c.raevyx_pitch += (target - c.raevyx_pitch) * 0.34;
            if c.raevyx_pitch.abs() < 0.001 {
                c.raevyx_pitch = 0.0;
            }
        }
        (c.raevyx_pitch, c.bank.angle.to_radians())
    })
}

#[derive(Default)]
struct SitTransition {
    ordered: bool,
    transition: Option<(&'static str, u64)>,
}

impl SitTransition {
    fn tick_raevyx(
        &mut self,
        now: u64,
        ordered: bool,
        mounted: bool,
        sleeping: bool,
        landing: bool,
    ) -> bool {
        if ordered && landing && !sleeping && !mounted {
            return false;
        }
        let standing = self.ordered && !ordered && !mounted && !sleeping;
        self.tick_with_durations(now, ordered, mounted, sleeping, [29, 20]);
        standing
    }

    fn tick(&mut self, now: u64, ordered: bool, mounted: bool, sleeping: bool) {
        self.tick_with_durations(now, ordered, mounted, sleeping, [33, 17]);
    }

    fn tick_with_durations(
        &mut self,
        now: u64,
        ordered: bool,
        mounted: bool,
        sleeping: bool,
        [sit_down, sit_up]: [u64; 2],
    ) {
        if mounted || sleeping {
            self.ordered = ordered && !mounted;
            self.transition = None;
            return;
        }
        if self.ordered != ordered {
            self.ordered = ordered;
            self.transition = Some(if ordered {
                ("sit_down", now + sit_down)
            } else {
                ("sit_up", now + sit_up)
            });
        }
        if self.transition.is_some_and(|(_, end)| now >= end) {
            self.transition = None;
        }
    }

    fn clip(&self) -> Option<&'static str> {
        self.transition
            .map(|(clip, _)| clip)
            .or(self.ordered.then_some("sit"))
    }
}

impl Combat {
    fn start_flex(&mut self, now: u64, blocked: bool) -> bool {
        if blocked
            || self.sitting.transition.is_some()
            || self.abilities.busy()
            || self.abilities.fire_active_at(now)
            || now < self.flex_cooldown
        {
            return false;
        }
        self.flex_until = now + 69;
        self.flex_cooldown = now + 120;
        true
    }
}

static COMBAT: Mutex<Option<HashMap<i32, Combat>>> = Mutex::new(None);

fn with_combat<T>(mob: Entity<'_>, f: impl FnOnce(&mut Combat) -> T) -> T {
    let mut all = COMBAT.lock().unwrap_or_else(PoisonError::into_inner);
    let combat = all.get_or_insert_default().entry(mob.id()).or_default();
    combat.seen = moddedmc_api::tick_count();
    f(combat)
}

pub fn sweep(now: u64) {
    if now.is_multiple_of(crate::ai::SWEEP_INTERVAL)
        && let Some(all) = COMBAT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, combat| now.saturating_sub(combat.seen) < crate::ai::STATE_LEASE);
    }
}

pub fn hurt(world: World<'_>, mob: Entity<'_>, damage_type: &str, amount: f32) -> bool {
    let kind = MOBS.get().and_then(|mobs| mobs.kind(mob));
    let rider_hit = kind.is_some_and(is_dragon)
        && current_rider_damage(world, mob)
        && !damage_tag(damage_type, "minecraft:bypasses_invulnerability");
    // Forge's LivingHurtEvent awards this before damage is applied, for every dragon species.
    if crate::eggs::is_juvenile(mob)
        && let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get())
        && let Some((causing, _)) = ai.damage_source()
        && causing >= 0
    {
        entities.with_entity(world, causing, |player| {
            if matches!(player.type_id(), "player" | "minecraft:player") {
                crate::advancements::award(player, "why", "hit_baby");
            }
        });
    }
    if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some(crate::mossback::KIND) {
        return crate::mossback::hurt(damage_type);
    }
    if rejects_dying_damage(kind, mob.flags()) {
        return false;
    }
    if kind == Some("saintsdragons:raevyx") && !crate::combat_raevyx::before_hurt(mob, damage_type)
    {
        return false;
    }
    if kind == Some(crate::CINDERVANE) && cindervane_fire_immune(damage_type) {
        if let Some(mobs) = MOBS.get() {
            mobs.set_on_fire(mob, 0);
        }
        return false;
    }
    if kind == Some("saintsdragons:ignivorus") && crate::combat_ignivorus::immune(mob, damage_type)
    {
        if crate::combat_ignivorus::fire_immune(damage_type)
            && let Some(mobs) = MOBS.get()
        {
            mobs.set_on_fire(mob, 0);
        }
        return false;
    }
    if species_source_immune(world, mob) {
        return false;
    }
    if kind == Some(crate::wild::VARASUCHUS) {
        // Varasuchus.hurt intercepts before the native cooldown, armor and knockback.
        if crate::combat_varasuchus::parry(world, mob) {
            return false;
        }
        if damage_type == "minecraft:drown" || damage_tag(damage_type, "minecraft:is_drowning") {
            let _ = mob.set_incoming_damage(amount * 0.5);
        }
    }
    if crate::roost::sleep_clip(mob.id()).is_some() {
        match kind {
            Some("saintsdragons:ignivorus") => {
                crate::roost::wake(mob, true, 200);
            }
            Some(crate::wild::VARASUCHUS) => crate::roost::wake(mob, false, 200),
            Some(crate::CINDERVANE) if !IMMUNE.contains(&damage_type) => {
                crate::roost::wake(mob, false, 200);
            }
            _ => {}
        }
    }
    if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:stegonaut")
        && is_fall_damage(damage_type)
    {
        let _ = mob.set_incoming_damage(amount * 0.3);
    }
    // Volitans.hurt only rejects magic while it actually has Poison.
    if damage_type == "minecraft:magic"
        && MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans")
        && crate::EFFECTS
            .get()
            .and_then(|effects| effects.has_effect(mob, "minecraft:poison"))
            == Some(true)
    {
        return false;
    }
    if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans")
        && !damage_tag(damage_type, "minecraft:bypasses_invulnerability")
        && crate::combat_volitans::exit_invulnerable(mob)
    {
        return false;
    }
    if !crate::stun::hurt(world, mob, damage_type, amount) {
        return false;
    }
    if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:raevyx")
        && crate::combat_raevyx::reactive_air_evade(world, mob, amount)
    {
        return false;
    }
    if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans")
        && !damage_tag(damage_type, "minecraft:bypasses_invulnerability")
        && crate::combat_volitans::reactive_evade(world, mob, amount)
    {
        return false;
    }
    let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(mob)) else {
        return true;
    };
    // DragonEntity.hurt rejects damage from a current rider or their projectile.
    if rider_hit {
        return false;
    }
    if kind == "saintsdragons:raevyx"
        && crate::combat_raevyx::temporarily_invulnerable(world, mob, damage_type)
    {
        return false;
    }
    if kind == crate::ivy::KIND && !crate::ivy::hurt(world, mob, damage_type, amount) {
        return false;
    }
    let immune = (kind == crate::CINDERVANE && IMMUNE.contains(&damage_type))
        || (damage_type == "minecraft:fall"
            && kind
                .strip_prefix("saintsdragons:")
                .and_then(crate::swarm::damage)
                .is_some());
    !immune
}

fn cindervane_fire_immune(damage_type: &str) -> bool {
    damage_type != "minecraft:fall" && IMMUNE.contains(&damage_type)
}

#[test]
fn cindervane_fire_immunity_distinguishes_fire_from_falling() {
    for kind in [
        "minecraft:in_fire",
        "minecraft:on_fire",
        "minecraft:lava",
        "minecraft:hot_floor",
    ] {
        assert!(cindervane_fire_immune(kind));
    }
    assert!(!cindervane_fire_immune("minecraft:fall"));
    assert!(!cindervane_fire_immune("minecraft:player_explosion"));
}

fn rejects_dying_damage(kind: Option<&str>, flags: u32) -> bool {
    matches!(
        kind,
        Some(
            "saintsdragons:ignivorus"
                | "saintsdragons:raevyx"
                | "saintsdragons:atroxiia"
                | "saintsdragons:stegonaut"
                | "saintsdragons:volitans"
                | crate::wild::VARASUCHUS
                | crate::CINDERVANE
        )
    ) && flags & ENTITY_ALIVE == 0
}

#[test]
fn varasuchus_rejects_damage_while_dying() {
    assert!(rejects_dying_damage(Some(crate::wild::VARASUCHUS), 0));
    assert!(!rejects_dying_damage(
        Some(crate::wild::VARASUCHUS),
        ENTITY_ALIVE
    ));
    assert!(rejects_dying_damage(Some("saintsdragons:ignivorus"), 0));
    assert!(!rejects_dying_damage(Some("saintsdragons:nulljaw"), 0));
}

#[test]
fn cindervane_rejects_damage_while_dying() {
    assert!(rejects_dying_damage(Some(crate::CINDERVANE), 0));
    assert!(!rejects_dying_damage(Some(crate::CINDERVANE), ENTITY_ALIVE));
}

#[test]
fn raevyx_rejects_damage_while_dying() {
    let kind = Some("saintsdragons:raevyx");
    assert!(rejects_dying_damage(kind, 0));
    assert!(!rejects_dying_damage(kind, ENTITY_ALIVE));
}

/// Projectile evidence precedes native invulnerability and cooldown checks.
pub fn damage_observed(world: World<'_>, mob: Entity<'_>, damage_type: &str, amount: f32) {
    if (damage_type == "minecraft:lightning_bolt"
        || damage_tag(damage_type, "minecraft:is_lightning"))
        && let Some(mobs) = MOBS.get()
        && mobs.kind(mob) == Some("saintsdragons:raevyx")
    {
        // Pumpkin ignites before dispatching the lightning hit.
        mobs.set_on_fire(mob, 0);
    }
    if let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(mob))
        && is_dragon(kind)
        && mob.flags() & ENTITY_ALIVE != 0
        && !(kind == "saintsdragons:atroxiia"
            && crate::stun::hold_threshold(mob, damage_type, amount).is_some())
        && (!current_rider_damage(world, mob)
            || damage_tag(damage_type, "minecraft:bypasses_invulnerability"))
    {
        crate::senses::remember_incoming_projectile(world, mob, kind);
    }
}

/// DragonEntity.hurt runs these reactions only after the native hit succeeds.
pub fn damage_accepted(
    world: World<'_>,
    mob: Entity<'_>,
    damage_type: &str,
    amount: f32,
    _health: f32,
    _absorbed: f32,
) {
    let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(mob)) else {
        return;
    };
    if kind == crate::mossback::KIND {
        crate::mossback::damage_accepted(world, mob, damage_type, amount);
        return;
    }
    if kind == crate::ivy::KIND {
        crate::ivy::damage_accepted(world, mob);
    }
    if is_dragon(kind) {
        remember_successful_attacker(world, mob);
        crate::family::damage_accepted(world, mob);
        crate::roost::wake(mob, false, 600);
    }
    if kind == "saintsdragons:nulljaw" {
        crate::combat_nulljaw::damage_accepted(world, mob);
    }
    if matches!(kind, "saintsdragons:winged" | "saintsdragons:whettled") {
        crate::swarm::damage_accepted(mob);
    }
    if amount > 0.0 && mob.flags() & ENTITY_ALIVE != 0 {
        crate::audio::hurt(world, mob, kind);
    }
    if amount > 0.0 {
        species_hit_loot(world, mob, kind, damage_type);
    }
    crate::hunger::hit(world, mob, kind);
    if is_dragon(kind) && crate::taming::is_tamed(mob) {
        // DragonEntity.hurt refreshes the owner's codex on every accepted hit.
        crate::codex::track(world, mob, true);
    }
}

/// DragonEntity.hurt explicitly records the living attacker after accepted damage,
/// including a projectile owner when the damage source has no living cause.
pub(crate) fn projectile_owner_in_world(world: World<'_>, projectile: Entity<'_>) -> Option<i32> {
    if let Some(uuid) = projectile.projectile_owner_uuid() {
        // An unresolved reference must not turn into a living attacker or an
        // unrelated runtime ID. Resolve in the world that owns the projectile.
        MOBS.get()?.by_uuid(world, &uuid)
    } else {
        projectile.projectile_owner()
    }
}

fn remember_successful_attacker(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return;
    };
    let record = |attacker: Entity<'_>| {
        let Some(view) = attacker.view() else {
            return false;
        };
        if view.kind & (ENTITY_LIVING | moddedmc_api::entities::ENTITY_PLAYER) == 0 {
            return false;
        }
        if view.kind & moddedmc_api::entities::ENTITY_PLAYER != 0 {
            crate::advancements::award(attacker, "encounter_dragon", "encounter_dragon");
        }
        mobs.remember_attacker(mob, attacker);
        true
    };
    for id in [causing, direct] {
        if id >= 0 && entities.with_entity(world, id, record) == Some(true) {
            return;
        }
    }
    if direct >= 0
        && let Some(owner) = entities
            .with_entity(world, direct, |projectile| {
                (projectile.is_projectile() == Some(true))
                    .then(|| projectile_owner_in_world(world, projectile))
                    .flatten()
            })
            .flatten()
    {
        entities.with_entity(world, owner, record);
    }
}

static HIT_LOOT_COOLDOWN: Mutex<Option<HashMap<(usize, i32), u64>>> = Mutex::new(None);

fn species_hit_loot(world: World<'_>, mob: Entity<'_>, kind: &str, damage_type: &str) {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return;
    };
    let table = match kind {
        "saintsdragons:ignivorus" if causing >= 0 => {
            "saintsdragons:gameplay/dragon_drops/ignivorus_hit"
        }
        "saintsdragons:volitans"
            if entities.with_entity(world, causing, |e| {
                e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
            }) == Some(true)
                || entities.with_entity(world, direct, |e| e.is_projectile() == Some(true))
                    == Some(true) =>
        {
            crate::combat_volitans::drop_spine_on_hit(mob, damage_type);
            return;
        }
        _ => return,
    };
    let now = moddedmc_api::tick_count();
    let key = (world.id(), mob.id());
    {
        let mut guard = HIT_LOOT_COOLDOWN
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let cooldowns = guard.get_or_insert_with(HashMap::new);
        cooldowns.retain(|_, until| *until > now);
        if cooldowns.contains_key(&key) {
            return;
        }
    }
    if mob.drop_damage_loot(table, damage_type) == Some(true) {
        HIT_LOOT_COOLDOWN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(key, now.saturating_add(30));
    }
}

pub fn hurt_final(
    world: World<'_>,
    mob: Entity<'_>,
    damage_type: &str,
    amount: f32,
    lethal: bool,
    absorption: f32,
) -> f32 {
    match MOBS.get().and_then(|mobs| mobs.kind(mob)) {
        Some(crate::ivy::KIND) => {
            crate::ivy::hurt_final(world, mob, damage_type, amount, lethal, absorption)
        }
        _ => amount,
    }
}

fn is_fall_damage(damage_type: &str) -> bool {
    damage_type == "minecraft:fall"
        || crate::TAGS.get().is_some_and(|tags| {
            tags.contains("minecraft:damage_type", "minecraft:is_fall", damage_type)
        })
}

pub(crate) fn damage_tag(damage_type: &str, tag: &str) -> bool {
    crate::TAGS
        .get()
        .is_some_and(|tags| tags.contains("minecraft:damage_type", tag, damage_type))
        || (tag == "minecraft:bypasses_invulnerability"
            && matches!(
                damage_type,
                "minecraft:out_of_world" | "minecraft:generic_kill"
            ))
}

pub(crate) fn is_dragon(kind: &str) -> bool {
    matches!(
        kind,
        "saintsdragons:cindervane"
            | "saintsdragons:atroxiia"
            | "saintsdragons:ignivorus"
            | "saintsdragons:raevyx"
            | "saintsdragons:volitans"
            | "saintsdragons:stegonaut"
            | "saintsdragons:varasuchus"
            | "saintsdragons:nulljaw"
    )
}

fn current_rider_damage(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return false;
    };
    let passengers = mobs.passengers(mob);
    if passengers.is_empty() {
        return false;
    }
    let rider = |id| {
        id >= 0
            && (passengers.first() == Some(&id)
                || entities.with_entity(world, id, |e| {
                    e.view()
                        .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_PLAYER != 0)
                        && e.vehicle() == Some(mob.id())
                }) == Some(true))
    };
    rider(causing)
        || (direct >= 0
            && entities.with_entity(world, direct, |e| {
                e.is_projectile() == Some(true)
                    && projectile_owner_in_world(world, e).is_some_and(rider)
            }) == Some(true))
}

/// Nulljaw.hurt, Volitans.hurt and Stegonaut.isWildStegonautDamageAllowed.
fn species_source_immune(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(entities), Some(ai)) = (MOBS.get(), ENTITIES.get(), MOB_AI.get()) else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    let Some((causing, direct)) = ai.damage_source() else {
        return false;
    };
    let is_type = |id, name| {
        id >= 0
            && entities.with_entity(world, id, |e| {
                e.type_id().trim_start_matches("minecraft:") == name
            }) == Some(true)
    };
    match kind {
        "saintsdragons:nulljaw" => is_type(direct, "shulker_bullet"),
        "saintsdragons:volitans" => is_type(causing, "pufferfish") || is_type(direct, "pufferfish"),
        "saintsdragons:stegonaut" if !crate::taming::is_tamed(mob) => {
            entities.with_entity(world, causing, |e| {
                mobs.kind(e) == Some(kind) && !crate::taming::is_tamed(e)
            }) == Some(true)
        }
        _ => false,
    }
}

/// Where a live, loaded entity is, and its box width.
fn locate(world: World<'_>, id: i32) -> Option<([f64; 3], f64)> {
    ENTITIES.get()?.with_entity(world, id, |e| {
        let (view, body) = (e.view()?, e.body()?);
        (e.flags() & ENTITY_ALIVE != 0).then_some((view.position, body.max[0] - body.min[0]))
    })?
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let Some(view) = mob.view() else { return false };
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    if !crate::senses::free(mob) {
        // Slash-grab keeps its existing captive until the ability releases it,
        // but a seated, sleeping or player-controlled dragon cannot retarget.
        if ai.target(mob).is_some_and(|id| !holding(mob, id)) {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        return false;
    }
    let usable = |id| {
        entities
            .with_entity(world, id, |target| {
                abilities::enemy(world, mob, target)
                    || (holding(mob, id) && !crate::abilities::impact_ally(world, mob, target))
            })
            .unwrap_or(false)
    };
    if let Some(target) = ai.target(mob) {
        let kept = usable(target)
            && locate(world, target)
                .is_some_and(|(at, _)| distance(at, view.position) <= FOLLOW_RANGE);
        if !kept {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
    }
    if crate::taming::order_name(mob) != "stay"
        && let Some(id) = crate::senses::owner_target(world, mob, true, usable)
            .or_else(|| crate::senses::owner_attack(world, mob, usable))
    {
        crate::senses::set_combat_target(ai, world, mob, Some(id));
        return false;
    }
    if let Some((protecting, threat)) = crate::cindervane_wild::defend(world, mob) {
        if let Some(threat) = threat {
            crate::senses::set_combat_target(ai, world, mob, Some(threat));
            return false;
        }
        if protecting {
            crate::senses::set_combat_target(ai, world, mob, None);
            return false;
        }
    }
    if !crate::taming::is_tamed(mob) && crate::cindervane_wild::protecting(mob.id()) {
        return false;
    }
    if let Some((attacker, timestamp)) = ai.last_hurt_by(mob) {
        let new = with_combat(mob, |c| c.last_hurt.replace(timestamp) != Some(timestamp));
        if new && usable(attacker) {
            crate::senses::set_combat_target(ai, world, mob, Some(attacker));
        }
    }
    false
}

pub fn ground_combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let target = ai.target(mob).and_then(|id| Some((id, locate(world, id)?)));
    let Some(view) = mob.view() else { return false };
    let in_range = target.is_some_and(|(_, (at, _))| distance(at, view.position) <= FOLLOW_RANGE);
    match phase {
        goal_phase::CAN_START => in_range,
        goal_phase::CONTINUE => in_range || with_combat(mob, |c| c.abilities.busy()),
        goal_phase::START => {
            with_combat(mob, |c| {
                c.decision = 0;
                c.repath = 0;
                c.chase_commit = 12;
                c.previous_gap = None;
            });
            false
        }
        goal_phase::STOP => {
            let flying = with_combat(mob, |c| std::mem::take(&mut c.air).active());
            if flying {
                air::stop(mob);
            }
            let mut attacks = with_combat(mob, |c| std::mem::take(&mut c.abilities));
            if !attacks.rider_attack() {
                attacks.cancel(world, mob);
            }
            with_combat(mob, |c| c.abilities = attacks);
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            tick(world, mob, view.position, view.yaw, target);
            false
        }
        _ => false,
    }
}

type Located = (i32, ([f64; 3], f64));

fn tick(world: World<'_>, mob: Entity<'_>, position: [f64; 3], yaw: f32, target: Option<Located>) {
    let Some(ai) = MOB_AI.get() else { return };
    let mut attacks = with_combat(mob, |c| std::mem::take(&mut c.abilities));
    if attacks.rider_attack() {
        with_combat(mob, |c| c.abilities = attacks);
        return;
    }
    let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 || air::water(world, position);
    if wet || target.is_none() {
        attacks.end_ai_fire();
    }
    if attacks.busy() {
        if let Some((_, (at, _))) = target {
            ai.look_at(mob, [at[0], at[1] + 1.0, at[2]]);
        }
        attacks.tick_attack(world, mob);
        with_combat(mob, |c| {
            if !attacks.busy() {
                c.chase_commit = c.chase_commit.max(8);
            }
            c.abilities = attacks;
        });
        ai.stop(mob);
        if with_combat(mob, |c| c.air.active()) {
            air::hold(mob);
        }
        return;
    }
    with_combat(mob, |c| c.abilities = attacks);
    let Some((target, (at, width))) = target else {
        return;
    };
    ai.look_at(mob, [at[0], at[1] + 1.0, at[2]]);
    let gap = (distance(at, position) - (WIDTH + width) * 0.5).max(0.0);
    let (dx, dz) = (at[0] - position[0], at[2] - position[2]);
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let Some((motion, center, health_ratio)) = entities
        .with_entity(world, target, |entity| {
            let view = entity.view()?;
            let body = entity.body()?;
            let (health, max) = MOBS.get()?.health(entity)?;
            Some((
                view.motion,
                std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5),
                f64::from(health / max.max(1.0)),
            ))
        })
        .flatten()
    else {
        return;
    };
    let origin = mob.body().map_or(position, |b| {
        std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5)
    });
    let visible = world
        .raycast(origin, center, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none());
    if let Some(view) = mob.view() {
        let mut course = with_combat(mob, |c| std::mem::take(&mut c.air));
        let mut abilities = with_combat(mob, |c| std::mem::take(&mut c.abilities));
        let handled = course.tick(
            world,
            mob,
            view,
            target,
            at,
            center,
            motion,
            gap,
            visible,
            &mut abilities,
        );
        with_combat(mob, |c| {
            c.air = course;
            c.abilities = abilities;
        });
        if handled {
            return;
        }
    }
    let target_speed = motion[0].hypot(motion[2]);
    let horizontal = dx.hypot(dz);
    let away_speed = if horizontal > 1e-3 {
        (motion[0] * dx + motion[2] * dz) / horizontal
    } else {
        0.0
    };
    let committed = with_combat(mob, |c| {
        let gap_delta = c
            .previous_gap
            .replace((target, gap))
            .filter(|(id, _)| *id == target)
            .map_or(0.0, |(_, old)| gap - old);
        if !visible || (gap > 6.25 && (gap_delta > 0.08 || away_speed > 0.16)) {
            c.chase_commit = c.chase_commit.max(18);
        }
        if c.chase_commit > 0 && gap > 6.25 {
            c.chase_commit -= 1;
            true
        } else {
            false
        }
    });
    if gap <= TURN_RANGE && dx * dx + dz * dz > 1.0e-6 {
        let toward = dz.atan2(dx).to_degrees() as f32 - 90.0;
        let turned = yaw + (wrap(toward - yaw)).clamp(-TURN_DEGREES, TURN_DEGREES);
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW,
            yaw: turned,
            body_yaw: turned,
            ..EntityChange::default()
        });
    }
    // `SetWalkTargetToAttackTargetBehaviour`: walk until within the stop range.
    let (anchor, anchor_width) = crate::swim_route::ground_anchor(world, target, at, width);
    let movement_gap = (distance(anchor, position) - (WIDTH + anchor_width) * 0.5).max(0.0);
    if movement_gap > MELEE_STOP_RANGE || !visible {
        let repath = with_combat(mob, |c| {
            c.repath -= 1;
            if c.repath > 0 {
                return false;
            }
            c.repath = REPATH_TICKS;
            true
        });
        if repath || !ai.navigating(mob) {
            ai.walk_to(mob, anchor, CHASE_SPEED);
        }
    } else {
        ai.stop(mob);
    }
    let nearby_enemies = mob.body().map_or(1, |body| {
        let min = std::array::from_fn(|i| body.min[i] - if i == 1 { 4.0 } else { 6.5 });
        let max = std::array::from_fn(|i| body.max[i] + if i == 1 { 4.0 } else { 6.5 });
        entities
            .entities_in(world, min, max, mob.id())
            .into_iter()
            .filter(|&id| {
                entities
                    .with_entity(world, id, |e| {
                        abilities::enemy(world, mob, e)
                            && !abilities::impact_ally(world, mob, e)
                            && (id == target
                                || MOBS.get().is_some_and(|m| {
                                    m.last_hurt_mob(e)
                                        .is_some_and(|(other, _)| other == mob.id())
                                        || m.last_hurt_by_mob(e)
                                            .is_some_and(|(other, _)| other == mob.id())
                                }))
                    })
                    .unwrap_or(false)
            })
            .count()
    });
    let now = moddedmc_api::tick_count();
    let fire_started = with_combat(mob, |c| {
        c.abilities.update_ai_fire(now, gap, visible, wet, false);
        !wet && c.abilities.ground_fire(now, gap, nearby_enemies)
    });
    if fire_started {
        crate::audio::fire_body_start(world, mob);
        return;
    }
    if !visible || committed {
        return;
    }
    let decide = with_combat(mob, |c| {
        if c.decision > 0 {
            c.decision -= 1;
            return false;
        }
        c.decision = DECISION_INTERVAL;
        true
    });
    if !decide {
        return;
    }
    let grounded = abilities::grounded_for_action(world, mob, cindervane_combat_air(mob));
    let started = with_combat(mob, |c| {
        c.abilities.choose(
            now,
            target,
            CombatSnapshot {
                gap,
                facing: facing(
                    yaw,
                    dx,
                    dz,
                    if gap >= 8.0 { 0.55 } else { CLOSE_FACING_DOT },
                ),
                away_speed,
                target_speed,
                nearby_enemies,
                health_ratio,
            },
            grounded,
        )
    });
    if started {
        if let Some(attack) = active_attack(mob) {
            crate::audio::attack(world, mob, attack);
        }
        ai.stop(mob);
    }
}

pub fn ambient(world: World<'_>, mob: Entity<'_>) {
    let rider = controlling_rider(world, mob);
    let ordered = crate::taming::order_name(mob) == "stay";
    let mounted = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    if mounted && ordered {
        crate::taming::clear_cindervane_sit_order(mob);
    }
    let sleeping = crate::roost::sleep_clip(mob.id()).is_some();
    with_combat(mob, |c| {
        c.sitting
            .tick(moddedmc_api::tick_count(), ordered, mounted, sleeping)
    });
    let (mut abilities, combat_air) =
        with_combat(mob, |c| (std::mem::take(&mut c.abilities), c.air.active()));
    let aerial = combat_air
        || crate::flight::active(mob.id())
        || crate::rider_flight::airborne(mob.id(), moddedmc_api::tick_count());
    abilities.rider_tick(world, mob, rider, aerial);
    let reset_melee = with_combat(mob, |c| {
        c.abilities = abilities;
        enforce_primary_melee(&mut c.slash_mode, aerial)
    });
    if reset_melee
        && let (Some(id), Some(entities), Some(mobs)) = (rider, ENTITIES.get(), MOBS.get())
    {
        entities.with_entity(world, id, |player| {
            mobs.message(
                player,
                "Cindervane can only use Slashing while grounded.",
                true,
            );
        });
    }
    let (mut shots, fire) = with_combat(mob, |c| c.abilities.take_effects());
    if shots.is_empty() && !fire {
        return;
    }
    abilities::effects(world, mob, &mut shots, fire);
    with_combat(mob, |c| c.abilities.keep_shots(shots));
}

fn enforce_primary_melee(slash_mode: &mut bool, flying: bool) -> bool {
    flying && std::mem::take(slash_mode)
}

#[test]
fn cindervane_flight_resets_slashing_once() {
    let mut slash_mode = true;
    assert!(!enforce_primary_melee(&mut slash_mode, false));
    assert!(slash_mode);
    assert!(enforce_primary_melee(&mut slash_mode, true));
    assert!(!slash_mode);
    assert!(!enforce_primary_melee(&mut slash_mode, true));
}

pub(crate) fn sit_clip(mob: Entity<'_>) -> Option<&'static str> {
    with_combat(mob, |c| c.sitting.clip())
}

pub(crate) fn raevyx_sit_tick(mob: Entity<'_>) -> Option<&'static str> {
    let ordered = crate::taming::order_name(mob) == "stay";
    let mounted = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let sleeping = crate::roost::sleep_clip(mob.id()).is_some();
    let landing =
        crate::flight::released_active(mob.id()) && mob.view().is_some_and(|view| !view.on_ground);
    let (clip, standing) = with_combat(mob, |c| {
        let standing = c.sitting.tick_raevyx(
            moddedmc_api::tick_count(),
            ordered,
            mounted,
            sleeping,
            landing,
        );
        (c.sitting.clip(), standing)
    });
    if standing {
        crate::combat_raevyx::clear_aerial_for_sit(mob);
    }
    clip
}

pub(crate) fn finish_raevyx_sleep(mob: Entity<'_>) {
    let ordered = crate::taming::order_name(mob) == "stay";
    with_combat(mob, |c| {
        c.sitting = SitTransition {
            ordered,
            transition: None,
        };
    });
}

pub(crate) fn sitting_transition(mob: Entity<'_>) -> bool {
    with_combat(mob, |c| c.sitting.transition.is_some())
}

fn controlling_rider(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let id = *MOBS.get()?.passengers(mob).first()?;
    ENTITIES
        .get()?
        .with_entity(world, id, |rider| {
            (crate::taming::is_owner(mob, rider)
                && rider
                    .view()
                    .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_PLAYER != 0))
            .then_some(id)
        })
        .flatten()
}

/// Run furnace mutations at the serial content tick boundary, never on an AI island.
pub fn heat_tick(world: World<'_>) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let active: Vec<_> = COMBAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .flat_map(|all| all.iter())
        .filter_map(|(&id, combat)| combat.abilities.fire_rider().map(|rider| (id, rider)))
        .collect();
    for (id, rider) in active {
        entities.with_entity(world, id, |mob| {
            if mob.flags() & ENTITY_ALIVE != 0 && controlling_rider(world, mob) == Some(rider) {
                abilities::cook(world, mob, rider);
            }
        });
    }
}

pub fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    use moddedmc_api::player_actions::{ACTION_PRESSED, ACTION_RELEASED, MOUNTED_ATTACK};
    if controlling_rider(world, mob) != Some(player.id()) || crate::eggs::is_juvenile(mob) {
        return;
    }
    let Some(view) = mob.view() else { return };
    let now = moddedmc_api::tick_count();
    if action == "saintsdragons:ability_tertiary" {
        if phase == ACTION_RELEASED {
            with_combat(mob, |c| c.abilities.stop_fire(now));
        } else if phase == ACTION_PRESSED
            && !flexing(mob)
            && abilities::fire_body_can_continue(world, mob)
            && with_combat(mob, |c| c.abilities.start_fire(now, player.id()))
        {
            crate::audio::fire_body_start(world, mob);
        }
        return;
    }
    if phase != ACTION_PRESSED || flexing(mob) {
        return;
    }
    if action == "saintsdragons:toggle_melee" {
        if !view.on_ground {
            if let Some(mobs) = MOBS.get() {
                mobs.message(
                    player,
                    "Cindervane can only use Slashing while grounded.",
                    true,
                );
            }
        } else {
            with_combat(mob, |c| c.slash_mode = !c.slash_mode);
        }
        return;
    }
    if action == "saintsdragons:flex" {
        let blocked = !view.on_ground
            || mob.flags() & ENTITY_ALIVE == 0
            || mob
                .water_contact()
                .is_some_and(|(water, _, lava)| water || lava)
            || world
                .fluid_id(crate::flight::cell(view.position))
                .is_some_and(|f| f.ends_with("water") || f.ends_with("lava"))
            || crate::taming::order_name(mob) == "stay"
            || crate::roost::sleep_clip(mob.id()).is_some()
            || crate::flight::active(mob.id())
            || crate::rider_flight::airborne(mob.id(), now);
        if with_combat(mob, |c| c.start_flex(now, blocked)) {
            if let Some(ai) = MOB_AI.get() {
                ai.stop(mob);
            }
            mob.change(&EntityChange {
                mask: moddedmc_api::entities::SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
            crate::audio::flex(world, mob);
        }
        return;
    }
    let attack = match action {
        MOUNTED_ATTACK => {
            if with_combat(mob, |c| c.slash_mode) {
                Attack::SlashGrab
            } else {
                Attack::Bite
            }
        }
        "saintsdragons:ability_primary" => Attack::DoubleBite,
        "saintsdragons:ability_secondary" => Attack::MagmaVolley,
        _ => return,
    };
    if attack == Attack::SlashGrab
        && !abilities::grounded_for_action(world, mob, cindervane_combat_air(mob))
    {
        return;
    }
    if with_combat(mob, |c| c.abilities.start_rider(now, player.id(), attack)) {
        crate::audio::attack(world, mob, attack);
    }
}

pub fn flexing(mob: Entity<'_>) -> bool {
    with_combat(mob, |c| moddedmc_api::tick_count() < c.flex_until)
}

pub(crate) fn cindervane_combat_air(mob: Entity<'_>) -> bool {
    with_combat(mob, |c| c.air.active())
}

pub fn holding(mob: Entity<'_>, rider: i32) -> bool {
    with_combat(mob, |c| c.abilities.holding(rider))
}

pub fn last(mob: Entity<'_>) -> Option<&'static str> {
    with_combat(mob, |c| c.abilities.last.map(|attack| attack.name()))
}

pub fn fire_active(mob: Entity<'_>) -> bool {
    with_combat(mob, |c| c.abilities.fire_active())
}

pub fn suppress_fire(mob: Entity<'_>) {
    with_combat(mob, |c| c.abilities.suppress_fire());
}

pub fn active_attack(mob: Entity<'_>) -> Option<Attack> {
    with_combat(mob, |c| c.abilities.active())
}

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let all = COMBAT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(c) = all.as_ref().and_then(|all| all.get(&mob.id())) else {
        return serde_json::Value::Null;
    };
    let mut value = c.abilities.debug_snapshot(moddedmc_api::tick_count());
    value["decision"] = serde_json::json!(c.decision);
    value["repath"] = serde_json::json!(c.repath);
    value["chaseCommit"] = serde_json::json!(c.chase_commit);
    value
}

/// `isFacingTarget` at close range: the yaw's direction against the horizontal way to it.
fn facing(yaw: f32, dx: f64, dz: f64, threshold: f64) -> bool {
    let length = (dx * dx + dz * dz).sqrt();
    if length <= 1.0e-3 {
        return true;
    }
    let radians = f64::from(yaw).to_radians();
    (-radians.sin() * dx + radians.cos() * dz) / length >= threshold
}

/// `Mth.wrapDegrees`.
fn wrap(degrees: f32) -> f32 {
    let d = degrees % 360.0;
    if d >= 180.0 {
        d - 360.0
    } else if d < -180.0 {
        d + 360.0
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cindervane_sits_for_33_ticks_and_stands_for_17() {
        let mut sit = SitTransition::default();
        sit.tick(10, true, false, false);
        assert_eq!(sit.clip(), Some("sit_down"));
        sit.tick(42, true, false, false);
        assert_eq!(sit.clip(), Some("sit_down"));
        sit.tick(43, true, false, false);
        assert_eq!(sit.clip(), Some("sit"));
        sit.tick(44, false, false, false);
        assert_eq!(sit.clip(), Some("sit_up"));
        sit.tick(60, false, false, false);
        assert_eq!(sit.clip(), Some("sit_up"));
        sit.tick(61, false, false, false);
        assert_eq!(sit.clip(), None);
        sit.tick(62, true, false, false);
        sit.tick(63, false, true, false);
        assert_eq!(sit.clip(), None);
    }

    #[test]
    fn raevyx_sit_waits_for_landing_and_stand_interrupts_once() {
        let mut sit = SitTransition::default();
        assert!(!sit.tick_raevyx(1, true, false, false, true));
        assert_eq!(sit.clip(), None);
        assert!(!sit.tick_raevyx(10, true, false, false, false));
        assert_eq!(sit.clip(), Some("sit_down"));
        assert!(sit.tick_raevyx(11, false, false, false, false));
        assert_eq!(sit.clip(), Some("sit_up"));
        assert!(!sit.tick_raevyx(12, false, false, false, false));
    }

    #[test]
    fn raevyx_sits_for_29_ticks_and_stands_for_20() {
        let mut sit = SitTransition::default();
        for (now, ordered, expected) in [
            (10, true, Some("sit_down")),
            (38, true, Some("sit_down")),
            (39, true, Some("sit")),
            (40, false, Some("sit_up")),
            (59, false, Some("sit_up")),
            (60, false, None),
        ] {
            sit.tick_with_durations(now, ordered, false, false, [29, 20]);
            assert_eq!(sit.clip(), expected);
        }
    }

    #[test]
    fn mounted_cindervane_clears_even_a_stale_sit_order() {
        let mut sit = SitTransition::default();
        sit.tick(1, true, false, false);
        sit.tick(2, true, true, false);
        assert_eq!(sit.clip(), None);
        sit.tick(3, false, false, false);
        assert_eq!(sit.clip(), None);
    }

    #[test]
    fn cindervane_bank_and_tail_follow_the_released_turn_and_collision_blends() {
        let mut bank = FlightBank::default();
        bank.tick(true, false, 170.0);
        bank.tick(true, false, -170.0);
        assert!((bank.angle - 10.56).abs() < 1e-6);
        let tail = bank.tail_angles();
        assert!((tail[0] - (10.56_f64 / 90.0 * 0.45 * 2.0).to_radians()).abs() < 1e-6);
        assert!(tail[1].abs() < 1e-6);
        bank.tick(true, true, -170.0);
        assert!((bank.angle - 4.752).abs() < 1e-6);
        assert!(bank.tail_angles()[1] > 0.0);
        bank.tick(false, false, -170.0);
        assert!(bank.angle.abs() < 1e-6);
    }

    #[test]
    fn raevyx_ai_landing_pitch_sets_a_minimum_descent_angle() {
        assert_eq!(raevyx_ai_pitch_target([1.0, -0.02, 0.0], false), 0.0);
        let shallow = raevyx_ai_pitch_target([1.0, -0.02, 0.0], true);
        let steep = raevyx_ai_pitch_target([1.0, -1.0, 0.0], true);
        assert!((shallow.to_degrees() + 24.0).abs() < 1e-6);
        assert!((steep.to_degrees() + 45.0).abs() < 1e-6);
    }

    #[test]
    fn raevyx_banks_only_in_active_non_hovering_flight() {
        let mut bank = FlightBank::default();
        bank.tick(raevyx_bank_active(false, true, false, false), false, 170.0);
        bank.tick(raevyx_bank_active(false, true, false, false), false, -170.0);
        assert!((bank.angle - 10.56).abs() < 1e-6);
        assert_eq!(bank.previous_angle, 0.0);
        bank.tick(true, true, -170.0);
        assert!((bank.previous_angle - 10.56).abs() < 1e-6);
        assert!((bank.angle - 4.752).abs() < 1e-6);
        for (grounded, flying, landing, hovering) in [
            (true, true, false, false),
            (false, false, false, false),
            (false, true, true, false),
            (false, true, false, true),
        ] {
            bank.tick(
                raevyx_bank_active(grounded, flying, landing, hovering),
                false,
                0.0,
            );
            assert_eq!(bank.angle, 0.0);
            assert_eq!(bank.previous_angle, 0.0);
        }
    }

    #[test]
    fn flex_respects_action_state_and_source_timers() {
        let mut c = Combat::default();
        assert!(!c.start_flex(10, true));
        assert!(c.abilities.start_fire(1, 1));
        assert!(!c.start_flex(10, false));
        c.abilities.stop_fire(10);
        assert!(c.start_flex(10, false));
        assert_eq!(c.flex_until, 79);
        assert_eq!(c.flex_cooldown, 130);
        assert!(!c.start_flex(129, false));
        assert!(c.start_flex(130, false));
    }

    #[test]
    fn sweep_releases_stale_combat_and_retains_active_state() {
        *COMBAT.lock().unwrap() = Some(HashMap::from([
            (
                1,
                Combat {
                    seen: 200,
                    ..Combat::default()
                },
            ),
            (
                2,
                Combat {
                    seen: 599,
                    decision: 6,
                    ..Combat::default()
                },
            ),
        ]));
        sweep(599);
        assert_eq!(COMBAT.lock().unwrap().as_ref().unwrap().len(), 2);
        sweep(600);
        {
            let all = COMBAT.lock().unwrap();
            let all = all.as_ref().unwrap();
            assert!(!all.contains_key(&1));
            assert_eq!(all[&2].decision, 6);
        }
        sweep(1000);
        assert!(COMBAT.lock().unwrap().as_ref().unwrap().is_empty());
    }

    #[test]
    fn facing_and_wrap() {
        // Yaw 0 looks along +z.
        assert!(facing(0.0, 0.0, 5.0, CLOSE_FACING_DOT));
        assert!(!facing(0.0, 0.0, -5.0, CLOSE_FACING_DOT));
        assert!(!facing(0.0, 5.0, 0.0, CLOSE_FACING_DOT));
        assert!(facing(-90.0, 5.0, 0.0, CLOSE_FACING_DOT));
        assert_eq!(wrap(350.0), -10.0);
        assert_eq!(wrap(-190.0), 170.0);
    }
}
