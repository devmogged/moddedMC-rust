//! 0.9.88 DragonRecoveryComponent, initially qualified only for Cindervane.
use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, LivingFireState},
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::{ENTITIES, MOB_AI, MOBS, combat, taming};

const COMBAT_DELAY: i32 = 240;
const INTERVAL: u8 = 20;
static FIRE: OnceLock<LivingFireState> = OnceLock::new();

#[derive(Default)]
struct Progress {
    ticks: u8,
    last_damager: i32,
    seen: u64,
    uuid: Option<[u8; 16]>,
    last_age: i32,
}

const fn recent_combat(age: i32, stamp: i32) -> bool {
    let elapsed = age.wrapping_sub(stamp);
    stamp > 0 && elapsed >= 0 && elapsed < COMBAT_DELAY
}

// A future native stamp must not hide a valid recent local hit.
const fn recent_damage(age: i32, native: i32, local: i32) -> bool {
    recent_combat(age, native) || recent_combat(age, local)
}

impl Progress {
    fn observe(&mut self, uuid: [u8; 16], age: i32) {
        if self.uuid != Some(uuid) || age < self.last_age {
            *self = Self {
                uuid: Some(uuid),
                last_age: age,
                ..Self::default()
            };
        } else {
            self.last_age = age;
        }
    }

    fn step(&mut self, eligible: bool, age: i32, native: i32) -> bool {
        if !eligible || recent_damage(age, native, self.last_damager) {
            self.ticks = 0;
            return false;
        }
        self.ticks += 1;
        if self.ticks < INTERVAL {
            return false;
        }
        self.ticks = 0;
        true
    }
}

static PROGRESS: LazyLock<Mutex<HashMap<i32, Progress>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn start() {
    // Old hosts retain the old behavior instead of treating missing fire evidence as clear.
    if let Ok(fire) = moddedmc_api::entities::require_living_fire_state() {
        let _ = FIRE.set(fire);
    }
}

pub fn accepted_living_hit(mob: Entity<'_>) {
    if FIRE.get().is_none() {
        return;
    }
    let (Some(age), Some(uuid)) = (mob.age(), MOBS.get().and_then(|mobs| mobs.uuid(mob))) else {
        return;
    };
    let mut all = PROGRESS.lock().unwrap_or_else(PoisonError::into_inner);
    let progress = all.entry(mob.id()).or_default();
    progress.observe(uuid, age);
    progress.last_damager = age;
    progress.ticks = 0;
    progress.seen = tick_count();
}

fn permits_target(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    let Some(target) = ai.target(mob) else {
        return true;
    };
    // DragonEntity.isTargetValid excludes dead, removed, Creative and spectator.
    // A disappeared target no longer blocks recovery; an unreadable live view does.
    !entities
        .with_entity(world, target, |other| {
            let Some(view) = other.view() else {
                return true;
            };
            other.flags() & ENTITY_ALIVE != 0
                && view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0
                && (view.kind & ENTITY_PLAYER == 0 || !matches!(mobs.game_mode(other), Some(1 | 3)))
        })
        .unwrap_or(false)
}

fn can_recover(world: World<'_>, mob: Entity<'_>, fire: LivingFireState) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    if mob.flags() & ENTITY_ALIVE == 0
        || !mobs
            .health(mob)
            .is_some_and(|(hp, max)| hp.is_finite() && max.is_finite() && hp > 0.0 && hp < max)
        || taming::is_tamed(mob)
        || mob.vehicle().is_some()
        || !mobs.passengers(mob).is_empty()
        || !permits_target(world, mob)
        || combat::recovery_ability_active(mob)
    {
        return false;
    }
    mob.water_contact().is_some_and(|(_, _, lava)| !lava) && fire.burning(mob) == Some(false)
}

fn step(id: i32, uuid: [u8; 16], age: i32, native: i32, eligible: bool, now: u64) -> bool {
    let mut all = PROGRESS.lock().unwrap_or_else(PoisonError::into_inner);
    if !eligible {
        if let Some(s) = all.get_mut(&id) {
            s.observe(uuid, age);
            s.ticks = 0;
            s.seen = now;
            if !recent_damage(age, native, s.last_damager) {
                all.remove(&id);
            }
        }
        return false;
    }
    let progress = all.entry(id).or_default();
    progress.observe(uuid, age);
    progress.seen = now;
    progress.step(eligible, age, native)
}

fn last_local_hit(id: i32, uuid: [u8; 16]) -> i32 {
    PROGRESS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .filter(|s| s.uuid == Some(uuid))
        .map_or(0, |s| s.last_damager)
}

pub(crate) fn tick_cindervane(world: World<'_>, mob: Entity<'_>) {
    let (Some(fire), Some(ai), Some(mobs), Some(age)) =
        (FIRE.get().copied(), MOB_AI.get(), MOBS.get(), mob.age())
    else {
        return;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return;
    };
    let eligible = can_recover(world, mob, fire);
    let native = ai.last_hurt_by(mob).map_or(0, |(_, age)| age);
    if step(mob.id(), uuid, age, native, eligible, tick_count())
        && mobs.uuid(mob) == Some(uuid)
        && can_recover(world, mob, fire)
        && !recent_damage(
            mob.age().unwrap_or(age),
            ai.last_hurt_by(mob).map_or(0, |(_, age)| age),
            last_local_hit(mob.id(), uuid),
        )
        && let (Some(vitals), Some((hp, max))) = (crate::MOB_HEALTH.get(), mobs.health(mob))
    {
        // Do not hold the progress lock across a native operation.
        // Original recovery sets health directly rather than stacking a heal event.
        // A refused native write begins a fresh eligible interval; do not bank retries.
        if hp.is_finite() && max.is_finite() && hp > 0.0 && hp < max {
            let _ = vitals.set(mob, (hp + 1.0).min(max));
        }
    }
}

pub fn sweep(now: u64) {
    if now.is_multiple_of(crate::ai::SWEEP_INTERVAL) {
        PROGRESS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, s| now.saturating_sub(s.seen) < crate::ai::STATE_LEASE);
    }
}

#[cfg(test)]
mod tests {
    use super::{PROGRESS, Progress, last_local_hit, recent_combat, step};
    use std::sync::PoisonError;

    #[test]
    fn a_new_hit_waits_240_actor_ticks_then_requires_twenty_eligible_ticks() {
        let mut progress = Progress {
            last_damager: 100,
            ..Progress::default()
        };
        for age in 100..340 {
            assert!(!progress.step(true, age, 0));
            assert_eq!(progress.ticks, 0);
        }
        for age in 340..359 {
            assert!(!progress.step(true, age, 0));
        }
        assert!(progress.step(true, 359, 0));
        for age in 360..379 {
            assert!(!progress.step(true, age, 0));
        }
        assert!(progress.step(true, 379, 0));
    }

    #[test]
    fn identity_and_actor_age_reset_drop_both_transient_fields() {
        let mut progress = Progress::default();
        progress.observe([1; 16], 500);
        progress.ticks = 19;
        progress.last_damager = 490;
        progress.observe([1; 16], 501);
        assert_eq!(progress.ticks, 19);
        assert_eq!(progress.last_damager, 490);
        progress.observe([1; 16], 5);
        assert_eq!(progress.ticks, 0);
        assert_eq!(progress.last_damager, 0);
        progress.ticks = 19;
        progress.last_damager = 4;
        progress.observe([2; 16], 6);
        assert_eq!(progress.ticks, 0);
        assert_eq!(progress.last_damager, 0);
    }

    #[test]
    fn future_native_stamp_cannot_evict_recent_local_hit_while_ineligible() {
        let id = -31_337;
        let uuid = [7; 16];
        PROGRESS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Progress {
                    ticks: 19,
                    last_damager: 40,
                    seen: 40,
                    uuid: Some(uuid),
                    last_age: 40,
                },
            );
        assert!(!step(id, uuid, 41, 1000, false, 41));
        assert_eq!(last_local_hit(id, uuid), 40);
        for age in 42..299 {
            assert!(!step(
                id,
                uuid,
                age,
                1000,
                true,
                u64::try_from(age).unwrap_or_default()
            ));
        }
        assert!(step(id, uuid, 299, 1000, true, 299));
        PROGRESS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    #[test]
    fn ineligible_tick_discards_prior_progress_and_native_stamp_also_gates() {
        let mut progress = Progress::default();
        for age in 1..=19 {
            assert!(!progress.step(true, age, 0));
        }
        assert!(!progress.step(false, 20, 0));
        for age in 21..40 {
            assert!(!progress.step(true, age, 0));
        }
        assert!(progress.step(true, 40, 0));
        assert!(!progress.step(true, 41, 41));
        assert_eq!(progress.ticks, 0);
        progress.last_damager = 40;
        progress.ticks = 19;
        assert!(!progress.step(true, 42, 1000));
        assert_eq!(progress.ticks, 0);
        assert!(!recent_combat(10, 0));
        assert!(!recent_combat(10, 11));
        assert!(!recent_combat(340, 100));
        assert!(recent_combat(339, 100));
    }
}
