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

const INACTIVE_TICKS: u16 = 260;
const RETURN_TICKS: u8 = 100;
const RETURN_DISTANCE_SQUARED: f64 = 225.0;

/// The release saves the anchor, not these counters. Nearby ticks pause the
/// second countdown, and a target resets only the first countdown.
pub(super) struct HomeReturn {
    inactivity: u16,
    remaining: u8,
}

impl Default for HomeReturn {
    fn default() -> Self {
        Self {
            inactivity: INACTIVE_TICKS,
            remaining: RETURN_TICKS,
        }
    }
}

impl HomeReturn {
    pub(super) fn tick(&mut self, engaged: bool, away: bool) -> bool {
        if engaged {
            self.inactivity = INACTIVE_TICKS;
        }
        self.inactivity = self.inactivity.saturating_sub(1);
        if self.inactivity == 0 && away {
            self.remaining = self.remaining.saturating_sub(1);
        }
        if !engaged {
            self.inactivity = self.inactivity.saturating_sub(1);
        }
        if self.inactivity == 0 && self.remaining == 0 && away {
            self.remaining = RETURN_TICKS;
            return true;
        }
        false
    }
}

pub(super) fn outside_home_range(position: [f64; 3], mut home: [f64; 3]) -> bool {
    home[1] += 0.5; // distance is to the block center, arrival to its feet
    crate::arena::distance_squared(position, home) >= RETURN_DISTANCE_SQUARED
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

fn home_record(bytes: &[u8]) -> Option<[i32; 3]> {
    fastnbt::from_bytes::<HashMap<String, [i32; 3]>>(bytes)
        .ok()?
        .get("pos")
        .copied()
}

fn feet(block: [i32; 3]) -> [f64; 3] {
    let [x, y, z] = block.map(f64::from);
    [x + 0.5, y, z + 0.5]
}

/// A new Knight learns its own first placed block. Never adopt a second
/// position over unreadable stored bytes or travel on an unrecorded anchor.
pub(super) fn record_home(mob: Entity<'_>, position: [f64; 3], key: &str) -> Option<[f64; 3]> {
    if let Some(bytes) = mob.data(key) {
        return home_record(&bytes).map(feet);
    }
    if !position.iter().all(|axis| axis.is_finite()) {
        return None;
    }
    let block = position.map(|axis| axis.floor() as i32);
    let bytes = fastnbt::to_bytes(&HashMap::from([("pos", block)])).ok()?;
    mob.set_data(key, &bytes).then_some(feet(block))
}

pub(super) fn first_home(mob: Entity<'_>, position: [f64; 3], key: &str) -> [f64; 3] {
    let block = mob
        .data(key)
        .and_then(|bytes| home_record(&bytes))
        .unwrap_or_else(|| {
            let block = position.map(|axis| axis.floor() as i32);
            if let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([("pos", block)])) {
                mob.set_data(key, &bytes);
            }
            block
        });
    feet(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_only_consumes_return_ticks_after_inactivity() {
        let mut home = HomeReturn::default();
        for _ in 1..=130 {
            assert!(!home.tick(false, true));
        }
        assert_eq!((home.inactivity, home.remaining), (0, 100));
        for _ in 131..=229 {
            assert!(!home.tick(false, true));
        }
        assert!(!home.tick(false, false));
        assert!(home.tick(false, true));
        assert_eq!(home.remaining, 100);
        assert!(!home.tick(true, true));
        assert_eq!(home.inactivity, 259);
    }

    #[test]
    fn reengaging_pauses_but_does_not_refill_an_incomplete_return() {
        let mut home = HomeReturn::default();
        for _ in 1..=150 {
            assert!(!home.tick(false, true));
        }
        assert_eq!(home.remaining, 80);
        assert!(!home.tick(true, true));
        // The engaged tick already consumes its first inactivity decrement.
        for _ in 1..130 {
            assert!(!home.tick(false, true));
        }
        assert_eq!(home.remaining, 80);
        for _ in 1..80 {
            assert!(!home.tick(false, true));
        }
        assert!(home.tick(false, true));
    }

    #[test]
    fn near_excursion_pauses_a_partly_spent_home_return() {
        let home = [-3.5, 164.0, -3.5];
        let near = outside_home_range([10.5, 164.0, -3.5], home);
        let far = outside_home_range([12.5, 164.0, -3.5], home);
        assert!(!near);
        assert!(far);

        let mut timer = HomeReturn::default();
        for _ in 0..260 {
            assert!(!timer.tick(false, near));
        }
        for _ in 0..30 {
            assert!(!timer.tick(false, far));
        }
        assert_eq!(timer.remaining, 70);
        for _ in 0..25 {
            assert!(!timer.tick(false, near));
        }
        assert_eq!(timer.remaining, 70);
        for _ in 0..69 {
            assert!(!timer.tick(false, far));
        }
        assert_eq!(timer.remaining, 1);
        assert!(timer.tick(false, far));
        assert_eq!(timer.remaining, 100);
    }

    #[test]
    fn recorded_block_keeps_signed_coordinates_and_exact_distance_boundary() {
        let block = [-16, 164, 31];
        let encoded = fastnbt::to_bytes(&HashMap::from([("pos", block)])).unwrap();
        assert_eq!(home_record(&encoded), Some(block));
        assert!(home_record(&[0, 1, 2]).is_none());
        assert!(
            home_record(&fastnbt::to_bytes(&HashMap::from([("bad", block)])).unwrap()).is_none()
        );
        let home = feet(block);
        assert_eq!(home, [-15.5, 164.0, 31.5]);
        assert!(!outside_home_range([-0.6, 164.5, 31.5], home));
        assert!(outside_home_range([-0.5, 164.5, 31.5], home));
        assert!(outside_home_range([-15.5, 179.5, 31.5], home));
        assert!(!outside_home_range([f64::NAN, 164.5, 31.5], home));
    }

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
