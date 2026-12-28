//! The released Furnace's waste thresholds and actual last-operator recovery.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::{ContentEvent, UNLOADED, World},
    entities::{self, Entity},
    mobs,
};

const RECOVERY: &str = "alexscaves:alexscaves/stop_nuclear_furnace_meltdown";
const CRITERION: &str = "stop_nuclear_furnace_meltdown";

type Openers = HashMap<(usize, Pos), (u64, [u8; 16])>;
static OPENERS: LazyLock<Mutex<Openers>> = LazyLock::new(Mutex::default);

pub(super) const fn level(waste: i32) -> u8 {
    if waste >= 800 {
        3
    } else if waste >= 600 {
        2
    } else if waste >= 350 {
        1
    } else {
        0
    }
}

pub(super) fn remember(world: World<'_>, pos: Pos, incarnation: u64, player: Entity<'_>) {
    let Ok(mobs) = mobs::require() else {
        return;
    };
    let Some(id) = mobs.uuid(player) else {
        return;
    };
    OPENERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((world.id(), pos), (incarnation, id));
}

pub(super) fn cache_events(world: World<'_>, events: &[ContentEvent]) {
    let mut removed = events
        .iter()
        .filter(|event| {
            event.reason == UNLOADED
                || (super::is_core(event.previous) && !super::is_core(event.state))
        })
        .peekable();
    if removed.peek().is_none() {
        return;
    }
    let mut openers = OPENERS.lock().unwrap_or_else(PoisonError::into_inner);
    for event in removed {
        openers.remove(&(world.id(), event.position));
    }
}

pub(super) fn reward_recovery(world: World<'_>, pos: Pos, incarnation: u64) {
    let recent = OPENERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(world.id(), pos))
        .copied();
    let Some((_, opener)) = recent.filter(|(id, _)| *id == incarnation) else {
        return;
    };
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    let _ = entities.with_entity_uuid(world, opener, |_, player| {
        if player.as_player().is_some() {
            mobs.award_advancement(player, RECOVERY, CRITERION);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::level;

    #[test]
    fn exact_waste_bands_are_inclusive_at_release_thresholds() {
        assert_eq!(
            [349, 350, 599, 600, 799, 800, 1_000].map(level),
            [0, 1, 1, 2, 2, 3, 3]
        );
    }
}
