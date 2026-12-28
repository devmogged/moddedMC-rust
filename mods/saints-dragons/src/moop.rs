//! Moop.registerGoals: independent swimming and panic, without cod schooling or avoidance.

use moddedmc_api::{RegistrationError, Registry, entities::Entity, mob_ai::native_goal_kind};
use serde::Deserialize;

use crate::MOB_AI;

const KIND: &str = "saintsdragons:moop";
const SWIM_PRIORITY: u8 = 0;
const SWIM_SPEED: f64 = 1.0;
const SWIM_INTERVAL: i32 = 30;
const PANIC_PRIORITY: u8 = 2;
const PANIC_SPEED: f64 = 1.25;

/// Moop.dropCustomDeathLoot always adds one raw or cooked fish independently
/// of the entity's ordinary datapack loot table.
pub(crate) fn death(mob: Entity<'_>) {
    if let Ok(loot) = moddedmc_api::mobs::require_loot() {
        loot.append_death(mob, "saintsdragons:gameplay/moop_death");
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    ai.replace_goals(registry, KIND)?;
    // AbstractFish's water-bound navigator and fish movement control come from the cod carrier.
    ai.add_random_swimming(registry, KIND, SWIM_PRIORITY, SWIM_SPEED, SWIM_INTERVAL)?;
    ai.add_navigation_goal(
        registry,
        KIND,
        native_goal_kind::ESCAPE_DANGER,
        PANIC_PRIORITY,
        PANIC_SPEED,
    )
}

#[derive(Deserialize)]
struct Fire {
    #[serde(rename = "Fire", default)]
    ticks: i16,
}

// The live read keeps the native positive fire-tick semantics without
// narrowing to the saved NBT short. Keep the old fallback on older hosts.
fn burning_from_native(native: Option<bool>, saved: impl FnOnce() -> Option<i16>) -> bool {
    native.unwrap_or_else(|| saved().is_some_and(|ticks| ticks > 0))
}

pub fn burning(mob: Entity<'_>) -> bool {
    let native = moddedmc_api::entities::require_living_fire_state()
        .ok()
        .and_then(|fire| fire.burning(mob));
    burning_from_native(native, || {
        moddedmc_api::mobs::require_storage()
            .ok()
            .and_then(|storage| storage.save(mob))
            .and_then(|nbt| fastnbt::from_bytes::<Fire>(&nbt).ok())
            .map(|fire| fire.ticks)
    })
}

#[cfg(test)]
mod burning_tests {
    use super::burning_from_native;

    #[test]
    fn known_native_fire_state_is_authoritative_without_snapshot() {
        assert!(burning_from_native(Some(true), || panic!("no snapshot")));
        assert!(!burning_from_native(Some(false), || panic!("no snapshot")));
    }

    #[test]
    fn missing_native_state_retains_saved_fire_fallback() {
        for (saved, expected) in [
            (Some(120), true),
            (Some(0), false),
            (Some(-1), false),
            (None, false),
        ] {
            let mut reads = 0;
            let actual = burning_from_native(None, || {
                reads += 1;
                saved
            });
            assert_eq!(actual, expected);
            assert_eq!(reads, 1);
        }
    }
}
