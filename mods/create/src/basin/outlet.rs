//! The released Basin's lower-diagonal output, when the receiver is another Basin.
//! Unported receiver types keep their existing behavior.

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, World},
    multi_entity_cas::{self, Participant},
};

use super::{BASIN_SLOTS, Basin, ID, is_basin, max_stack};
use crate::{StateIds, kinetics::offset};

// Catnip Iterate.horizontalDirections uses Direction.from2DDataValue
// 0..4; BasinBlockEntity.updateSpoutput keeps the last eligible side.
const SIDES: [(&str, [i32; 3]); 4] = [
    ("south", [0, 0, 1]),
    ("west", [-1, 0, 0]),
    ("north", [0, 0, -1]),
    ("east", [1, 0, 0]),
];

fn receiver(world: World<'_>, states: &StateIds, pos: Pos, delta: [i32; 3]) -> Option<Pos> {
    let across = offset(pos, delta);
    let below = offset(across, [0, -1, 0]);
    let mut cells = [content::UNLOADED_STATE; 2];
    if !world.read(&[across, below], &mut cells)
        || !is_basin(states, cells[1])
        || !world
            .collision_shape(across)
            .is_some_and(|boxes| boxes.is_empty())
    {
        return None;
    }
    Some(below)
}

pub(super) fn tick(world: World<'_>, pos: Pos, managed: &mut bool) {
    let Some(states) = crate::states() else {
        return;
    };
    let mut current = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut current) || !is_basin(states, current[0]) {
        return;
    }
    let candidates = SIDES
        .iter()
        .rev()
        .find_map(|&(face, delta)| Some((face, receiver(world, states, pos, delta)?)));
    if let Some((face, target)) = candidates {
        *managed = true;
        if !set_facing(world, states, pos, current[0], face) {
            return;
        }
        forward_items(world, states, pos, target);
    } else if *managed && set_facing(world, states, pos, current[0], "down") {
        *managed = false;
    }
}

fn set_facing(world: World<'_>, states: &StateIds, pos: Pos, current: u32, face: &str) -> bool {
    let Some(next) = states
        .by_selector
        .get(&format!("{ID}[facing={face}]"))
        .copied()
    else {
        return false;
    };
    current == next
        || world.write(&[BlockUpdate {
            position: pos,
            state: next,
            flags: content::UPDATE_ALL,
        }]) == 1
}

fn forward_items(world: World<'_>, states: &StateIds, pos: Pos, target: Pos) {
    let Ok(cas) = multi_entity_cas::require() else {
        return;
    };
    let Some(source_before) = world.entity_snapshot(pos) else {
        return;
    };
    if !is_basin(states, source_before.state) {
        return;
    }
    let Some(mut source) = Basin::from_bytes(&source_before.nbt) else {
        return;
    };
    if (0..BASIN_SLOTS).all(|slot| source.inventories[1].slot(slot).is_none()) {
        return;
    }
    let Some(target_before) = world.entity_snapshot(target) else {
        return;
    };
    if !is_basin(states, target_before.state) {
        return;
    }
    let Some(mut destination) = Basin::from_bytes(&target_before.nbt) else {
        return;
    };
    let mut moved = false;
    for slot in 0..BASIN_SLOTS {
        let Some(stack) = source.inventories[1].slot(slot).cloned() else {
            continue;
        };
        let Some(max) = max_stack(&stack.nbt()) else {
            continue;
        };
        let inserted = destination.inventories[0].insert_stack(&stack, max);
        if inserted == 0 {
            continue;
        }
        // Receiver accepts only its available amount; leave the remainder
        // in the upstream's saved output, not as a ground entity.
        if source.inventories[1]
            .extract(slot, inserted, false)
            .is_none()
        {
            return;
        }
        moved = true;
    }
    if !moved {
        return;
    }
    let Some(source_saved) = source.saved() else {
        return;
    };
    let Some(target_saved) = destination.saved() else {
        return;
    };
    if cas.compare(
        world,
        &[
            Participant {
                position: pos,
                expected: &source_before,
                replacement: &source_saved,
            },
            Participant {
                position: target,
                expected: &target_before,
                replacement: &target_saved,
            },
        ],
    ) {
        world.update_comparator_output(pos);
        world.update_comparator_output(target);
    }
}
