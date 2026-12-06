//! 0.9.88 adult food taming and care for Nulljaw, Stegonaut and Varasuchus.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
};

use crate::{ENTITIES, MOB_AI, MOBS, TAGS, ai::random, taming};

pub const GOAL: u64 = 14;
const STEGONAUT: &str = "saintsdragons:stegonaut";
const NULLJAW: &str = "saintsdragons:nulljaw";
pub const VARASUCHUS: &str = "saintsdragons:varasuchus";
const VARASUCHUS_FOODS: &str = "saintsdragons:foods/varasuchus";
pub(crate) const VARASUCHUS_FEED_COOLDOWN: u64 = 50;
/// `WILD_RIDE_BUCK_DURATION_TICKS` and `WILD_RIDE_BUCK_COOLDOWN_TICKS`.
const RIDE_TICKS: u64 = 90;
const BUCK_COOLDOWN: u64 = 100;
/// `varasuchus.json` `taming_chance`, in percent.
const RODEO_CHANCE: f64 = 16.6667;

// Java does not write these fields to NBT. A loaded mounted wild ride starts again.
static RODEOS: LazyLock<Mutex<HashMap<i32, Rodeo>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, Default)]
struct Rodeo {
    /// Remaining ticks of the current mounted attempt.
    remaining: i32,
    cooldown: i32,
}

impl Rodeo {
    fn load(mob: Entity<'_>) -> Self {
        RODEOS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&mob.id())
            .copied()
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        let mut states = RODEOS.lock().unwrap_or_else(PoisonError::into_inner);
        if self.remaining == 0 && self.cooldown == 0 {
            states.remove(&mob.id());
        } else {
            states.insert(mob.id(), *self);
        }
    }

    fn clear_ride(&mut self) {
        self.remaining = 0;
    }

    fn tick_attempt(&mut self) -> bool {
        if self.remaining <= 0 {
            return false;
        }
        self.remaining -= 1;
        self.remaining == 0
    }
}

pub fn forget(id: i32) {
    RODEOS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub(crate) fn active(mob: Entity<'_>) -> bool {
    Rodeo::load(mob).remaining > 0
        && wild_adult(mob)
        && MOBS
            .get()
            .is_some_and(|mobs| !mobs.passengers(mob).is_empty())
}

pub(crate) fn ride_clip(wet: bool) -> &'static str {
    if wet {
        "thrashing_underwater"
    } else {
        "bucking"
    }
}

fn stop_ride_motion(mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    mob.reset_fall_distance();
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..EntityChange::default()
    });
}

fn start_ride(world: World<'_>, mob: Entity<'_>, state: &mut Rodeo) {
    state.remaining = RIDE_TICKS as i32;
    state.save(mob);
    stop_ride_motion(mob);
    if let Some(ai) = MOB_AI.get() {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let sound = if cfg!(feature = "original-assets") {
        "saintsdragons:varasuchus_bucking"
    } else {
        "minecraft:entity.ravager.roar"
    };
    crate::audio::moving(world, mob, sound, 1.0, 1.0);
}

fn mounted_rider(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let id = MOBS.get()?.passengers(mob).first().copied()?;
    ENTITIES.get()?.with_entity(world, id, |rider| {
        let flags = rider.flags();
        (rider
            .view()
            .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
            && flags & ENTITY_ALIVE != 0)
            .then_some(id)
    })?
}

/// Wild ride counters advance only while the entity is loaded.
pub fn tick_state(world: World<'_>, mob: Entity<'_>) {
    let mut state = Rodeo::load(mob);
    if !wild_adult(mob) || crate::dragon_config::legacy_taming(VARASUCHUS) {
        if state.remaining > 0 {
            stop_ride_motion(mob);
            if taming::is_tamed(mob) {
                taming::set_follow(mob);
            }
        }
        if state.remaining > 0 || state.cooldown > 0 {
            Rodeo::default().save(mob);
        }
        return;
    }
    if state.cooldown > 0 {
        state.cooldown -= 1;
        state.save(mob);
    }
    if let Some(rider) = mounted_rider(world, mob) {
        if state.remaining <= 0 {
            // Java also restarts an untamed ride if a loaded mount already has a rider.
            start_ride(world, mob, &mut state);
        }
        stop_ride_motion(mob);
        let finished = state.tick_attempt();
        state.save(mob);
        if let Some(entities) = ENTITIES.get() {
            entities.with_entity(world, rider, |rider| {
                crate::combat_varasuchus::rider_breathing(rider);
                rider.reset_fall_distance();
                if finished {
                    finish(world, mob, rider);
                }
            });
        }
    } else if state.remaining > 0 {
        stop_ride_motion(mob);
        state.clear_ride();
        state.save(mob);
    }
}

fn roll(percent: f64) -> bool {
    (random(1_000_000) as f64) / 10_000.0 < percent
}

fn wild_adult(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0 && !taming::is_tamed(mob) && !crate::eggs::is_juvenile(mob)
}

/// `VarasuchusInteractionHandler.handleUntamedInteraction`: all ordinary clicks
/// are refused during the existing roost's sleep and both transitions.
pub fn sleep_refusal(click: &UseMob<'_>) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    if mobs.kind(mob)? != VARASUCHUS
        || taming::is_tamed(mob)
        || crate::roost::sleep_clip(mob.id()).is_none()
    {
        return None;
    }
    let name = crate::binders::saved_name(mob).unwrap_or_else(|| "Varasuchus".to_owned());
    mobs.message(
        player,
        &format!("{name} is sleeping, wake it up to tame."),
        true,
    );
    Some(UseResult::Success)
}

fn feeding(
    hearty: bool,
    untamed: bool,
    health: f32,
    max: f32,
    hungry: bool,
) -> (f32, &'static str) {
    let heal = if hearty {
        35.0
    } else if untamed {
        5.0
    } else {
        10.0
    };
    let message = if health + heal < max {
        "Varasuchus is being healed..."
    } else if hungry {
        "Feeding Varasuchus..."
    } else {
        "Varasuchus is fully healed!"
    };
    (heal, message)
}

// VarasuchusInteractionHandler.java:75-95, 182-189: the Java handler
// inspects the held stack after consuming one item. An empty stack is air.
fn remaining_varasuchus_food(item: &str, remaining: u32) -> &str {
    if remaining == 0 { "" } else { item }
}

/// `VarasuchusInteractionHandler.handleFeeding` for a tamed adult.
/// Crouching with food belongs to breeding, and any non-spectator may feed.
pub fn feed(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    let kind = mobs.kind(mob)?;
    if matches!(kind, NULLJAW | STEGONAUT) {
        return feed_ground_pet(click, item, kind);
    }
    if mobs.kind(mob)? != VARASUCHUS
        || !taming::is_tamed(mob)
        || crate::eggs::is_juvenile(mob)
        || click.sneaking
        || mobs.game_mode(player) == Some(3)
        || !TAGS.get()?.contains("item", VARASUCHUS_FOODS, item)
    {
        return None;
    }
    let (health, max) = mobs.health(mob)?;
    if !crate::baby::start_eating(mob, VARASUCHUS_FEED_COOLDOWN) {
        mobs.message(player, "Varasuchus is still eating...", true);
        return Some(UseResult::Consume);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    crate::audio::eat(click.world, mob, item);
    let hearty = remaining_varasuchus_food(item, click.stack.count()) == taming::HEARTY_MEAL;
    let hungry = crate::hunger::feed(mob, hearty);
    let (heal, message) = feeding(hearty, false, health, max, hungry);
    mobs.heal(mob, heal);
    if hearty {
        mob.add_effect("minecraft:regeneration", 200, 1, false, true);
    }
    taming::feed_particles(click.world, mob, true);
    mobs.message(player, message, true);
    Some(UseResult::Success)
}

/// Nulljaw and Stegonaut use their own food, healing and cooldown rules.
fn feed_ground_pet(click: &mut UseMob<'_>, item: &str, kind: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    let species = kind.strip_prefix("saintsdragons:")?;
    if !taming::is_tamed(mob)
        || crate::eggs::is_juvenile(mob)
        || click.sneaking
        || mobs.game_mode(player) == Some(3)
        || (kind == NULLJAW && player.vehicle() == Some(mob.id()))
        || !TAGS
            .get()?
            .contains("item", &format!("saintsdragons:foods/{species}"), item)
    {
        return None;
    }
    let (health, max) = mobs.health(mob)?;
    let name = crate::binders::saved_name(mob)
        .unwrap_or_else(|| crate::roster::display(species).to_owned());
    if kind == NULLJAW && !crate::baby::start_eating(mob, 24) {
        mobs.message(player, &format!("{name} is still eating..."), true);
        return Some(UseResult::Consume);
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    crate::audio::eat(click.world, mob, item);
    let hearty = ground_pet_hearty(kind, item, click.stack.count());
    let heal = ground_pet_heal(kind, hearty);
    let hungry = crate::hunger::feed(mob, hearty);
    mobs.heal(mob, heal);
    if kind == STEGONAUT {
        taming::feed_particles(click.world, mob, false);
    }
    taming::feed_particles(click.world, mob, true);
    let message = if health + heal < max {
        format!("{name} is being healed...")
    } else if hungry {
        format!("Feeding {name}...")
    } else {
        format!("{name} is fully healed!")
    };
    mobs.message(player, &message, true);
    Some(UseResult::Success)
}

// StegonautInteractionHandler.handleFeeding checks the held stack after shrinking it.
fn ground_pet_hearty(kind: &str, item: &str, remaining: u32) -> bool {
    kind == STEGONAUT && item == taming::HEARTY_MEAL && remaining > 0
}

fn ground_pet_heal(kind: &str, hearty: bool) -> f32 {
    match (kind, hearty) {
        (STEGONAUT, true) => 18.0,
        (STEGONAUT, false) => 8.0,
        _ => 6.0,
    }
}

/// Stegonaut and Varasuchus clicks on a wild adult. None leaves the click to the other handlers.
pub fn interact(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    let (player, mob, mobs) = (click.player?, click.mob?, MOBS.get()?);
    let kind = mobs.kind(mob)?;
    if !wild_adult(mob) {
        return None;
    }
    if kind == NULLJAW
        && TAGS
            .get()?
            .contains("item", "saintsdragons:foods/nulljaw", item)
    {
        if !click.creative {
            click.stack.shrink(1);
        }
        crate::audio::eat(click.world, mob, item);
        let success = random(5) == 0 && taming::tame(click.world, mob, mobs.uuid(player)?);
        taming::feed_particles(click.world, mob, success);
        return Some(UseResult::Success);
    }
    if kind == STEGONAUT
        && TAGS
            .get()?
            .contains("item", "saintsdragons:foods/stegonaut", item)
    {
        // `StegonautInteractionHandler`: `taming_chance_base` and `_hearty` are both 100.
        if !click.creative {
            click.stack.shrink(1);
        }
        crate::audio::eat(click.world, mob, item);
        let chance = crate::dragon_config::food_chance(
            kind,
            if item == taming::HEARTY_MEAL {
                "hearty"
            } else {
                "base"
            },
            100.0,
        );
        let tamed = roll(chance) && taming::tame(click.world, mob, mobs.uuid(player)?);
        taming::feed_particles(click.world, mob, tamed);
        if tamed {
            mobs.message(player, "Stegonaut has been tamed!", true);
        }
        return Some(UseResult::Success);
    }
    if kind == VARASUCHUS {
        let legacy = crate::dragon_config::legacy_taming(kind);
        let (health, max) = mobs.health(mob)?;
        if TAGS.get()?.contains("item", VARASUCHUS_FOODS, item) && (legacy || health < max) {
            if !crate::baby::start_eating(mob, if legacy { 40 } else { VARASUCHUS_FEED_COOLDOWN }) {
                mobs.message(player, "Varasuchus is still eating...", true);
                return Some(UseResult::Consume);
            }
            if !click.creative {
                click.stack.shrink(1);
            }
            crate::audio::eat(click.world, mob, item);
            let remaining_food = remaining_varasuchus_food(item, click.stack.count());
            let hearty = remaining_food == taming::HEARTY_MEAL;
            let hungry = crate::hunger::feed(mob, hearty);
            let (heal, message) = feeding(hearty, true, health, max, hungry);
            mobs.heal(mob, heal);
            if hearty {
                mob.add_effect("minecraft:regeneration", 200, 1, false, true);
            }
            if legacy {
                let base = crate::dragon_config::extra(kind, "taming_chance", RODEO_CHANCE);
                let chance = match remaining_food {
                    taming::HEARTY_MEAL => (base * 2.0).min(100.0),
                    "minecraft:tropical_fish" => {
                        crate::dragon_config::food_chance(kind, "tropical", 25.0)
                    }
                    "minecraft:beef" => {
                        crate::dragon_config::food_chance(kind, "beef", RODEO_CHANCE)
                    }
                    _ => base,
                };
                let success = roll(chance) && taming::tame(click.world, mob, mobs.uuid(player)?);
                taming::feed_particles(click.world, mob, success);
            } else {
                taming::feed_particles(click.world, mob, true);
                mobs.message(player, message, true);
            }
            return Some(UseResult::Success);
        }
        if legacy {
            return None;
        }
    }
    // `beginUntamedRide`: an empty main hand, not crouching.
    if kind != VARASUCHUS || !item.is_empty() || !click.main_hand || click.sneaking {
        return None;
    }
    let mut state = Rodeo::load(mob);
    if state.cooldown > 0 {
        let seconds = (state.cooldown + 19) / 20;
        mobs.message(
            player,
            &format!("Nuh-uh. Varasuchus said no. Try again in {seconds} seconds."),
            true,
        );
        return Some(UseResult::Fail);
    }
    taming::configure_seats(mob, kind, false);
    if !mobs.passengers(mob).is_empty() || !player.start_riding(mob.id(), false) {
        return Some(UseResult::Fail);
    }
    start_ride(click.world, mob, &mut state);
    Some(UseResult::Success)
}

/// `tickWildRideState`, as a goal that holds the Varasuchus still while it bucks.
pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if !active(mob) || mounted_rider(world, mob).is_none() {
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            stop_ride_motion(mob);
            false
        }
        _ => false,
    }
}

/// The ride's single roll: tame and keep the rider, or buck them off and turn on them.
fn finish(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    let (Some(mobs), Some(ai)) = (MOBS.get(), MOB_AI.get()) else {
        return;
    };
    if roll(crate::dragon_config::extra(
        "varasuchus",
        "taming_chance",
        RODEO_CHANCE,
    )) && let Some(owner) = mobs.uuid(rider)
        && taming::tame(world, mob, owner)
    {
        // `setOrderedToSit(false)` and `setCommand(0)`: the new owner keeps riding.
        taming::set_follow(mob);
        taming::feed_particles(world, mob, true);
        return;
    }
    Rodeo {
        cooldown: BUCK_COOLDOWN as i32,
        ..Rodeo::default()
    }
    .save(mob);
    rider.stop_riding();
    if rider.vehicle().is_none()
        && rider.flags() & ENTITY_ALIVE != 0
        && let (Some(at), Some(from)) = (mob.view(), rider.view())
    {
        rider.change(&EntityChange {
            mask: SET_MOTION,
            motion: buck_velocity(at.position, from.position, at.yaw),
            ..EntityChange::default()
        });
    }
    rider.reset_fall_distance();
    taming::feed_particles(world, mob, false);
    // `triggerFailedTamingAggro` skips creative and spectator riders.
    if crate::combat_varasuchus::wild_aggression(mob)
        && mobs.health(rider).is_some_and(|(hp, _)| hp > 0.0)
        && !matches!(mobs.game_mode(rider), Some(1 | 3))
    {
        crate::combat_varasuchus::clear_baby_protection(mob);
        crate::senses::set_combat_target(ai, world, mob, Some(rider.id()));
    }
}

fn buck_velocity(at: [f64; 3], from: [f64; 3], yaw: f32) -> [f64; 3] {
    let (dx, dz) = (from[0] - at[0], from[2] - at[2]);
    let length = dx.hypot(dz);
    let (dx, dz) = if length > 1.0e-2 {
        (dx / length, dz / length)
    } else {
        let yaw = f64::from(yaw).to_radians();
        (yaw.sin(), -yaw.cos())
    };
    [dx, 1.25, dz]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wild_ride_finishes_once_after_90_ticks_and_uses_water_clip() {
        let mut state = Rodeo {
            remaining: 90,
            cooldown: 0,
        };
        for _ in 0..89 {
            assert!(!state.tick_attempt());
        }
        assert!(state.tick_attempt());
        assert!(!state.tick_attempt());
        assert_eq!(ride_clip(false), "bucking");
        assert_eq!(ride_clip(true), "thrashing_underwater");
        let actual = buck_velocity([0.0; 3], [3.0, 2.0, 4.0], 0.0);
        for (a, b) in actual.into_iter().zip([0.6, 1.25, 0.8]) {
            assert!((a - b).abs() < 1e-9);
        }
        let actual = buck_velocity([0.0; 3], [0.0; 3], 0.0);
        for (a, b) in actual.into_iter().zip([0.0, 1.25, -1.0]) {
            assert!((a - b).abs() < 1e-9);
        }
    }

    #[test]
    fn adult_ground_pet_food_uses_species_healing() {
        assert_eq!(ground_pet_heal(NULLJAW, false), 6.0);
        assert_eq!(ground_pet_heal(STEGONAUT, false), 8.0);
        assert_eq!(ground_pet_heal(STEGONAUT, true), 18.0);
    }

    #[test]
    fn stegonaut_last_hearty_meal_uses_normal_food_healing_and_hunger() {
        for (remaining, expected_hearty, expected_heal) in [(0, false, 8.0), (1, true, 18.0)] {
            let hearty = ground_pet_hearty(STEGONAUT, taming::HEARTY_MEAL, remaining);
            assert_eq!(hearty, expected_hearty);
            assert!((ground_pet_heal(STEGONAUT, hearty) - expected_heal).abs() < 1e-6);
        }
        assert!(!ground_pet_hearty(STEGONAUT, "minecraft:beef", 1));
        assert!(!ground_pet_hearty(NULLJAW, taming::HEARTY_MEAL, 1));
    }

    #[test]
    fn varasuchus_food_amounts_and_messages() {
        assert_eq!(
            feeding(false, false, 180.0, 200.0, false),
            (10.0, "Varasuchus is being healed...")
        );
        assert_eq!(
            feeding(true, false, 165.0, 200.0, true),
            (35.0, "Feeding Varasuchus...")
        );
        assert_eq!(
            feeding(false, false, 195.0, 200.0, false),
            (10.0, "Varasuchus is fully healed!")
        );
        assert_eq!(
            feeding(true, false, 100.0, 200.0, true),
            (35.0, "Varasuchus is being healed...")
        );
    }

    #[test]
    fn untamed_varasuchus_normal_food_heals_five_and_hearty_meals_heal_thirty_five() {
        assert_eq!(
            feeding(false, true, 194.0, 200.0, true),
            (5.0, "Varasuchus is being healed...")
        );
        assert_eq!(
            feeding(false, true, 195.0, 200.0, true),
            (5.0, "Feeding Varasuchus...")
        );
        assert_eq!(
            feeding(true, true, 165.0, 200.0, false),
            (35.0, "Varasuchus is fully healed!")
        );
    }

    #[test]
    fn varasuchus_consumed_final_food_uses_base_healing_and_taming_food_type() {
        for item in [
            taming::HEARTY_MEAL,
            "minecraft:tropical_fish",
            "minecraft:beef",
        ] {
            assert_eq!(remaining_varasuchus_food(item, 0), "");
            assert_eq!(remaining_varasuchus_food(item, 1), item);
        }
        let hearty = remaining_varasuchus_food(taming::HEARTY_MEAL, 0) == taming::HEARTY_MEAL;
        assert!((feeding(hearty, false, 100.0, 200.0, false).0 - 10.0).abs() < 1e-6);
        assert!((feeding(hearty, true, 100.0, 200.0, false).0 - 5.0).abs() < 1e-6);
    }

    #[test]
    fn rolls_are_percentages() {
        assert!((0..100).all(|_| roll(100.0)));
        assert!((0..100).all(|_| !roll(0.0)));
    }
}
