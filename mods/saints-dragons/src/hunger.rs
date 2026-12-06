//! `DragonHungerComponent` and the hunger-driven part of `DragonHappinessComponent` from 0.9.88.
//! No species overrides the base healing amount (0), so hunger never heals a dragon.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{content::World, entities::Entity, tick_count};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOBS, taming};

pub const MAX: i32 = 100;
const DATA: &str = "saintsdragons:hunger";
/// Periodic attribute refresh cadence, independent of care timers.
const HAPPINESS_STEP: i32 = 20;
const DECAY_INTERVAL: i32 = 4800;
const STARVE_INTERVAL: i32 = 80;
const STARVE_DAMAGE: f32 = 2.0;
const HAPPINESS_INTERVAL: i32 = 9600;
const HAPPINESS_DECAY: i32 = 2;
const HIT_PENALTY: i32 = 2;
const ANGRY_THRESHOLD: u8 = 60;

/// The species that carry `DragonEntity` care components.
pub const DRAGONS: [&str; 8] = [
    "cindervane",
    "raevyx",
    "stegonaut",
    "varasuchus",
    "ignivorus",
    "volitans",
    "nulljaw",
    "atroxiia",
];

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
struct Hunger {
    #[serde(rename = "Hunger")]
    hunger: i32,
    #[serde(rename = "HungerDecayTicks")]
    decay: i32,
    #[serde(rename = "HappinessDecayTicks")]
    happiness_decay: i32,
}

impl Default for Hunger {
    fn default() -> Self {
        Self {
            hunger: MAX,
            decay: 0,
            happiness_decay: 0,
        }
    }
}

impl Hunger {
    fn load(mob: Entity<'_>) -> Self {
        let mut hunger: Self = mob
            .data(DATA)
            .and_then(|nbt| fastnbt::from_bytes(&nbt).ok())
            .unwrap_or_default();
        hunger.hunger = hunger.hunger.clamp(0, MAX);
        hunger.decay = hunger.decay.max(0);
        hunger.happiness_decay = hunger.happiness_decay.max(0);
        hunger
    }

    fn save(self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|nbt| mob.set_data(DATA, &nbt))
    }

    // DragonHungerComponent.applyFeeding, independent of the happiness component.
    fn apply_feeding(&mut self, amount: i32, enabled: bool) -> bool {
        if !enabled || amount <= 0 {
            return false;
        }
        let hungry = self.hunger < MAX;
        self.hunger = (self.hunger + amount.min(MAX)).min(MAX);
        hungry
    }

    // DragonHungerComponent.tickDecay is called once per live entity tick.
    fn tick_decay(&mut self, enabled: bool, controlled: bool, mut starve: impl FnMut() -> bool) {
        if !enabled {
            self.decay = 0;
            return;
        }
        self.decay = self.decay.saturating_add(if controlled { 2 } else { 1 });
        if self.hunger > 0 {
            while self.decay >= DECAY_INTERVAL && self.hunger > 0 {
                self.decay -= DECAY_INTERVAL;
                self.hunger -= 1;
            }
        } else {
            while self.decay >= STARVE_INTERVAL {
                self.decay -= STARVE_INTERVAL;
                if !starve() {
                    break;
                }
            }
        }
    }

    // DragonHappinessComponent.tick: use the current hunger on each loaded
    // tick and retain accumulated decay while happiness is zero.
    fn tick_happiness(&mut self, enabled: bool, happiness: u8) -> i32 {
        if !enabled {
            self.happiness_decay = 0;
            return 0;
        }
        let step = match self.hunger {
            ..=30 => 4,
            31..=60 => 2,
            _ => 1,
        };
        self.happiness_decay = self.happiness_decay.saturating_add(step);
        let cycles = (self.happiness_decay / HAPPINESS_INTERVAL)
            .min(i32::from(happiness.div_ceil(HAPPINESS_DECAY as u8)));
        self.happiness_decay -= cycles * HAPPINESS_INTERVAL;
        cycles * HAPPINESS_DECAY
    }
}

// The happiness each dragon's speed was last set for; keeps attribute writes to changes.
static APPLIED: Mutex<Option<HashMap<i32, u8>>> = Mutex::new(None);
// Cache the effective attack damage, including age changes, for roster dragons.
static APPLIED_MELEE: Mutex<Option<HashMap<i32, f64>>> = Mutex::new(None);

pub fn level(mob: Entity<'_>) -> i32 {
    Hunger::load(mob).hunger
}

/// `applyFeedingHunger`: adds 20 for a hearty meal or 10 otherwise, and raises a tamed
/// dragon's happiness by 8 or 4. Returns whether the dragon was hungry.
pub fn feed(mob: Entity<'_>, hearty: bool) -> bool {
    let mut state = Hunger::load(mob);
    // DragonEntity.applyFeedingHunger returns the pre-feed hunger status even
    // when its hunger component declines the meal; happiness is independent.
    let hungry = state.hunger < MAX;
    if state.apply_feeding(
        if hearty { 20 } else { 10 },
        crate::config::gameplay("hungerDecayEnabled"),
    ) {
        state.save(mob);
    }
    taming::add_happiness(mob, if hearty { 8 } else { 4 });
    hungry
}

/// `getMeleeDamageMultiplier`.
pub fn melee_multiplier(mob: Entity<'_>) -> f32 {
    multiplier(level(mob))
}

fn multiplier(hunger: i32) -> f32 {
    match hunger {
        61.. => 1.0,
        ..=30 => 0.25,
        _ => 0.25 + 0.75 * (hunger - 30) as f32 / 30.0,
    }
}

/// `DragonHappinessComponent.getSpeedMultiplier`.
pub(crate) fn speed_multiplier(happiness: u8) -> f64 {
    match happiness {
        61.. => 1.0,
        ..=30 => 0.5,
        _ => 0.5 + 0.5 * f64::from(happiness - 30) / 30.0,
    }
}

fn ridden_by_player(world: World<'_>, mob: Entity<'_>, species: &str) -> bool {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    mobs.passengers(mob).first().is_some_and(|&rider| {
        entities.with_entity(world, rider, |e| {
            e.type_id().trim_start_matches("minecraft:") == "player"
                && (matches!(species, "nulljaw" | "volitans") || taming::is_owner(mob, e))
        }) == Some(true)
    })
}

/// Hunger decay and starvation for every dragon, and happiness decay and its slowdown for a
/// tamed one.
pub fn tick(world: World<'_>, mob: Entity<'_>, species: &str) {
    let mut state = Hunger::load(mob);
    let before = state.hunger;
    let enabled = crate::config::gameplay("hungerDecayEnabled");
    if !enabled
        || !MOBS
            .get()
            .and_then(|mobs| mobs.health(mob))
            .is_some_and(|(health, _)| health <= 0.0)
    {
        state.tick_decay(
            enabled,
            enabled && ridden_by_player(world, mob, species),
            || {
                mob.hurt("minecraft:starve", STARVE_DAMAGE);
                !MOBS
                    .get()
                    .and_then(|mobs| mobs.health(mob))
                    .is_some_and(|(health, _)| health <= 0.0)
            },
        );
    }
    let refresh = tick_count()
        .wrapping_add(mob.id() as u64)
        .is_multiple_of(HAPPINESS_STEP as u64);
    let happiness = taming::happiness(mob).map(|happiness| {
        let drop =
            state.tick_happiness(crate::config::gameplay("happinessDecayEnabled"), happiness);
        if drop > 0 {
            taming::add_happiness(mob, -drop).unwrap_or(happiness)
        } else {
            happiness
        }
    });
    if refresh {
        // An untamed dragon runs at full speed (`clearSpeedModifiers`).
        apply_speed(mob, happiness.unwrap_or(100), species == "cindervane");
    }
    state.save(mob);
    // Varasuchus's abilities apply hunger directly to the live attack attribute.
    // Rewriting that attribute here would apply hunger twice and erase modifiers.
    if (refresh || state.hunger != before)
        && species != "varasuchus"
        && let Some(base) = crate::roster::melee_base(
            species,
            species == "ignivorus" && crate::eggs::is_juvenile(mob),
        )
    {
        apply_melee(mob, base * f64::from(multiplier(state.hunger)));
    }
}

/// Apply `getMeleeDamageMultiplier` to the carrier's attack attribute. Cindervane
/// already scales its own abilities and is deliberately excluded.
fn apply_melee(mob: Entity<'_>, damage: f64) {
    let Some(health) = crate::MOB_HEALTH.get() else {
        return;
    };
    let mut applied = APPLIED_MELEE.lock().unwrap_or_else(PoisonError::into_inner);
    let applied = applied.get_or_insert_default();
    // Always write on first observation, including full hunger after a reload.
    if applied.get(&mob.id()) != Some(&damage)
        && health.set_attribute(mob, "minecraft:attack_damage", damage)
    {
        applied.insert(mob.id(), damage);
    }
}

fn speed_modifier(happiness: u8) -> Option<f64> {
    let multiplier = speed_multiplier(happiness);
    (multiplier < 0.999).then_some(multiplier - 1.0)
}

fn apply_speed(mob: Entity<'_>, happiness: u8, cindervane: bool) {
    let Some(modifiers) = crate::ATTRIBUTE_MODIFIERS.get() else {
        return;
    };
    let mut applied = APPLIED.lock().unwrap_or_else(PoisonError::into_inner);
    let applied = applied.get_or_insert_default();
    let amount = speed_modifier(happiness);
    if applied
        .get(&mob.id())
        .is_some_and(|&last| speed_modifier(last) == amount)
    {
        return;
    }
    // DragonHappinessComponent.updateSpeedModifiers uses MULTIPLY_TOTAL,
    // preserving the configured base and other attribute modifiers.
    let apply = |attribute: &str, id: &str| {
        if let Some(amount) = amount {
            modifiers.set(
                mob,
                attribute,
                id,
                amount,
                moddedmc_api::mobs::AttributeOperation::AddMultipliedTotal,
                true,
            )
        } else {
            modifiers.remove(mob, attribute, id);
            true
        }
    };
    let ground = apply(
        "minecraft:movement_speed",
        "saintsdragons:happiness_slow_ground",
    );
    // Other flying dragons are handled by Species::apply_flight_happiness.
    let flight = !cindervane || apply("minecraft:flying_speed", "saintsdragons:happiness_slow_fly");
    if ground && flight {
        applied.insert(mob.id(), happiness);
    }
}

/// `applyHitPenalty`: a tamed dragon that took damage loses 2 happiness and sulks at 60 or less.
pub fn hit(world: World<'_>, mob: Entity<'_>, kind: &str) {
    let Some(penalty) = hit_penalty(kind, crate::config::gameplay("happinessDecayEnabled")) else {
        return;
    };
    let Some(happiness) = taming::add_happiness(mob, penalty) else {
        return;
    };
    if happiness > ANGRY_THRESHOLD {
        return;
    }
    let (Some(effects), Some(view), Some(body)) = (EFFECTS.get(), mob.view(), mob.body()) else {
        return;
    };
    let [x, _, z] = view.position;
    effects.particles(
        world,
        "minecraft:angry_villager",
        [x, body.max[1] + 0.3, z],
        [0.3, 0.2, 0.3],
        0.0,
        6,
    );
}

fn hit_penalty(kind: &str, enabled: bool) -> Option<i32> {
    (enabled && crate::combat::is_dragon(kind)).then_some(-HIT_PENALTY)
}

pub fn forget(id: i32) {
    if let Some(applied) = APPLIED_MELEE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        applied.remove(&id);
    }
    if let Some(applied) = APPLIED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        applied.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_penalty_is_only_for_dragons_with_happiness_enabled() {
        assert_eq!(hit_penalty(crate::ivy::KIND, true), None);
        for species in DRAGONS {
            let kind = format!("saintsdragons:{species}");
            assert_eq!(hit_penalty(&kind, true), Some(-2));
            assert_eq!(hit_penalty(&kind, false), None);
        }
    }

    #[test]
    fn feeding_respects_hunger_config() {
        let mut state = Hunger {
            hunger: 75,
            decay: 123,
            ..Hunger::default()
        };
        assert!(!state.apply_feeding(10, false));
        assert!(!state.apply_feeding(20, false));
        assert_eq!(state.hunger, 75);
        assert_eq!(state.decay, 123);
        assert!(state.apply_feeding(10, true));
        assert_eq!(state.hunger, 85);
        assert!(state.apply_feeding(20, true));
        assert_eq!(state.hunger, 100);
        assert!(!state.apply_feeding(10, true));
    }

    #[test]
    fn decay_counts_each_tick_with_its_own_controlling_rider() {
        let mut state = Hunger {
            decay: 4775,
            ..Hunger::default()
        };
        // Mount for five ticks, dismount for fifteen: 25 decay ticks, not 20 or 40.
        for controlled in [true; 5].into_iter().chain([false; 15]) {
            state.tick_decay(true, controlled, || panic!("not starving"));
        }
        assert_eq!(state.hunger, 99);
        assert_eq!(state.decay, 0);

        state.hunger = 1;
        state.decay = 4799;
        state.tick_decay(true, true, || panic!("last hunger point, not starving yet"));
        assert_eq!(state.hunger, 0);
        assert_eq!(state.decay, 1);
        let mut hits = 0;
        for _ in 0..39 {
            state.tick_decay(true, true, || {
                hits += 1;
                true
            });
        }
        assert_eq!(hits, 0);
        state.tick_decay(true, false, || {
            hits += 1;
            true
        });
        assert_eq!(hits, 1);
        assert_eq!(state.decay, 0);
        state.decay = 79;
        state.tick_decay(false, true, || panic!("disabled hunger"));
        assert_eq!(state.decay, 0);
    }

    #[test]
    fn lethal_starvation_stops_processing_accumulated_intervals() {
        let mut state = Hunger {
            hunger: 0,
            decay: STARVE_INTERVAL * 3 - 1,
            ..Hunger::default()
        };
        let mut hits = 0;
        state.tick_decay(true, false, || {
            hits += 1;
            hits < 2
        });
        assert_eq!(hits, 2);
        assert_eq!(state.decay, STARVE_INTERVAL);
    }

    #[test]
    fn multipliers_match_the_release() {
        assert_eq!(multiplier(100), 1.0);
        assert_eq!(multiplier(61), 1.0);
        assert_eq!(multiplier(45), 0.625);
        assert_eq!(multiplier(30), 0.25);
        assert_eq!(speed_multiplier(100), 1.0);
        assert_eq!(speed_multiplier(45), 0.75);
        assert_eq!(speed_multiplier(10), 0.5);
    }

    #[test]
    fn happiness_slowdown_is_a_removable_total_multiplier() {
        assert_eq!(speed_modifier(100), None);
        assert_eq!(speed_modifier(60), None);
        let amount = speed_modifier(45).unwrap();
        assert!((amount + 0.25).abs() < 1e-6);
        let configured_speed = 0.8;
        assert!((configured_speed * (1.0 + amount) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn happiness_decay_counts_each_loaded_tick_at_its_actual_hunger() {
        let mut state = Hunger {
            happiness_decay: HAPPINESS_INTERVAL - 7,
            ..Hunger::default()
        };
        assert_eq!(state.tick_happiness(true, 100), 0);
        state.hunger = 60;
        assert_eq!(state.tick_happiness(true, 100), 0);
        state.hunger = 30;
        assert_eq!(state.tick_happiness(true, 100), 2);
        assert_eq!(state.happiness_decay, 0);
        assert_eq!(state.tick_happiness(true, 98), 0);
        assert_eq!(state.happiness_decay, 4);
        assert_eq!(state.tick_happiness(false, 98), 0);
        assert_eq!(state.happiness_decay, 0);
    }

    #[test]
    fn zero_happiness_preserves_decay_until_happiness_returns() {
        let mut state = Hunger {
            happiness_decay: HAPPINESS_INTERVAL * 3 - 1,
            ..Hunger::default()
        };
        assert_eq!(state.tick_happiness(true, 0), 0);
        assert_eq!(state.happiness_decay, HAPPINESS_INTERVAL * 3);
        assert_eq!(state.tick_happiness(true, 3), 4);
        assert_eq!(state.happiness_decay, HAPPINESS_INTERVAL + 1);
        assert_eq!(state.tick_happiness(true, 0), 0);
        assert_eq!(state.happiness_decay, HAPPINESS_INTERVAL + 2);
        assert_eq!(state.tick_happiness(true, 8), 2);
        assert_eq!(state.happiness_decay, 3);
    }
}
