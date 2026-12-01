//! Cindervane retaliation, attack selection and navigation.
pub(crate) mod air;
mod cinder_air;
pub(crate) use cinder_air::FlightPhase;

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
const TURN_RANGE: f64 = 6.25;
const CLOSE_FACING_DOT: f64 = 0.35;
const DECISION_INTERVAL: u64 = 6;
const TURN_DEGREES: f32 = 12.0;
/// How often a chase re-paths to where the target is now.
const REPATH_TICKS: i32 = 5;

#[derive(Default)]
struct Combat {
    seen: u64,
    /// The last `getLastHurtByMobTimestamp` acted on.
    last_hurt: Option<i32>,
    decision: u64,
    repath: i32,
    chase_commit: i32,
    previous_gap: Option<f64>,
    goal_running: bool,
    abilities: Abilities,
    slash_mode: bool,
    flex_until: u64,
    flex_cooldown: u64,
    air: cinder_air::Course,
}

impl Combat {
    fn start_ground_decisions(&mut self) {
        self.decision = 0;
        self.repath = 0;
        self.chase_commit = 12;
        self.previous_gap = None;
        self.abilities.reset_decision_history();
    }

    fn ground_chase_committed(&mut self, gap: f64, visible: bool, opening: bool) -> bool {
        if !visible {
            self.chase_commit = self.chase_commit.max(18);
            return true;
        }
        if gap > TURN_RANGE {
            if opening {
                self.chase_commit = self.chase_commit.max(18);
            }
            if self.chase_commit > 0 {
                self.chase_commit -= 1;
                return true;
            }
        }
        false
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
    if kind == Some("saintsdragons:raevyx") && crate::combat_raevyx::immune(mob, damage_type) {
        return false;
    }
    if kind == Some("saintsdragons:ignivorus") && crate::combat_ignivorus::immune(mob, damage_type)
    {
        if IMMUNE.contains(&damage_type)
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
            Some("saintsdragons:ignivorus" | "saintsdragons:raevyx") => {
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
        && !matches!(
            damage_type,
            "minecraft:out_of_world" | "minecraft:generic_kill"
        )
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
        && !matches!(
            damage_type,
            "minecraft:out_of_world" | "minecraft:generic_kill"
        )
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
    if kind == crate::ivy::KIND && !crate::ivy::hurt(world, mob, damage_type, amount) {
        return false;
    }
    let immune = (kind == crate::CINDERVANE && IMMUNE.contains(&damage_type))
        || (damage_type == "minecraft:fall"
            && kind
                .strip_prefix("saintsdragons:")
                .and_then(crate::swarm::damage)
                .is_some());
    if immune
        && damage_type != "minecraft:fall"
        && let Some(mobs) = MOBS.get()
    {
        mobs.set_on_fire(mob, 0);
    }
    !immune
}

/// Projectile evidence precedes native invulnerability and cooldown checks.
pub fn damage_observed(world: World<'_>, mob: Entity<'_>, damage_type: &str, _amount: f32) {
    if let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(mob))
        && is_dragon(kind)
        && mob.flags() & ENTITY_ALIVE != 0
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
    crate::hunger::hit(world, mob);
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
            "saintsdragons:gameplay/dragon_drops/volitans_hit"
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

fn damage_tag(damage_type: &str, tag: &str) -> bool {
    crate::TAGS
        .get()
        .is_some_and(|tags| tags.contains("minecraft:damage_type", tag, damage_type))
        || (tag == "minecraft:bypasses_invulnerability"
            && matches!(
                damage_type,
                "minecraft:out_of_world" | "minecraft:generic_kill"
            ))
}

fn is_dragon(kind: &str) -> bool {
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
                e.is_projectile() == Some(true) && e.projectile_owner().is_some_and(rider)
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
        id >= 0 && entities.with_entity(world, id, |e| e.type_id() == name) == Some(true)
    };
    match kind {
        "saintsdragons:nulljaw" => is_type(direct, "minecraft:shulker_bullet"),
        "saintsdragons:volitans" => {
            is_type(causing, "minecraft:pufferfish") || is_type(direct, "minecraft:pufferfish")
        }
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
            ai.set_target(world, mob, None);
        }
        return false;
    }
    let usable = |id| {
        entities
            .with_entity(world, id, |target| {
                !abilities::impact_ally(world, mob, target)
                    && (abilities::enemy(world, mob, target) || holding(mob, id))
            })
            .unwrap_or(false)
    };
    if let Some(target) = ai.target(mob) {
        let kept = usable(target)
            && locate(world, target)
                .is_some_and(|(at, _)| distance(at, view.position) <= FOLLOW_RANGE);
        if !kept {
            ai.set_target(world, mob, None);
        }
    }
    if crate::taming::order_name(mob) != "stay"
        && let Some(id) = crate::senses::owner_target(world, mob, true, usable)
            .or_else(|| crate::senses::owner_attack(world, mob, usable))
    {
        ai.set_target(world, mob, Some(id));
        return false;
    }
    if let Some((protecting, threat)) = crate::cindervane_wild::defend(world, mob) {
        if let Some(threat) = threat.filter(|&id| usable(id)) {
            ai.set_target(world, mob, Some(threat));
            return false;
        }
        if protecting {
            ai.set_target(world, mob, None);
            return false;
        }
    }
    if !crate::taming::is_tamed(mob) && crate::cindervane_wild::protecting(mob.id()) {
        return false;
    }
    if let Some((attacker, timestamp)) = ai.last_hurt_by(mob) {
        let new = with_combat(mob, |c| c.last_hurt.replace(timestamp) != Some(timestamp));
        if new && usable(attacker) {
            ai.set_target(world, mob, Some(attacker));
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
                c.goal_running = true;
                c.start_ground_decisions();
            });
            false
        }
        goal_phase::STOP => {
            let flying = with_combat(mob, |c| {
                c.goal_running = false;
                std::mem::take(&mut c.air).active()
            });
            if flying {
                finish_air(world, mob, !in_range);
            }
            let mut attacks = with_combat(mob, |c| std::mem::take(&mut c.abilities));
            attacks.stop_ai_goal(moddedmc_api::tick_count(), flying);
            with_combat(mob, |c| c.abilities = attacks);
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            with_combat(mob, |c| c.goal_running = true);
            tick(world, mob, view.position, view.yaw, target);
            false
        }
        _ => false,
    }
}

type Located = (i32, ([f64; 3], f64));

/// DragonAirCombatHelper requests a ground transition when the air goal
/// loses its target. Hand movement to the existing released-flight landing
/// goal, which searches for a dry site and yields to higher-priority goals.
fn finish_air(world: World<'_>, mob: Entity<'_>, target_lost: bool) {
    air::stop(mob);
    crate::landing::forget(mob.id());
    if !target_lost {
        return;
    }
    if let Some(ai) = MOB_AI.get() {
        ai.set_target(world, mob, None);
    }
    if crate::senses::free(mob)
        && !crate::senses::rescue_active(mob.id())
        && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER == 0
        && mob
            .view()
            .is_some_and(|v| !v.on_ground && !air::water(world, v.position))
    {
        crate::flight::released(mob);
    }
}

fn tick(world: World<'_>, mob: Entity<'_>, position: [f64; 3], yaw: f32, target: Option<Located>) {
    let Some(ai) = MOB_AI.get() else { return };
    let mut attacks = with_combat(mob, |c| std::mem::take(&mut c.abilities));
    if attacks.rider_attack() {
        with_combat(mob, |c| c.abilities = attacks);
        return;
    }
    let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 || air::water(world, position);
    let now = moddedmc_api::tick_count();
    let target = target.filter(|(_, (at, _))| distance(*at, position) <= FOLLOW_RANGE);
    if wet || target.is_none() {
        attacks.end_ai_fire(now);
    }
    // The airborne behaviour force-ends its committed ability when the
    // flight medium is lost. Do this before the busy fast path can hover
    // a grounded or submerged carrier.
    let grounded = mob.view().is_some_and(|v| v.on_ground);
    let target_lost = target.is_none();
    let stop_air = with_combat(mob, |c| {
        if c.air.active() && (wet || target_lost || (grounded && attacks.busy())) {
            c.air = Default::default();
            c.start_ground_decisions();
            true
        } else {
            false
        }
    });
    if stop_air {
        attacks.stop_ai_goal(now, true);
        attacks.reset_decision_history();
        finish_air(world, mob, target_lost);
        with_combat(mob, |c| c.abilities = attacks);
        return;
    }
    if target.is_some_and(|(id, _)| bite_only_prey(world, mob, id)) {
        let was_busy = attacks.busy();
        attacks.enforce_prey_bite(now);
        if was_busy && !attacks.busy() {
            with_combat(mob, |c| {
                c.chase_commit = c.chase_commit.max(8);
                c.air.attack_finished(now);
            });
        }
    }
    if attacks.busy() {
        let mut course_owns_movement = false;
        if let Some((id, (at, width))) = target {
            ai.look_at(mob, [at[0], at[1] + 1.0, at[2]]);
            let gap = (distance(at, position) - (WIDTH + width) * 0.5).max(0.0);
            let airborne = with_combat(mob, |c| {
                let airborne = c.air.active();
                if !airborne {
                    c.previous_gap = Some(gap);
                }
                airborne
            });
            let target_surface =
                airborne && crate::combat_volitans::water::anchor(world, id).is_some_and(|a| a.wet);
            course_owns_movement = with_combat(mob, |c| c.air.busy_uses_course(target_surface));
            if !course_owns_movement && attacks.fire_active() {
                let visible = ENTITIES
                    .get()
                    .and_then(|entities| entities.with_entity(world, id, |e| e.body()).flatten())
                    .is_some_and(|body| {
                        let center = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5);
                        let origin = mob.body().map_or(position, |b| {
                            std::array::from_fn(|i| (b.min[i] + b.max[i]) * 0.5)
                        });
                        world
                            .raycast(origin, center, Some(mob.id()))
                            .is_some_and(|(block, _)| block.is_none())
                    });
                attacks.update_ai_fire(now, gap, visible, wet, airborne);
            }
        }
        attacks.tick_attack(world, mob);
        with_combat(mob, |c| {
            if !attacks.busy() {
                c.chase_commit = c.chase_commit.max(8);
                c.air.attack_finished(moddedmc_api::tick_count());
            }
        });
        if !course_owns_movement {
            with_combat(mob, |c| c.abilities = attacks);
            ai.stop(mob);
            if with_combat(mob, |c| c.air.active()) {
                air::hold(mob);
            }
            return;
        }
        // Surface entry, exit and accepted landings are dispatched before
        // the ordinary committed-attack hold, including on retarget.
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
        let was_air = course.active();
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
            if was_air && !c.air.active() {
                c.start_ground_decisions();
            }
        });
        if handled {
            return;
        }
    }
    if with_combat(mob, |c| c.abilities.busy()) {
        ai.stop(mob);
        return;
    }
    let prey = bite_only_prey(world, mob, target);
    let target_speed = motion[0].hypot(motion[2]);
    let horizontal = dx.hypot(dz);
    let away_speed = if horizontal > 1e-3 {
        (motion[0] * dx + motion[2] * dz) / horizontal
    } else {
        0.0
    };
    let opening = with_combat(mob, |c| {
        let gap_delta = c.previous_gap.replace(gap).map_or(0.0, |old| gap - old);
        gap_delta > 0.08 || away_speed > 0.16
    });
    let mut attack_yaw = yaw;
    if !prey && visible && gap <= TURN_RANGE && dx * dx + dz * dz > 1.0e-6 {
        let toward = dz.atan2(dx).to_degrees() as f32 - 90.0;
        let turned = yaw + (wrap(toward - yaw)).clamp(-TURN_DEGREES, TURN_DEGREES);
        attack_yaw = turned;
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
        !wet && !prey && c.abilities.ground_fire(now, gap, nearby_enemies)
    });
    if fire_started {
        crate::audio::fire_body_start(world, mob);
        return;
    }
    if wet {
        return;
    }
    // Stance activation and prey handling precede ordinary chase commitment.
    if !prey && with_combat(mob, |c| c.ground_chase_committed(gap, visible, opening)) {
        return;
    }
    if !visible {
        return;
    }
    let decide = with_combat(mob, |c| {
        if now < c.decision || !c.abilities.ai_ready(now) {
            return false;
        }
        if !prey {
            c.decision = now + DECISION_INTERVAL;
        }
        true
    });
    if !decide {
        return;
    }
    let started = with_combat(mob, |c| {
        if prey {
            return c.abilities.ground_prey_bite(now, target, gap);
        }
        c.abilities.choose(
            now,
            target,
            CombatSnapshot {
                gap,
                facing: facing(
                    attack_yaw,
                    dx,
                    dz,
                    if gap >= 8.0 { 0.55 } else { CLOSE_FACING_DOT },
                ),
                away_speed,
                target_speed,
                nearby_enemies,
                health_ratio,
            },
        )
    });
    if started {
        if let Some(attack) = active_attack(mob) {
            crate::audio::attack(world, mob, attack);
        }
        ai.stop(mob);
    } else if !prey && gap > TURN_RANGE {
        with_combat(mob, |c| c.chase_commit = c.chase_commit.max(6));
    }
}

fn bite_only_prey(world: World<'_>, mob: Entity<'_>, target: i32) -> bool {
    crate::hunt::active(mob.id())
        && MOB_AI
            .get()
            .and_then(|ai| ai.last_hurt_by(mob))
            .is_none_or(|(attacker, _)| attacker != target)
        && ENTITIES
            .get()
            .and_then(|e| {
                e.with_entity(world, target, |t| {
                    crate::hunt::prey_type("cindervane", t.type_id())
                })
            })
            .unwrap_or(false)
}

pub fn ambient(world: World<'_>, mob: Entity<'_>) {
    let rider = controlling_rider(world, mob);
    let mut abilities = with_combat(mob, |c| std::mem::take(&mut c.abilities));
    // Fire Body must stop in water even if the combat goal is between ticks.
    if !abilities.fire_active()
        || mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
        || mob.view().is_some_and(|v| air::water(world, v.position))
    {
        abilities.end_ai_fire(moddedmc_api::tick_count());
    }
    abilities.rider_tick(world, mob, rider);
    // Ground behavior shutdown does not end an entity-owned primary ability.
    // Continue its outputs even when another movement goal owns this tick.
    if abilities.busy() && !abilities.rider_attack() && !with_combat(mob, |c| c.goal_running) {
        if let Some(target) = MOB_AI.get().and_then(|ai| ai.target(mob))
            && bite_only_prey(world, mob, target)
        {
            abilities.enforce_prey_bite(moddedmc_api::tick_count());
        }
        abilities.tick_attack(world, mob);
    }
    crate::audio::fire_body_loop(world, mob, abilities.fire_active());
    with_combat(mob, |c| {
        c.abilities = abilities;
        if mob.view().is_some_and(|v| !v.on_ground) {
            c.slash_mode = false;
        }
    });
    let (mut shots, fire) = with_combat(mob, |c| c.abilities.take_effects());
    if shots.is_empty() && !fire {
        return;
    }
    abilities::effects(world, mob, &mut shots, fire);
    with_combat(mob, |c| c.abilities.keep_shots(shots));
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
            && !world
                .fluid_id(crate::flight::cell(view.position))
                .is_some_and(|f| f.ends_with("water"))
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
        if view.on_ground
            && !world
                .fluid_id(crate::flight::cell(view.position))
                .is_some_and(|f| f.ends_with("water"))
            && crate::roost::sleep_clip(mob.id()).is_none()
            && with_combat(mob, |c| {
                if c.abilities.busy() || now < c.flex_cooldown {
                    return false;
                }
                c.flex_until = now + 69;
                c.flex_cooldown = now + 120;
                true
            })
        {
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
    if attack == Attack::SlashGrab && !view.on_ground {
        return;
    }
    if with_combat(mob, |c| c.abilities.start_rider(now, player.id(), attack)) {
        crate::audio::attack(world, mob, attack);
    }
}

pub fn flexing(mob: Entity<'_>) -> bool {
    with_combat(mob, |c| moddedmc_api::tick_count() < c.flex_until)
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

pub(crate) fn flight_phase(mob: Entity<'_>) -> Option<FlightPhase> {
    with_combat(mob, |c| c.air.phase(moddedmc_api::tick_count()))
}

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let all = COMBAT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(c) = all.as_ref().and_then(|all| all.get(&mob.id())) else {
        return serde_json::Value::Null;
    };
    let mut value = c.abilities.debug_snapshot(moddedmc_api::tick_count());
    value["decision"] = serde_json::json!(c.decision.saturating_sub(moddedmc_api::tick_count()));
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

    #[test]
    fn ground_chase_only_counts_down_on_visible_distant_chase() {
        let mut state = Combat::default();
        state.start_ground_decisions();
        assert_eq!(state.chase_commit, 12);
        assert!(state.ground_chase_committed(9.0, false, false));
        assert_eq!(state.chase_commit, 18);
        assert!(!state.ground_chase_committed(3.0, true, true));
        assert_eq!(state.chase_commit, 18);
        assert!(state.ground_chase_committed(9.0, true, true));
        assert_eq!(state.chase_commit, 17);
        for _ in 0..17 {
            assert!(state.ground_chase_committed(9.0, true, false));
        }
        assert!(!state.ground_chase_committed(9.0, true, false));
    }
}
