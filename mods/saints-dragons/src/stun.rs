//! 0.9.88 `DragonTamingStunComponent`: Atroxiia, Ignivorus, Raevyx and Volitans are tamed by
//! weakening them to their stun health and feeding them while they are held down.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    abi::EntityBody,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::Entity,
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOB_HEALTH, MOBS, TAGS, ai::random, taming};

pub const GOAL: u64 = 12;
const HOLD_TICKS: u64 = 20 * 30;

/// One species' `dragon_attributes` taming values, feeding cooldowns and messages.
struct Profile {
    kind: &'static str,
    display: &'static str,
    foods: &'static str,
    stun_health: f32,
    base: f64,
    hearty: f64,
    /// Food-specific taming chances in percent.
    chances: &'static [(&'static str, f64)],
    /// Untamed and tamed `setFeedingCooldown` ticks.
    cooldowns: (u64, u64),
    /// Tamed heal for ordinary food, hearty meals and raw beef.
    heals: (f32, f32, f32),
    still_eating: &'static str,
    dazed: &'static str,
    weakened: &'static str,
    failed: &'static str,
    timeout: &'static str,
}

const PROFILES: [Profile; 4] = [
    Profile {
        kind: "saintsdragons:raevyx",
        display: "Raevyx",
        foods: "saintsdragons:foods/raevyx",
        stun_health: 60.0,
        base: 20.0,
        hearty: 33.3333,
        chances: &[("minecraft:mutton", 20.0), ("minecraft:porkchop", 20.0)],
        cooldowns: (61, 22),
        heals: (10.0, 28.0, 10.0),
        still_eating: "%s is still eating...",
        dazed: "%s is still dazed from the fight...",
        weakened: "%s is too strong! Weaken it to %s HP first.",
        failed: "%s rejected you, but seems willing to try again...",
        timeout: "You took too long to decide. %s has recovered and resumed combat.",
    },
    Profile {
        kind: "saintsdragons:ignivorus",
        display: "Ignivorus",
        foods: "saintsdragons:foods/ignivorus",
        stun_health: 100.0,
        base: 14.2857,
        hearty: 25.0,
        chances: &[
            ("minecraft:beef", 20.0),
            ("minecraft:mutton", 14.2857),
            ("minecraft:porkchop", 14.2857),
        ],
        cooldowns: (20, 23),
        heals: (10.0, 30.0, 16.0),
        still_eating: "%s is still chewing!",
        dazed: "%s is exhausted from battle...",
        weakened: "%s burns too hot! Weaken it to %s HP first.",
        failed: "%s's pride won't let it submit... yet.",
        timeout: "You hesitated too long. %s reignites and returns to battle!",
    },
    Profile {
        kind: "saintsdragons:volitans",
        display: "Volitans",
        foods: "saintsdragons:foods/volitans",
        stun_health: 60.0,
        base: 20.0,
        hearty: 30.0,
        chances: &[],
        cooldowns: (61, 24),
        heals: (10.0, 28.0, 10.0),
        still_eating: "%s is still eating...",
        dazed: "%s is stunned but not ready to be fed yet.",
        weakened: "%s must be weakened to %s HP before it can be fed.",
        failed: "%s resists your attempt and regains its will to fight.",
        timeout: "%s recovers and slips back into a hostile state.",
    },
    Profile {
        kind: "saintsdragons:atroxiia",
        display: "Atroxiia",
        foods: "saintsdragons:foods/atroxiia",
        stun_health: 60.0,
        base: 20.0,
        hearty: 33.3333,
        chances: &[],
        cooldowns: (40, 40),
        heals: (10.0, 28.0, 10.0),
        still_eating: "%s is still eating...",
        dazed: "%s is still reeling from the battle...",
        weakened: "%s remains defiant! Weaken it to %s HP first.",
        failed: "%s rejects your offer and gathers its strength again.",
        timeout: "%s recovers from the fight and rises again.",
    },
];

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Stun {
    /// Held down and waiting for food, otherwise recovering after a feed.
    awaiting: bool,
    remaining: i32,
    /// Health a failed feed restores, or 0.
    target: f32,
}

const DATA: &str = "saintsdragons:taming_stun";
const VOLITANS_FAILURES: &str = "saintsdragons:volitans_taming_failures";
const IGNIVORUS_FAILURES: &str = "saintsdragons:ignivorus_taming_failures";
const ATROXIIA_FAILURES: &str = "saintsdragons:atroxiia_taming_failures";
const RAEVYX_FAILURES: &str = "saintsdragons:raevyx_taming_failures";

#[derive(Default, Deserialize, Serialize)]
struct VolitansFailures {
    count: i32,
}

fn record_volitans_failure(mob: Entity<'_>) {
    record_failure(mob, VOLITANS_FAILURES);
}

fn record_failure(mob: Entity<'_>, key: &str) {
    let mut failures: VolitansFailures = mob
        .data(key)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default();
    failures.count = failures.count.saturating_add(1);
    if let Ok(bytes) = fastnbt::to_bytes(&failures) {
        mob.set_data(key, &bytes);
    }
}

impl Stun {
    fn load(mob: Entity<'_>) -> Option<Self> {
        mob.data(DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
    }

    fn save(self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(&self) {
            mob.set_data(DATA, &bytes);
        }
    }
}

#[derive(Default)]
struct State {
    fed: HashMap<i32, u64>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default())
}

fn profile(kind: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|profile| profile.kind == kind)
}

pub fn uses_stun(species: &str) -> bool {
    profile(&format!("saintsdragons:{species}")).is_some()
}

pub(crate) fn volitans_stunned(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:volitans")
        && Stun::load(mob).is_some()
}

pub(crate) fn ignivorus_stunned(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:ignivorus")
        && Stun::load(mob).is_some()
}

pub(crate) fn atroxiia_stunned(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:atroxiia")
        && Stun::load(mob).is_some()
}

pub(crate) fn raevyx_stunned(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:raevyx")
        && Stun::load(mob).is_some()
}

fn text(template: &str, name: &str) -> String {
    template.replacen("%s", name, 1)
}

/// The species profile and health of an untamed adult that can be stunned.
fn wild(mob: Entity<'_>) -> Option<(&'static Profile, f32, f32)> {
    let mobs = MOBS.get()?;
    let profile = profile(mobs.kind(mob)?)?;
    let (health, max) = mobs.health(mob)?;
    (health > 0.0
        && !taming::is_tamed(mob)
        && !crate::eggs::is_juvenile(mob)
        && !crate::dragon_config::legacy_taming(profile.kind))
    .then_some((profile, health, max))
}

fn threshold(profile: &Profile, max: f32) -> f32 {
    let fallback = if matches!(
        profile.kind,
        "saintsdragons:ignivorus" | "saintsdragons:raevyx"
    ) {
        max / 3.0
    } else {
        profile.stun_health
    };
    (crate::dragon_config::extra(profile.kind, "taming_stun_health", f64::from(fallback)) as f32)
        .clamp(0.0, max)
}

pub fn forget(id: i32) {
    with(|state| state.fed.remove(&id));
}

fn clear_stun(mob: Entity<'_>) {
    // Java clears taming recovery independently of the feeding cooldown.
    mob.set_data(DATA, &[]);
}

/// `tryEnterHoldStateFromDamage`: a hit that would take the dragon past its stun health leaves
/// it at that health and holds it instead. False cancels the hit.
pub fn hurt(world: World<'_>, mob: Entity<'_>, damage_type: &str, amount: f32) -> bool {
    let Some(threshold) = hold_threshold(mob, damage_type, amount) else {
        return true;
    };
    if let Some(vitals) = MOB_HEALTH.get() {
        vitals.set(mob, threshold.max(1.0));
    }
    hold(world, mob);
    false
}

/// Atroxiia.hurt can enter the taming hold before DragonEntity.hurt records
/// projectile evidence. Keep the prediction and the actual hold gate identical.
pub(crate) fn hold_threshold(mob: Entity<'_>, damage_type: &str, amount: f32) -> Option<f32> {
    // `DamageTypeTags.BYPASSES_INVULNERABILITY`.
    if amount <= 0.0 || crate::combat::damage_tag(damage_type, "minecraft:bypasses_invulnerability")
    {
        return None;
    }
    let (profile, health, max) = wild(mob)?;
    let threshold = threshold(profile, max);
    (threshold > 0.0
        && health > threshold
        && health - amount <= threshold
        && Stun::load(mob).is_none())
    .then_some(threshold)
}

/// `enterHoldState`.
fn hold(world: World<'_>, mob: Entity<'_>) {
    Stun {
        awaiting: true,
        remaining: HOLD_TICKS as i32,
        target: 0.0,
    }
    .save(mob);
    crate::roost::wake(mob, true, 200);
    if MOBS.get().and_then(|m| m.kind(mob)) == Some("saintsdragons:volitans") {
        crate::combat_volitans::interrupt_for_stun(world, mob);
    }
    if ignivorus_stunned(mob) {
        crate::combat_ignivorus::interrupt_for_stun(world, mob);
    }
    if atroxiia_stunned(mob) {
        crate::combat_atroxiia::interrupt_for_stun(world, mob);
    }
    if raevyx_stunned(mob) {
        crate::combat_raevyx::interrupt_for_stun(world, mob);
    }
    lock(world, mob);
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        effects.play_sound(
            world,
            view.position,
            "minecraft:entity.arrow.hit_player",
            SOUND_NEUTRAL,
            1.5,
            0.8,
        );
    }
}

/// `ensureStunState`: no target, no path, no riders, and gravity back on.
fn lock(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(ai), Some(entities)) = (MOBS.get(), MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    ai.stop(mob);
    ai.set_target(world, mob, None);
    mobs.set_no_gravity(mob, false);
    for rider in mobs.passengers(mob) {
        entities.with_entity(world, rider, |rider| rider.stop_riding());
    }
}

/// `tickRecovery`, run once per loaded entity tick from the ambient goal.
pub fn update(world: World<'_>, mob: Entity<'_>) {
    let Some((profile, health, max)) = wild(mob) else {
        if Stun::load(mob).is_some() {
            clear_stun(mob);
        }
        return;
    };
    let Some(mut stun) = Stun::load(mob) else {
        if health <= threshold(profile, max) {
            hold(world, mob);
        }
        return;
    };
    if profile.kind == "saintsdragons:volitans" {
        lock(world, mob);
        crate::combat_volitans::ground_for_stun(mob);
    }
    if profile.kind == "saintsdragons:ignivorus" {
        lock(world, mob);
        crate::combat_ignivorus::ground_for_stun(mob);
    }
    if profile.kind == "saintsdragons:atroxiia" {
        lock(world, mob);
        crate::combat_atroxiia::ground_for_stun(world, mob);
    }
    if profile.kind == "saintsdragons:raevyx" {
        lock(world, mob);
        crate::combat_raevyx::ground_for_stun(world, mob);
    }
    stun.remaining = stun.remaining.saturating_sub(1).max(0);
    if stun.awaiting {
        if stun.remaining > 0 {
            stun.save(mob);
            return;
        }
        if let Some(vitals) = MOB_HEALTH.get() {
            vitals.set(mob, max);
        }
        notify(world, mob, &text(profile.timeout, profile.display));
        clear_stun(mob);
        return;
    }
    if stun.target > 0.0 && health + 0.5 < stun.target {
        let step = (max * 0.02).max(2.0);
        if let Some(mobs) = MOBS.get() {
            mobs.heal(mob, step.min(stun.target - health));
        }
        stun.save(mob);
        return;
    }
    if stun.remaining > 0 {
        stun.save(mob);
        return;
    }
    clear_stun(mob);
}

/// Java queries players intersecting the dragon's bounding box inflated by 32 blocks.
fn within_timeout_range(dragon: EntityBody, player: EntityBody) -> bool {
    (0..3).all(|i| player.max[i] > dragon.min[i] - 32.0 && player.min[i] < dragon.max[i] + 32.0)
}

fn notify(world: World<'_>, mob: Entity<'_>, message: &str) {
    let (Some(mobs), Some(entities), Some(body)) = (MOBS.get(), ENTITIES.get(), mob.body()) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if player
                .body()
                .is_some_and(|player_body| within_timeout_range(body, player_body))
            {
                mobs.message(player, message, true);
            }
        });
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            wild(mob).is_some() && Stun::load(mob).is_some()
        }
        goal_phase::START | goal_phase::TICK => {
            lock(world, mob);
            false
        }
        _ => false,
    }
}

/// A species' taming chance in percent for `item` and its untamed feeding cooldown.
pub fn taming_chance(kind: &str, item: &str) -> Option<(f64, u64)> {
    profile(kind).map(|profile| (chance(profile, item), profile.cooldowns.0))
}

fn chance(profile: &Profile, item: &str) -> f64 {
    if item == taming::HEARTY_MEAL {
        return crate::dragon_config::food_chance(profile.kind, "hearty", profile.hearty);
    }
    profile
        .chances
        .iter()
        .find(|(food, _)| *food == item)
        .map_or_else(
            || crate::dragon_config::food_chance(profile.kind, "base", profile.base),
            |(food, chance)| {
                crate::dragon_config::food_chance(
                    profile.kind,
                    food.trim_start_matches("minecraft:"),
                    *chance,
                )
            },
        )
}

// RaevyxInteractionHandler.java:72-94, 234-259 checks food after consumption, as does
// AtroxiiaInteractionHandler.java:78-97 for wild dragons (the tamed path at 256-258 checks before).
fn adult_food<'a>(kind: &str, tamed: bool, item: &'a str, remaining: u32) -> &'a str {
    let after = kind == "saintsdragons:raevyx" || (kind == "saintsdragons:atroxiia" && !tamed);
    if after && remaining == 0 { "" } else { item }
}

/// The interaction handlers' food branch for the stun species. None leaves the click to the
/// shared handling.
pub fn feed(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    let profile = profile(mobs.kind(mob)?)?;
    if !TAGS.get()?.contains("item", profile.foods, item) {
        return None;
    }
    // shortcut: baby food taming and growth are a separate mechanic; babies ignore food here.
    if crate::eggs::is_juvenile(mob) {
        return None;
    }
    let (health, max) = mobs.health(mob)?;
    let now = tick_count();
    let tamed = taming::is_tamed(mob);
    let volitans = profile.kind == "saintsdragons:volitans";
    let ignivorus = profile.kind == "saintsdragons:ignivorus";
    let atroxiia = profile.kind == "saintsdragons:atroxiia";
    let raevyx = profile.kind == "saintsdragons:raevyx";
    let shared_cooldown = volitans || ignivorus || atroxiia || raevyx;
    if shared_cooldown && tamed && (click.sneaking || mobs.game_mode(player) == Some(3)) {
        return None;
    }
    let legacy = crate::dragon_config::legacy_taming(profile.kind);
    let stun = Stun::load(mob);
    if !tamed && !legacy && stun.is_some_and(|stun| !stun.awaiting) {
        mobs.message(player, &text(profile.dazed, profile.display), true);
        return Some(UseResult::Consume);
    }
    let busy = with(|state| {
        state.fed.retain(|_, until| *until > now);
        state.fed.contains_key(&mob.id())
    });
    if (!volitans && !raevyx && busy) || (shared_cooldown && !crate::baby::start_eating(mob, 0)) {
        mobs.message(player, &text(profile.still_eating, profile.display), true);
        return Some(UseResult::Consume);
    }
    let threshold = threshold(profile, max);
    if !tamed && !legacy && stun.is_none() && health > threshold + 1.0 {
        let message = text(profile.weakened, profile.display).replacen(
            "%s",
            &format!("{}", threshold.round()),
            1,
        );
        mobs.message(player, &message, true);
        return Some(UseResult::Consume);
    }
    let cooldown = if tamed {
        profile.cooldowns.1
    } else {
        profile.cooldowns.0
    };
    if shared_cooldown && !crate::baby::start_eating(mob, cooldown) {
        return Some(UseResult::Consume);
    }
    if !volitans && !raevyx {
        with(|state| state.fed.insert(mob.id(), now + cooldown));
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    crate::audio::eat(click.world, mob, item);
    if ignivorus {
        crate::multipart::trigger(click.world, mob, "eat");
    }
    let food = adult_food(profile.kind, tamed, item, click.stack.count());
    let hearty = food == taming::HEARTY_MEAL;
    let hungry = crate::hunger::feed(mob, hearty);
    if tamed {
        if hearty && !atroxiia {
            mob.add_effect("minecraft:regeneration", 200, 1, false, true);
        }
        let (normal, hearty_heal, beef) = profile.heals;
        let heal = match food {
            taming::HEARTY_MEAL => hearty_heal,
            "minecraft:beef" => beef,
            _ => normal,
        };
        mobs.heal(mob, heal);
        if atroxiia || raevyx {
            taming::feed_particles(click.world, mob, false);
        }
        taming::feed_particles(click.world, mob, true);
        let message = if health + heal >= max {
            if hungry {
                "Feeding %s..."
            } else {
                "%s is fully healed!"
            }
        } else {
            "%s is being healed..."
        };
        mobs.message(player, &text(message, profile.display), true);
        return Some(UseResult::Success);
    }
    if legacy {
        clear_stun(mob);
        let (normal, hearty_heal, beef) = profile.heals;
        let heal = match food {
            taming::HEARTY_MEAL => hearty_heal,
            "minecraft:beef" => beef,
            _ => normal,
        };
        mobs.heal(mob, heal);
        if hearty {
            mob.add_effect("minecraft:regeneration", 200, 1, false, true);
        }
        let success = random(1_000_000) as f64 / 10_000.0 < chance(profile, food)
            && taming::tame(click.world, mob, mobs.uuid(player)?);
        taming::feed_particles(click.world, mob, success);
        if !success {
            mobs.message(player, &text(profile.failed, profile.display), true);
        }
        return Some(UseResult::Success);
    }
    // `enterStun`: the feed ends the hold and starts a short grace period.
    Stun {
        awaiting: false,
        remaining: 20,
        target: 0.0,
    }
    .save(mob);
    crate::roost::wake(mob, true, 200);
    if volitans {
        crate::combat_volitans::interrupt_for_stun(click.world, mob);
        lock(click.world, mob);
    }
    if ignivorus {
        crate::combat_ignivorus::interrupt_for_stun(click.world, mob);
        lock(click.world, mob);
    }
    if atroxiia {
        crate::combat_atroxiia::interrupt_for_stun(click.world, mob);
        lock(click.world, mob);
    }
    if raevyx {
        crate::combat_raevyx::interrupt_for_stun(click.world, mob);
        lock(click.world, mob);
    }
    let owner = mobs.uuid(player)?;
    let roll = random(1_000_000) as f64 / 10_000.0;
    if roll < chance(profile, food) && taming::tame(click.world, mob, owner) {
        clear_stun(mob);
        if volitans {
            mob.set_data(VOLITANS_FAILURES, &[]);
        }
        if ignivorus {
            mob.set_data(IGNIVORUS_FAILURES, &[]);
        }
        if atroxiia {
            mob.set_data(ATROXIIA_FAILURES, &[]);
        }
        if raevyx {
            mob.set_data(RAEVYX_FAILURES, &[]);
        }
        if hearty {
            mob.add_effect("minecraft:regeneration", 200, 1, false, true);
        }
        taming::feed_particles(click.world, mob, true);
    } else {
        // `setRecoveryTarget(getMaxHealth())`.
        if volitans {
            record_volitans_failure(mob);
        }
        if ignivorus {
            record_failure(mob, IGNIVORUS_FAILURES);
            crate::combat_ignivorus::reset_after_failed_taming(mob);
        }
        if atroxiia {
            record_failure(mob, ATROXIIA_FAILURES);
        }
        if raevyx {
            record_failure(mob, RAEVYX_FAILURES);
        }
        Stun {
            awaiting: false,
            remaining: 40,
            target: max,
        }
        .save(mob);
        taming::feed_particles(click.world, mob, false);
        mobs.message(player, &text(profile.failed, profile.display), true);
    }
    Some(UseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_range_intersects_inflated_dragon_body() {
        let dragon = EntityBody {
            min: [-4.0, 0.0, -4.0],
            max: [4.0, 6.0, 4.0],
            ..Default::default()
        };
        let player = EntityBody {
            min: [35.9, 37.0, -0.3],
            max: [36.5, 38.8, 0.3],
            ..Default::default()
        };
        assert!(within_timeout_range(dragon, player));
        assert!(!within_timeout_range(
            dragon,
            EntityBody {
                min: [36.0, 37.0, -0.3],
                ..player
            }
        ));
        assert!(!within_timeout_range(
            dragon,
            EntityBody {
                min: [-0.3, -34.0, -0.3],
                max: [0.3, -32.2, 0.3],
                ..Default::default()
            }
        ));
    }

    #[test]
    fn raevyx_taming_threshold_and_foods_match_release() {
        let p = profile("saintsdragons:raevyx").unwrap();
        assert_eq!(threshold(p, 180.0), 60.0);
        assert_eq!(threshold(p, 360.0), 120.0);
        assert_eq!(p.cooldowns, (61, 22));
        assert_eq!(p.heals, (10.0, 28.0, 10.0));
        let foods: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/saintsdragons/tags/item/foods/raevyx.json"
        ))
        .unwrap();
        assert_eq!(foods["values"].as_array().unwrap().len(), 5);
        for food in [
            "minecraft:cod",
            "minecraft:salmon",
            "minecraft:mutton",
            "minecraft:porkchop",
        ] {
            assert!(
                foods["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v.as_str() == Some(food))
            );
            assert_eq!(taming_chance(p.kind, food), Some((20.0, 61)));
        }
        assert_eq!(
            taming_chance(p.kind, taming::HEARTY_MEAL),
            Some((33.3333, 61))
        );
    }

    #[test]
    fn raevyx_adult_food_uses_remaining_stack() {
        let p = profile("saintsdragons:raevyx").unwrap();
        for (remaining, expected) in [(0, ""), (1, taming::HEARTY_MEAL), (2, taming::HEARTY_MEAL)] {
            let food = adult_food(p.kind, true, taming::HEARTY_MEAL, remaining);
            assert_eq!(food, expected);
            let expected_chance = if remaining == 0 { p.base } else { p.hearty };
            assert!((chance(p, food) - expected_chance).abs() < 1e-6);
        }
        assert_eq!(adult_food(p.kind, true, "minecraft:mutton", 0), "");
        assert_eq!(
            adult_food("saintsdragons:atroxiia", true, taming::HEARTY_MEAL, 0),
            taming::HEARTY_MEAL
        );
    }

    #[test]
    fn atroxiia_last_wild_hearty_meal_uses_base_taming_chance() {
        let kind = "saintsdragons:atroxiia";
        let p = profile(kind).unwrap();
        let item = taming::HEARTY_MEAL;
        assert_eq!(adult_food(kind, false, item, 0), "");
        assert_eq!(adult_food(kind, false, item, 1), item);
        assert!((chance(p, "") - chance(p, "minecraft:beef")).abs() < 1e-6);
        assert_eq!(adult_food(kind, true, item, 0), item);
        assert_eq!(adult_food("saintsdragons:volitans", false, item, 0), item);
    }

    #[test]
    fn volitans_failures_survive_save_independently_of_recovery() {
        let saved = VolitansFailures { count: 3 };
        let restored: VolitansFailures =
            fastnbt::from_bytes(&fastnbt::to_bytes(&saved).unwrap()).unwrap();
        assert_eq!(restored.count, 3);
    }

    #[test]
    fn recovery_nbt_preserves_remaining_grace_and_target() {
        let original = Stun {
            awaiting: false,
            remaining: 17,
            target: 180.0,
        };
        let recovered: Stun = fastnbt::from_bytes(&fastnbt::to_bytes(&original).unwrap()).unwrap();
        assert_eq!(
            (recovered.awaiting, recovered.remaining, recovered.target),
            (false, 17, 180.0)
        );
    }

    #[test]
    fn profiles_match_the_released_attributes() {
        let raevyx = profile("saintsdragons:raevyx").unwrap();
        assert_eq!(chance(raevyx, "minecraft:mutton"), 20.0);
        assert_eq!(chance(raevyx, "minecraft:cod"), 20.0);
        assert_eq!(chance(raevyx, taming::HEARTY_MEAL), 33.3333);
        let ignivorus = profile("saintsdragons:ignivorus").unwrap();
        assert_eq!(chance(ignivorus, "minecraft:beef"), 20.0);
        for food in [
            "minecraft:cod",
            "minecraft:salmon",
            "minecraft:mutton",
            "minecraft:porkchop",
        ] {
            assert_eq!(taming_chance(ignivorus.kind, food), Some((14.2857, 20)));
        }
        assert_eq!(
            taming_chance(ignivorus.kind, taming::HEARTY_MEAL),
            Some((25.0, 20))
        );
        assert_eq!(ignivorus.cooldowns, (20, 23));
        assert_eq!(ignivorus.heals, (10.0, 30.0, 16.0));
        // No resource provider in this test; the configured datapack threshold
        // remains 100, while the Java fallback follows max health.
        assert_eq!(threshold(ignivorus, 450.0), 150.0);
        assert_eq!(threshold(ignivorus, 60.0), 20.0);
        let volitans = profile("saintsdragons:volitans").unwrap();
        assert_eq!(threshold(volitans, 160.0), 60.0);
        for fish in [
            "minecraft:cod",
            "minecraft:salmon",
            "minecraft:pufferfish",
            "minecraft:tropical_fish",
        ] {
            assert_eq!(taming_chance(volitans.kind, fish), Some((20.0, 61)));
        }
        assert_eq!(
            taming_chance(volitans.kind, taming::HEARTY_MEAL),
            Some((30.0, 61))
        );
        assert_eq!(volitans.cooldowns.1, 24);
        let atroxiia = profile("saintsdragons:atroxiia").unwrap();
        assert_eq!(threshold(atroxiia, 200.0), 60.0);
        assert_eq!(threshold(atroxiia, 40.0), 40.0);
        assert_eq!(atroxiia.cooldowns, (40, 40));
        assert_eq!(atroxiia.heals, (10.0, 28.0, 10.0));
        let foods: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/saintsdragons/tags/item/foods/atroxiia.json"
        ))
        .unwrap();
        let foods = foods["values"].as_array().unwrap();
        assert_eq!(foods.len(), 7);
        for food in [
            "minecraft:beef",
            "minecraft:chicken",
            "minecraft:cod",
            "minecraft:mutton",
            "minecraft:porkchop",
            "minecraft:salmon",
        ] {
            assert!(foods.iter().any(|value| value.as_str() == Some(food)));
            assert_eq!(taming_chance(atroxiia.kind, food), Some((20.0, 40)));
        }
        assert!(
            foods
                .iter()
                .any(|value| value.as_str() == Some(taming::HEARTY_MEAL))
        );
        assert_eq!(
            taming_chance(atroxiia.kind, taming::HEARTY_MEAL),
            Some((33.3333, 40))
        );
        assert!(uses_stun("volitans") && uses_stun("atroxiia") && !uses_stun("cindervane"));
        assert_eq!(
            text(raevyx.weakened, "Raevyx").replacen("%s", "60", 1),
            "Raevyx is too strong! Weaken it to 60 HP first."
        );
    }
}
