//! 0.9.88 `DragonTamingStunComponent`: Atroxiia, Ignivorus, Raevyx and Volitans are tamed by
//! weakening them to their stun health and feeding them while they are held down.

use moddedmc_api::{
    abi::EntityBody,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::Entity,
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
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

fn profile(kind: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|profile| profile.kind == kind)
}

pub fn uses_stun(species: &str) -> bool {
    profile(&format!("saintsdragons:{species}")).is_some()
}

pub(crate) fn taming_stunned(mob: Entity<'_>) -> bool {
    Stun::load(mob).is_some()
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

// In 1.0.0c only tamed Atroxiia captures the food before payment.
// The other adult handlers inspect the remaining stack, which may be empty.
fn adult_food<'a>(kind: &str, tamed: bool, item: &'a str, remaining: u32) -> &'a str {
    if remaining == 0 && !(tamed && kind == "saintsdragons:atroxiia") {
        ""
    } else {
        item
    }
}

fn adult_heal(profile: &Profile, food: &str) -> f32 {
    let (normal, hearty, beef) = profile.heals;
    match food {
        taming::HEARTY_MEAL => hearty,
        "minecraft:beef" => beef,
        _ => normal,
    }
}

/// The interaction handlers' food branch for the stun species. None leaves the click to the
/// shared handling.
pub fn feed(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    let profile = profile(mobs.kind(mob)?)?;
    if !TAGS.get()?.contains("item", profile.foods, item) {
        return None;
    }
    // Taming dispatches juvenile care to baby::interact before this adult handler.
    if crate::eggs::is_juvenile(mob) {
        return None;
    }
    let (health, max) = mobs.health(mob)?;
    let tamed = taming::is_tamed(mob);
    let volitans = profile.kind == "saintsdragons:volitans";
    let ignivorus = profile.kind == "saintsdragons:ignivorus";
    let atroxiia = profile.kind == "saintsdragons:atroxiia";
    let raevyx = profile.kind == "saintsdragons:raevyx";
    if tamed && (click.sneaking || mobs.game_mode(player) == Some(3)) {
        return None;
    }
    let legacy = crate::dragon_config::legacy_taming(profile.kind);
    let stun = Stun::load(mob);
    if !tamed && !legacy && stun.is_some_and(|stun| !stun.awaiting) {
        mobs.message(player, &text(profile.dazed, profile.display), true);
        return Some(UseResult::Consume);
    }
    if !crate::baby::start_eating(mob, 0) {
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
    if !crate::baby::start_eating(mob, cooldown) {
        return Some(UseResult::Consume);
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
        let heal = adult_heal(profile, food);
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
        let heal = adult_heal(profile, food);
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
mod food_tests {
    use super::*;

    #[test]
    fn adult_food_payment_order() {
        let meal = taming::HEARTY_MEAL;
        for kind in [
            "saintsdragons:ignivorus",
            "saintsdragons:volitans",
            "saintsdragons:raevyx",
        ] {
            for tamed in [false, true] {
                assert_eq!(adult_food(kind, tamed, meal, 0), "");
                // Two Survival items or one Creative item leave a meal.
                assert_eq!(adult_food(kind, tamed, meal, 1), meal);
            }
        }
        let atroxiia = "saintsdragons:atroxiia";
        assert_eq!(adult_food(atroxiia, false, meal, 0), "");
        assert_eq!(adult_food(atroxiia, true, meal, 0), meal);
    }

    #[test]
    fn adult_special_food_uses_remaining_stack_for_heal_and_taming() {
        let meal = taming::HEARTY_MEAL;
        for (kind, item, special_heal, special_chance, base_chance) in [
            (
                "saintsdragons:ignivorus",
                "minecraft:beef",
                16.0,
                20.0,
                14.2857,
            ),
            ("saintsdragons:ignivorus", meal, 30.0, 25.0, 14.2857),
            ("saintsdragons:volitans", meal, 28.0, 30.0, 20.0),
        ] {
            let p = profile(kind).unwrap();
            let last = adult_food(kind, true, item, 0);
            let more = adult_food(kind, true, item, 1);
            assert!((adult_heal(p, last) - 10.0).abs() < f32::EPSILON);
            assert!((adult_heal(p, more) - special_heal).abs() < f32::EPSILON);
            let last = adult_food(kind, false, item, 0);
            let more = adult_food(kind, false, item, 1);
            assert!((chance(p, last) - base_chance).abs() < 1e-8);
            assert!((chance(p, more) - special_chance).abs() < 1e-8);
        }
    }
}
