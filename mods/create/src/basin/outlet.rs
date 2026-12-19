//! Released lower-diagonal Basin outlets: items to Basins and Depots, liquids to Basins.
//! Each queued liquid dose settles independently.

use std::collections::HashMap;

use fastnbt::Value;

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, World},
    multi_entity_cas::{self, Participant},
};

use super::{BASIN_SLOTS, Basin, BasinTanks, FluidStack, ID, is_basin, max_stack};
use crate::{
    StateIds, depot,
    kinetics::{Kinetics, offset},
};

// Catnip Iterate.horizontalDirections uses Direction.from2DDataValue
// 0..4; BasinBlockEntity.updateSpoutput keeps the last eligible side.
const SIDES: [(&str, [i32; 3]); 4] = [
    ("south", [0, 0, 1]),
    ("west", [-1, 0, 0]),
    ("north", [0, 0, -1]),
    ("east", [1, 0, 0]),
];

fn receiver(world: World<'_>, states: &StateIds, pos: Pos, delta: [i32; 3]) -> Option<Receiver> {
    let across = offset(pos, delta);
    let below = offset(across, [0, -1, 0]);
    let mut cells = [content::UNLOADED_STATE; 2];
    if !world.read(&[across, below], &mut cells) {
        return None;
    }
    let target = if is_basin(states, cells[1]) {
        Receiver::Basin(below)
    } else if states
        .by_id
        .get(&cells[1])
        .is_some_and(|state| state.block == depot::ID)
    {
        Receiver::Depot(below)
    } else {
        return None;
    };
    world
        .collision_shape(across)
        .is_some_and(|boxes| boxes.is_empty())
        .then_some(target)
}

#[derive(Clone, Copy)]
enum Receiver {
    Basin(Pos),
    Depot(Pos),
}

pub(super) fn tick(world: World<'_>, kinetics: &mut Kinetics, pos: Pos, managed: &mut bool) {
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
        match target {
            Receiver::Basin(target) => forward_outputs(world, states, pos, target),
            Receiver::Depot(target) => forward_to_depot(world, states, kinetics, pos, target),
        }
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

fn forward_outputs(world: World<'_>, states: &StateIds, pos: Pos, target: Pos) {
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
    moved |= forward_fluids(&mut source, &mut destination);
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

// The released BasinBlockEntity persists the independent batches in FluidOverflow.
const FLUID_OVERFLOW: &str = "FluidOverflow";
const QUEUE_LIMIT: usize = 64;

pub(super) fn has_active_receiver(world: World<'_>, pos: Pos) -> bool {
    let Some(states) = crate::states() else {
        return false;
    };
    let mut here = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut here) {
        return false;
    }
    let Some(state) = states.by_id.get(&here[0]) else {
        return false;
    };
    if state.block != ID {
        return false;
    }
    SIDES.iter().any(|&(face, delta)| {
        state
            .selector
            .strip_suffix(']')
            .is_some_and(|selector| selector.ends_with(face))
            && matches!(
                receiver(world, states, pos, delta),
                Some(Receiver::Basin(_))
            )
    })
}

pub(super) fn queue_fluid(data: &mut HashMap<String, Value>, fluid: &FluidStack) -> bool {
    let Some(batch) = packed_fluid(fluid) else {
        return false;
    };
    let pending = data
        .entry(FLUID_OVERFLOW.to_owned())
        .or_insert_with(|| Value::List(Vec::new()));
    let Value::List(pending) = pending else {
        return false;
    };
    if pending.len() >= QUEUE_LIMIT {
        return false;
    }
    pending.push(batch);
    true
}

fn packed_fluid(fluid: &FluidStack) -> Option<Value> {
    if fluid.is_empty() {
        return None;
    }
    let amount = i32::try_from(fluid.amount).ok()?;
    let mut fields = HashMap::from([
        ("id".into(), Value::String(fluid.id.clone())),
        ("amount".into(), Value::Int(amount)),
    ]);
    if let Some(components) = &fluid.components {
        fields.insert("components".into(), components.clone());
    }
    Some(Value::Compound(fields))
}

fn unpack_fluid(batch: &Value) -> Option<FluidStack> {
    let Value::Compound(fields) = batch else {
        return None;
    };
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    let Value::Int(amount) = fields.get("amount")? else {
        return None;
    };
    let fluid = FluidStack {
        id: id.clone(),
        amount: u32::try_from(*amount).ok()?,
        components: fields.get("components").cloned(),
    };
    (!fluid.is_empty()).then_some(fluid)
}

fn forward_fluids(source: &mut Basin, receiver: &mut Basin) -> bool {
    let (Some(mut tanks), Some(mut target)) = (
        BasinTanks::load(&source.data),
        BasinTanks::load(&receiver.data),
    ) else {
        return false;
    };
    // Previously retained undirected tank outputs can leave on opening a route.
    let mut moved = tanks.forward_outlet_to(&mut target) != 0;
    if let Some(Value::List(pending)) = source.data.get_mut(FLUID_OVERFLOW) {
        pending.retain(|batch| {
            if unpack_fluid(batch).is_some_and(|fluid| target.offer_whole_input(&fluid)) {
                moved = true;
                false
            } else {
                true
            }
        });
    }
    if moved {
        tanks.store(&mut source.data);
        target.store(&mut receiver.data);
    }
    moved
}

fn forward_to_depot(
    world: World<'_>,
    states: &StateIds,
    kinetics: &mut Kinetics,
    pos: Pos,
    target: Pos,
) {
    let Ok(cas) = multi_entity_cas::require() else {
        return;
    };
    let Some(source_before) = world.entity_snapshot(pos) else {
        return;
    };
    let Some(target_before) = world.entity_snapshot(target) else {
        return;
    };
    if !is_basin(states, source_before.state)
        || !states
            .by_id
            .get(&target_before.state)
            .is_some_and(|state| state.block == depot::ID)
    {
        return;
    }
    let Some(mut source) = Basin::from_bytes(&source_before.nbt) else {
        return;
    };
    let Some((slot, stack)) =
        (0..BASIN_SLOTS).find_map(|i| Some((i, source.inventories[1].slot(i)?.clone())))
    else {
        return;
    };
    let Some((next_depot, depot_saved)) =
        depot::prepare_basin_arrival(kinetics, target, &target_before, &stack.nbt())
    else {
        return;
    };
    if source.inventories[1]
        .extract(slot, stack.amount, false)
        .is_none()
    {
        return;
    }
    let Some(source_saved) = source.saved() else {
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
                replacement: &depot_saved,
            },
        ],
    ) {
        kinetics.depots.insert(target, next_depot);
        world.update_comparator_output(pos);
        world.update_comparator_output(target);
    }
}
