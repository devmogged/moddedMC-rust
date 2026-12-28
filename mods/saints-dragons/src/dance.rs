//! DancingEntity: a live jukebox in the 16-block cube, sampled every ten ticks.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use crate::{MOB_AI, MOBS, eggs, flight, ivy, roost};
use moddedmc_api::{
    Pos,
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityChange, SET_MOTION},
    tick_count,
};

const RANGE: i32 = 16;
const INTERVAL: i32 = 10;
static ACTIVE: LazyLock<Mutex<HashMap<i32, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn should_scan(age: i32, id: i32) -> bool {
    age.wrapping_add(id).rem_euclid(INTERVAL) == 0
}

fn nearby(world: World<'_>, center: Pos) -> bool {
    world.playing_jukebox_nearby(center, RANGE).unwrap_or(false)
}

// Juvenile dragons check the record even while another action suppresses
// their dance. Ivy only starts tracking when eligible or already latched.
fn track_unlatched(is_ivy: bool, juvenile: bool, eligible: bool) -> bool {
    if is_ivy { eligible } else { juvenile }
}

fn sampled_latch(
    track_unlatched: bool,
    scheduled: bool,
    latched: impl FnOnce() -> bool,
    nearby: impl FnOnce() -> bool,
) -> Option<bool> {
    if scheduled && track_unlatched {
        return Some(nearby());
    }
    let prior = latched();
    if !track_unlatched && !prior {
        return None;
    }
    Some(if scheduled { nearby() } else { prior })
}

pub fn forget(id: i32) {
    if !HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    active.remove(&id);
    if active.is_empty() {
        HAS_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn sweep(now: u64) {
    if !HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    active.retain(|_, seen| now.saturating_sub(*seen) <= 40);
    if active.is_empty() {
        HAS_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>, name: &str) -> bool {
    let (Some(mobs), Some(ai), Some(view)) = (MOBS.get(), MOB_AI.get(), mob.view()) else {
        return false;
    };
    let alive = mob.flags() & ENTITY_ALIVE != 0;
    let is_ivy = name == ivy::SPECIES;
    if !alive {
        forget(mob.id());
        return false;
    }
    let juvenile = !is_ivy && eggs::is_juvenile(mob);
    let eligible = ai.target(mob).is_none()
        && if is_ivy {
            ivy::can_dance(world, mob)
        } else {
            juvenile
                && mobs.passengers(mob).is_empty()
                && roost::sleep_clip(mob.id()).is_none()
        };
    let latched = || {
        HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
            && ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&mob.id())
    };
    let now = tick_count();
    let Some(dancing) = sampled_latch(
        track_unlatched(is_ivy, juvenile, eligible),
        should_scan(mob.age().unwrap_or(now as i32), mob.id()),
        latched,
        || nearby(world, flight::cell(view.position)),
    ) else {
        return false;
    };
    if dancing {
        HAS_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mob.id(), now);
        if !eligible {
            return false;
        }
        ai.stop(mob);
        if view.motion[0] != 0.0 || view.motion[2] != 0.0 {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0, view.motion[1], 0.0],
                ..EntityChange::default()
            });
        }
    } else {
        forget(mob.id());
    }
    dancing
}

#[cfg(test)]
mod tests {
    use super::{sampled_latch, track_unlatched};

    #[test]
    fn blocked_juvenile_can_latch_and_retain_the_record() {
        let blocked = track_unlatched(false, true, false);
        assert!(blocked);
        let playing = sampled_latch(
            blocked,
            true,
            || panic!("an admitted scan need not read the prior latch"),
            || true,
        );
        assert_eq!(playing, Some(true));

        let eligible = track_unlatched(false, true, true);
        assert_eq!(
            sampled_latch(
                eligible,
                false,
                || playing.unwrap(),
                || panic!("an off-cadence tick must not scan")
            ),
            Some(true)
        );
        assert_eq!(sampled_latch(blocked, true, || true, || false), Some(false));
    }

    #[test]
    fn ivy_and_adult_admission_still_depends_on_the_latch() {
        for track in [
            track_unlatched(true, false, false),
            track_unlatched(false, false, false),
        ] {
            assert!(!track);
            assert_eq!(
                sampled_latch(track, true, || false, || panic!("unlatched must not scan")),
                None
            );
            assert_eq!(
                sampled_latch(track, false, || true, || panic!("off cadence")),
                Some(true)
            );
            assert_eq!(sampled_latch(track, true, || true, || false), Some(false));
        }
        assert!(track_unlatched(true, false, true));
    }
}
