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
const INTERVAL: u64 = 10;
static ACTIVE: LazyLock<Mutex<HashMap<i32, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn nearby(world: World<'_>, center: Pos) -> bool {
    world.playing_jukebox_nearby(center, RANGE).unwrap_or(false)
}

pub fn forget(id: i32) {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub fn sweep(now: u64) {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|_, seen| now.saturating_sub(*seen) <= 40);
}

pub fn tick(world: World<'_>, mob: Entity<'_>, name: &str) -> bool {
    let (Some(mobs), Some(ai), Some(view)) = (MOBS.get(), MOB_AI.get(), mob.view()) else {
        return false;
    };
    let eligible = mob.flags() & ENTITY_ALIVE != 0
        && ai.target(mob).is_none()
        && if name == ivy::SPECIES {
            ivy::can_dance(world, mob)
        } else {
            eggs::is_juvenile(mob)
                && mobs.passengers(mob).is_empty()
                && roost::sleep_clip(mob.id()).is_none()
        };
    if !eligible {
        forget(mob.id());
        return false;
    }
    let now = tick_count();
    let dancing = if (now.wrapping_add(mob.id() as u64)).is_multiple_of(INTERVAL) {
        nearby(world, flight::cell(view.position))
    } else {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&mob.id())
    };
    if dancing {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mob.id(), now);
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
