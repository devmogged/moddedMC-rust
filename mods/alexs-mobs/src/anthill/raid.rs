//! Leafcutter nests as seen by AnteaterAIRaidNest (1.22.9).
use super::{
    Colony, HILLS, bottom_chamber, chamber_states, initial_occupants, release, replace,
    reward_fungus, state_at,
};
use crate::{anthill_workers, insects};
use moddedmc_api::{
    Pos, container_loot,
    content::{self, World},
    effects,
    entities::{self, Entity},
    mobs, stacks,
};

fn occupants(world: World<'_>, pos: Pos) -> usize {
    world
        .entity(pos)
        .and_then(|bytes| fastnbt::from_bytes::<Colony>(&bytes).ok())
        .map_or(0, |colony| colony.occupants.len())
}

fn populated(world: World<'_>, pos: Pos, state: u32) -> bool {
    initial_occupants(state).is_some_and(|initial| {
        if initial > 0 {
            crate::config::leafcutter_colony_size().min(initial as usize) >= 2
        } else {
            occupants(world, pos) >= 2
        }
    })
}

pub(crate) fn valid(world: World<'_>, pos: Pos) -> bool {
    state_at(world, pos).is_some_and(|state| {
        chamber_states().is_some_and(|states| states.contains(&state))
            || populated(world, pos, state)
    })
}

// The vanilla search checks vertical layers first, then square rings with
// signed axes in the order 0, 1, -1, 2, -2... . Rank loaded candidates instead
// of probing 67,473 cells for every anteater on an empty search.
fn search_key(origin: Pos, nest: Pos) -> Option<(u32, u32, u32, u32)> {
    let dx = nest.x - origin.x;
    let dy = nest.y + 1 - origin.y;
    let dz = nest.z - origin.z;
    let radius = dx.unsigned_abs().max(dz.unsigned_abs());
    if radius >= 32 || dy.unsigned_abs() > 8 {
        return None;
    }
    let rank = |n: i32| 2 * n.unsigned_abs() - u32::from(n > 0);
    Some((rank(dy), radius, rank(dx), rank(dz)))
}

pub(crate) fn nearest(world: World<'_>, origin: Pos) -> Option<Pos> {
    let dimension = world.dimension_id()?;
    let mut candidates = {
        let index = HILLS.lock().unwrap_or_else(|error| error.into_inner());
        let nests = index.get(dimension)?;
        nests
            .hills
            .keys()
            .chain(nests.chambers.iter())
            .filter_map(|&pos| Some((search_key(origin, pos)?, pos)))
            .collect::<Vec<_>>()
    };
    candidates.sort_unstable_by_key(|&(rank, _)| rank);
    candidates
        .into_iter()
        .map(|(_, pos)| pos)
        .find(|&pos| valid(world, pos))
}

fn agitate_workers(world: World<'_>, pos: Pos, raider: Entity<'_>) {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return;
    };
    let origin = [pos.x, pos.y, pos.z].map(f64::from);
    for id in entities.entities_matching(
        world,
        origin.map(|n| n - 15.),
        origin.map(|n| n + 15.),
        raider.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        entities.with_entity(world, id, |ant| {
            if mobs.kind(ant) == Some(insects::ANT) {
                anthill_workers::defend(world, ant, raider);
            }
        });
    }
}

fn dig_reward(world: World<'_>, raider: Entity<'_>) {
    let (Ok(loot), Ok(stacks), Some(view)) = (
        container_loot::require_entity_loot(),
        stacks::require(),
        raider.view(),
    ) else {
        return;
    };
    // This table uses THIS_ENTITY only, has no tool and no luck bonus.
    if let Some(drops) = loot.roll_gift(raider, "alexsmobs:gameplay/anteater_reward", None, 0.) {
        for stack in drops {
            let drift = || (crate::random(201) as f64 - 100.) * 0.0002;
            stacks.spawn(world, view.position, [drift(), 0.04, drift()], &stack);
        }
    }
}

fn dig_effect(world: World<'_>, pos: Pos, raider: Entity<'_>) {
    // 1.22.9 destroys then restores this block for feedback. Leave the same
    // block in place: recreating a hill here would lose the queen and its NBT.
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            pos.center(),
            "minecraft:block.gravel.break",
            effects::SOUND_BLOCKS,
            1.,
            1.,
        );
        fx.emit_game_event(
            world,
            "minecraft:block_destroy",
            pos.center(),
            Some(raider.id()),
        );
    }
}

/// Return true only when the anteater actually got a mouthful.
pub(crate) fn act(world: World<'_>, pos: Pos, raider: Entity<'_>, eat: bool) -> bool {
    let (Some(state), Some(states)) = (state_at(world, pos), chamber_states()) else {
        return false;
    };
    let full = states[5];
    if populated(world, pos, state) {
        // Release only workers, reusing the storage/rollback path for saved ants.
        if release(world, pos, |ant| !ant.queen, Some(raider)).is_none() {
            return false;
        }
        if !eat {
            dig_effect(world, pos, raider);
            dig_reward(world, raider);
            return false;
        }
        agitate_workers(world, pos, raider);
        if occupants(world, pos) == 0 {
            return false;
        }
        // TileEntityLeafcutterAnthill.shrinkFungus resets a mature bottom
        // chamber to zero. Partially grown chambers are not harvested.
        let bottom = bottom_chamber(world, pos, states);
        if state_at(world, bottom) == Some(full) {
            reward_fungus(world, bottom, full, states[0], pos);
        }
        true
    } else if states.contains(&state) {
        if !eat {
            dig_effect(world, pos, raider);
            return false;
        }
        let Some(dirt) = content::require()
            .ok()
            .and_then(|c| c.state("minecraft:coarse_dirt"))
        else {
            return false;
        };
        let changed = if state == full {
            reward_fungus(world, pos, full, dirt, pos)
        } else {
            replace(world, pos, state, dirt)
        };
        if changed {
            dig_effect(world, pos, raider);
            agitate_workers(world, pos, raider);
        }
        changed
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raid_search_order_matches_move_to_block_not_euclidean_distance() {
        let origin = Pos {
            x: -64,
            y: 70,
            z: 132,
        };
        let key = |x, y, z| search_key(origin, origin.offset(x, y - 1, z));
        assert!(key(31, 0, -31) < key(0, 1, 0));
        assert!(key(0, 0, 1) < key(0, 0, -1));
        assert!(key(0, 0, -1) < key(1, 0, 0));
        assert!(key(1, 0, -1) < key(-1, 0, 0));
        assert!(key(-31, 8, 31).is_some());
        assert!(key(31, -8, -31).is_some());
        assert!(key(32, 0, 0).is_none());
        assert!(key(0, -9, 0).is_none());
        assert!(key(0, 0, -32).is_none());
    }
}
