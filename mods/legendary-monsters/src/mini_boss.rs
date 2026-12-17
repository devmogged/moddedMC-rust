//! Shared IAnimatedMiniBoss behavior. Species immunities and retaliation
//! remain independent.
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    entities::{DimensionTravel, Entity},
    tags::Tags,
};
use std::{collections::HashMap, sync::OnceLock};

const IDLE_HEAL_DELAY: u8 = 60;
const IDLE_HEAL_INTERVAL: i32 = 15;
pub(super) const IDLE_HEAL_AMOUNT: f32 = 20.0;

/// Unsaved countdown from IAnimatedMiniBoss. Only targetless attack-state-zero
/// ticks drain it; once zero, the release tests age even during an action.
pub(super) struct IdleHealing(u8);

impl Default for IdleHealing {
    fn default() -> Self {
        Self(IDLE_HEAL_DELAY)
    }
}

impl IdleHealing {
    pub(super) fn tick(&mut self, age: i32, engaged: bool, idle: bool) -> bool {
        if engaged {
            self.0 = IDLE_HEAL_DELAY;
            return false;
        }
        if idle {
            self.0 = self.0.saturating_sub(1);
        }
        self.0 == 0 && age % IDLE_HEAL_INTERVAL == 0
    }

    #[cfg(test)]
    pub(super) fn remaining(&self) -> u8 {
        self.0
    }
}

static TAGS: OnceLock<Tags> = OnceLock::new();
static TRAVEL: OnceLock<DimensionTravel> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let _ = TRAVEL.set(moddedmc_api::entities::require_dimension_travel()?);
    Ok(())
}

pub fn bypasses_invulnerability(damage: &str) -> bool {
    TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    })
}

// Both default projectile filters inspect getDirectEntity,
// not the causing player, the retaliation target, or a guessed damage tag.
pub fn rejects_direct(path: &str) -> bool {
    matches!(
        path,
        "arrow"
            | "spectral_arrow"
            | "trident"
            | "potion"
            | "splash_potion"
            | "lingering_potion"
            | "area_effect_cloud"
    )
}

pub(super) fn travel_home(world: World<'_>, mob: Entity<'_>, home: [f64; 3], yaw: f32, pitch: f32) {
    if let (Some(travel), Some(dimension)) = (TRAVEL.get(), world.dimension_id()) {
        // The home can be outside this entity island and in an unloaded chunk.
        travel.teleport(mob, dimension, home, yaw, pitch, |_| {});
    }
}

pub(super) fn first_home(mob: Entity<'_>, position: [f64; 3], key: &str) -> [f64; 3] {
    let block = mob
        .data(key)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, [i32; 3]>>(&bytes).ok())
        .and_then(|fields| fields.get("pos").copied())
        .unwrap_or_else(|| {
            let block = position.map(|axis| axis.floor() as i32);
            if let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([("pos", block)])) {
                mob.set_data(key, &bytes);
            }
            block
        });
    let [x, y, z] = block.map(f64::from);
    [x + 0.5, y, z + 0.5]
}

#[cfg(test)]
mod tests {
    use super::IdleHealing;

    #[test]
    fn idle_healing_pauses_before_expiry_and_samples_only_the_native_age_cadence() {
        let mut healing = IdleHealing::default();
        for age in 1..=59 {
            assert!(!healing.tick(age, false, true));
        }
        assert_eq!(healing.remaining(), 1);
        for age in 60..=74 {
            assert!(!healing.tick(age, false, false));
        }
        assert!(healing.tick(75, false, true));
        assert!(!healing.tick(76, false, true));
        // The action guard stops countdown, not the age gate after expiry.
        assert!(healing.tick(90, false, false));
        assert!(!healing.tick(105, true, false));
        assert_eq!(healing.remaining(), 60);
        assert!(!healing.tick(120, false, true));
        assert_eq!(healing.remaining(), 59);
    }

    #[test]
    fn off_cadence_expiry_waits_and_reload_starts_with_a_fresh_clock() {
        let mut healing = IdleHealing::default();
        for age in 2..=61 {
            assert!(!healing.tick(age, false, true));
        }
        assert_eq!(healing.remaining(), 0);
        assert!(!healing.tick(74, false, true));
        assert!(healing.tick(75, false, true));
        let mut reloaded = IdleHealing::default();
        assert!(!reloaded.tick(90, false, true));
        assert_eq!(reloaded.remaining(), 59);
    }
}
