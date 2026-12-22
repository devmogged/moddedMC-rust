//! Released lower-diagonal Basin outlets: items to native and add-on receivers; liquids to Basins.
//! Each queued liquid dose settles independently.

use std::collections::HashMap;

use fastnbt::Value;

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, EntitySnapshot, World},
    interaction::{UseOnBlock, UseResult},
    multi_entity_cas::{self, Participant},
};

use super::{BASIN_SLOTS, Basin, BasinStack, BasinTanks, FluidStack, ID, is_basin, max_stack};
use crate::{
    STACKS, StateIds, addon_item_input,
    belt_inventory::{self, BasinOutlet},
    chute, crusher, depot,
    fluids::item_drain,
    kinetics::{Kind, Kinetics, offset},
    millstone, saw_processing, weighted_ejector,
};

// Catnip Iterate.horizontalDirections uses Direction.from2DDataValue
// 0..4; BasinBlockEntity.updateSpoutput keeps the last eligible side.
const SIDES: [(&str, [i32; 3]); 4] = [
    ("south", [0, 0, 1]),
    ("west", [-1, 0, 0]),
    ("north", [0, 0, -1]),
    ("east", [1, 0, 0]),
];

const OUTLET_FACES: [u8; 4] = [3, 4, 2, 5];

const PREFERRED: &str = "PreferredSpoutput";
const DISABLED: &str = "DisabledSpoutput";
const CLICKED: [&str; 6] = ["DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"];

#[derive(Clone, Copy, Default)]
pub(super) struct Policy {
    preferred: Option<usize>,
    disabled: u8,
    has_pending_items: bool,
}

fn face_index(face: &Value) -> Option<usize> {
    let Value::String(face) = face else {
        return None;
    };
    SIDES
        .iter()
        .position(|(name, _)| face.eq_ignore_ascii_case(name))
}

impl Policy {
    pub(super) fn load(data: &HashMap<String, Value>) -> Self {
        let mut policy = Self {
            preferred: data.get(PREFERRED).and_then(face_index),
            disabled: 0,
            has_pending_items: matches!(data.get(ITEM_OVERFLOW), Some(Value::List(items)) if !items.is_empty()),
        };
        if let Some(Value::List(faces)) = data.get(DISABLED) {
            for side in faces.iter().filter_map(face_index) {
                policy.disabled |= 1 << side;
            }
        }
        policy
    }

    fn choose<T>(self, mut test: impl FnMut(usize) -> Option<T>) -> Option<(usize, T)> {
        if let Some(side) = self.preferred
            && let Some(value) = test(side)
        {
            return Some((side, value));
        }
        (0..SIDES.len()).rev().find_map(|side| {
            if self.disabled & (1 << side) != 0 || self.preferred == Some(side) {
                return None;
            }
            Some((side, test(side)?))
        })
    }
}

pub(crate) fn wrench(
    context: &UseOnBlock<'_>,
    states: &StateIds,
    original: u32,
) -> Option<UseResult> {
    let state = states.by_id.get(&original)?;
    if state.block != ID {
        return None;
    }
    let &face = CLICKED.get(usize::from(context.face))?;
    let world = context.world;
    let pos = context.position;
    let Some(mut basin) = Basin::load(world, pos) else {
        return Some(UseResult::Fail);
    };
    let preferred = Value::String(face.into());
    let is_current = state
        .selector
        .strip_suffix(']')
        .and_then(|key| key.rsplit_once('='))
        .is_some_and(|(_, name)| name.eq_ignore_ascii_case(face));
    let disabled = basin
        .data
        .entry(DISABLED.into())
        .or_insert_with(|| Value::List(Vec::new()));
    let Value::List(disabled) = disabled else {
        return Some(UseResult::Fail);
    };
    disabled.retain(|value| value != &preferred);
    if is_current {
        disabled.push(preferred.clone());
        if basin.data.get(PREFERRED) == Some(&preferred) {
            basin.data.remove(PREFERRED);
        }
    } else {
        basin.data.insert(PREFERRED.into(), preferred);
    }
    let policy = Policy::load(&basin.data);
    if !basin.save(world, pos) {
        return Some(UseResult::Fail);
    }
    let (next, queue_local_fluid) = crate::with_world(world, |kinetics| {
        outlet_choice(world, states, kinetics, pos, policy)
    })
    .map_or(("down", false), |(face, target)| {
        (face, matches!(target, Receiver::ItemDrain(..)))
    });
    set_facing(world, states, pos, original, next, queue_local_fluid);
    Some(UseResult::Success)
}

fn outlet_choice(
    world: World<'_>,
    states: &StateIds,
    kinetics: &Kinetics,
    pos: Pos,
    policy: Policy,
) -> Option<(&'static str, Receiver)> {
    let (side, target) = policy.choose(|side| {
        let target = receiver(world, states, pos, side)?;
        if let Receiver::Belt(target, aperture) = target
            && !belt_inventory::accepts_basin_outlet(kinetics, target, OUTLET_FACES[side], aperture)
        {
            return None;
        }
        Some(target)
    })?;
    Some((SIDES[side].0, target))
}

fn receiver(world: World<'_>, states: &StateIds, pos: Pos, side: usize) -> Option<Receiver> {
    let across = offset(pos, SIDES[side].1);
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
    } else if matches!(states.kind(cells[1]), Some(Kind::Belt(_))) {
        Receiver::Belt(below, BasinOutlet::Open)
    } else if states.kind(cells[1]) == Some(Kind::Millstone) {
        Receiver::Millstone(below)
    } else if matches!(states.kind(cells[1]), Some(Kind::Saw(block)) if block.facing == 1) {
        Receiver::Saw(below)
    } else if states
        .by_id
        .get(&cells[1])
        .is_some_and(|s| s.block == item_drain::ID)
    {
        Receiver::ItemDrain(below, OUTLET_FACES[side])
    } else if matches!(states.kind(cells[1]), Some(Kind::WeightedEjector(_))) {
        Receiver::Ejector(below)
    } else if chute::supports_direct_input(world, states, below, cells[1]) {
        Receiver::Chute(below)
    } else if crusher::basin_intake_facing(states, cells[1], OUTLET_FACES[side]).is_some() {
        Receiver::Crusher(below, OUTLET_FACES[side])
    } else if addon_item_input::accepts_state(cells[1]) {
        Receiver::Addon(below, OUTLET_FACES[side] ^ 1)
    } else {
        return None;
    };
    // A funnel along the outlet explicitly blocks it. Other orientations
    // use the lower receiver's direct-input predicate, not collision.
    if let Some(funnel) = states.funnels.get(&cells[0]) {
        if funnel.faces(OUTLET_FACES[side]) {
            return None;
        }
        return match target {
            Receiver::Belt(below, _) => Some(Receiver::Belt(below, BasinOutlet::ThroughFunnel)),
            other => Some(other),
        };
    }
    world
        .collision_shape(across)
        .is_some_and(|boxes| boxes.is_empty())
        .then_some(target)
}

#[derive(Clone, Copy)]
enum Receiver {
    Basin(Pos),
    Depot(Pos),
    Belt(Pos, BasinOutlet),
    Chute(Pos),
    Millstone(Pos),
    Saw(Pos),
    ItemDrain(Pos, u8),
    Ejector(Pos),
    Crusher(Pos, u8),
    Addon(Pos, u8),
}

pub(super) fn tick(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    managed: &mut bool,
    policy: Policy,
) {
    let Some(states) = crate::states() else {
        return;
    };
    let mut current = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut current) || !is_basin(states, current[0]) {
        return;
    }
    let candidates = outlet_choice(world, states, kinetics, pos, policy);
    if let Some((face, target)) = candidates {
        *managed = true;
        if !set_facing(
            world,
            states,
            pos,
            current[0],
            face,
            matches!(target, Receiver::ItemDrain(..)),
        ) {
            return;
        }
        match target {
            Receiver::Basin(target) => forward_outputs(world, states, pos, target),
            Receiver::Depot(target) => forward_to_depot(world, states, kinetics, pos, target),
            Receiver::Chute(target) => {
                if let Some(chute) = kinetics.chutes.entries.get_mut(&target)
                    && let Some(item) =
                        settle_paid_item(world, states, pos, target, |before, item| {
                            chute.prepare_basin_arrival(world, states, target, before, item)
                        })
                {
                    chute.apply_basin_arrival(item);
                }
            }
            Receiver::Millstone(target) => {
                if let Some(mill) = kinetics
                    .get_mut(target)
                    .and_then(|be| be.millstone.as_deref_mut())
                    && let Some(next) =
                        settle_paid_item(world, states, pos, target, |before, item| {
                            if states.kind(before.state) != Some(Kind::Millstone) {
                                return None;
                            }
                            millstone::prepare_basin_arrival(mill, before, item)
                        })
                {
                    *mill = next;
                }
            }
            Receiver::Saw(target) => {
                if let Some(kinetic) = kinetics.get_mut(target)
                    && let Some(next) = settle_paid_item(
                        world,
                        states,
                        pos,
                        target,
                        |before, item| {
                            if !matches!(states.kind(before.state), Some(Kind::Saw(block)) if block.facing == 1)
                            {
                                return None;
                            }
                            saw_processing::prepare_basin_arrival(
                                kinetic.saw_processing.as_deref(),
                                before,
                                item,
                            )
                        },
                    )
                {
                    kinetic.saw_processing = Some(Box::new(next));
                }
            }
            Receiver::ItemDrain(target, direction) => {
                if let Some(drain) = kinetics.item_drains.get_mut(&target)
                    && let Some(next) =
                        settle_paid_item(world, states, pos, target, |before, item| {
                            if !states
                                .by_id
                                .get(&before.state)
                                .is_some_and(|s| s.block == item_drain::ID)
                            {
                                return None;
                            }
                            drain.prepare_basin_arrival(before, direction, item)
                        })
                {
                    *drain = next;
                }
            }
            Receiver::Ejector(target) => {
                let _ = settle_paid_item(world, states, pos, target, |before, item| {
                    let Kind::WeightedEjector(facing) = states.kind(before.state)? else {
                        return None;
                    };
                    let (accepted, saved) =
                        weighted_ejector::prepare_charged_arrival(before, facing, item)?;
                    Some((accepted, saved, ()))
                });
            }
            Receiver::Crusher(target, direction) => {
                if let Some(controller) = kinetics.crushers.get_mut(&target)
                    && let Some(next) =
                        settle_paid_item(world, states, pos, target, |before, item| {
                            let facing =
                                crusher::basin_intake_facing(states, before.state, direction)?;
                            controller.prepare_basin_arrival(facing, before, item)
                        })
                {
                    *controller = next;
                }
            }
            Receiver::Addon(target, face) => {
                let _ = settle_paid_item(world, states, pos, target, |before, item| {
                    let (accepted, saved) = addon_item_input::prepare(before, face, item)?;
                    Some((accepted, saved, ()))
                });
            }
            Receiver::Belt(target, aperture) => {
                if let Some(side) = SIDES.iter().position(|(side, _)| *side == face) {
                    forward_to_belt(
                        world,
                        states,
                        kinetics,
                        pos,
                        target,
                        OUTLET_FACES[side],
                        aperture,
                    );
                }
            }
        }
    } else {
        let mut down = states
            .by_id
            .get(&current[0])
            .is_some_and(|state| state.selector.ends_with("=down]"));
        if (*managed || policy.disabled != 0 || policy.has_pending_items)
            && set_facing(world, states, pos, current[0], "down", false)
        {
            *managed = false;
            down = true;
        }
        if down && policy.has_pending_items {
            eject_one_pending_item(world, states, pos);
        }
    }
}

fn set_facing(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    current: u32,
    face: &str,
    queue_local_fluid: bool,
) -> bool {
    let Some(next) = states
        .by_selector
        .get(&format!("{ID}[facing={face}]"))
        .copied()
    else {
        return false;
    };
    current == next
        || ((!queue_local_fluid || queue_drain_batches(world, states, pos, current))
            && world.write(&[BlockUpdate {
                position: pos,
                state: next,
                flags: content::UPDATE_ALL,
            }]) == 1)
}

fn queue_drain_batches(world: World<'_>, states: &StateIds, pos: Pos, current: u32) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    if before.state != current || !is_basin(states, current) {
        return false;
    }
    let Some(mut source) = Basin::from_bytes(&before.nbt) else {
        return false;
    };
    let Some(mut tanks) = BasinTanks::load(&source.data) else {
        return false;
    };
    if tanks.move_whole_outputs(|dose| queue_fluid(&mut source.data, dose)) == 0 {
        return true;
    }
    tanks.store(&mut source.data);
    source
        .saved()
        .is_some_and(|after| world.compare_entity(pos, &before, &after))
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
    let mut moved = forward_item_queue(&mut source, &mut destination);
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

pub(super) fn active_receiver_capabilities(
    world: World<'_>,
    pos: Pos,
    data: &HashMap<String, Value>,
) -> (bool, bool) {
    let Some(states) = crate::states() else {
        return (false, false);
    };
    let mut here = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut here) {
        return (false, false);
    }
    let Some(state) = states.by_id.get(&here[0]) else {
        return (false, false);
    };
    if state.block != ID {
        return (false, false);
    }
    let policy = Policy::load(data);
    let active = SIDES.iter().enumerate().find_map(|(side, &(face, _))| {
        if (policy.preferred == Some(side) || policy.disabled & (1 << side) == 0)
            && state
                .selector
                .strip_suffix(']')
                .is_some_and(|selector| selector.ends_with(face))
        {
            receiver(world, states, pos, side)
        } else {
            None
        }
    });
    // A Drain advertises a fluid capability horizontally, but explicitly
    // forbids filling it. The release pays into the spillway before the
    // capability rejects the dose, so leave those fluid batches queued.
    (
        active.is_some(),
        matches!(active, Some(Receiver::Basin(_) | Receiver::ItemDrain(..))),
    )
}

// The released Basin uses Overflow, separate from hand-accessible OutputItems.
const ITEM_OVERFLOW: &str = "Overflow";

fn valid_item(item: &Value) -> bool {
    BasinStack::from_nbt(item).is_some_and(|stack| stack.amount > 0)
}

pub(super) fn queue_item(data: &mut HashMap<String, Value>, item: Value) -> bool {
    let pending = data
        .entry(ITEM_OVERFLOW.into())
        .or_insert_with(|| Value::List(Vec::new()));
    let Value::List(pending) = pending else {
        return false;
    };
    if pending.len() >= QUEUE_LIMIT {
        return false;
    }
    pending.push(item);
    true
}

fn forward_item_queue(source: &mut Basin, destination: &mut Basin) -> bool {
    let Some(Value::List(items)) = source.data.get_mut(ITEM_OVERFLOW) else {
        return false;
    };
    let mut moved = false;
    items.retain_mut(|item| {
        let Some((stack, max)) = BasinStack::from_nbt(item).zip(max_stack(item)) else {
            return true;
        };
        let accepted = destination.inventories[0].insert_stack(&stack, max);
        if accepted == 0 {
            return true;
        }
        moved = true;
        if accepted == stack.amount {
            return false;
        }
        *item = belt_inventory::with_count(item, (stack.amount - accepted) as i32);
        true
    });
    moved
}

fn eject_one_pending_item(world: World<'_>, states: &StateIds, pos: Pos) {
    let Some(expected) = world.entity_snapshot(pos) else {
        return;
    };
    if !is_basin(states, expected.state)
        || !states
            .by_id
            .get(&expected.state)
            .is_some_and(|state| state.selector.ends_with("=down]"))
    {
        return;
    }
    let Some(mut source) = Basin::from_bytes(&expected.nbt) else {
        return;
    };
    let Some(Value::List(items)) = source.data.get_mut(ITEM_OVERFLOW) else {
        return;
    };
    let Some(index) = items.iter().position(valid_item) else {
        return;
    };
    let Ok(item) = fastnbt::to_bytes(&items.remove(index)) else {
        return;
    };
    let (Some(replacement), Ok(output)) = (source.saved(), multi_entity_cas::require_output())
    else {
        return;
    };
    if output.compare(
        world,
        &[Participant {
            position: pos,
            expected: &expected,
            replacement: &replacement,
        }],
        &[&item],
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.75,
            f64::from(pos.z) + 0.5,
        ],
        [0.0, 0.18, 0.0],
    ) {
        world.update_comparator_output(pos);
    }
}

pub(super) fn drop_items_on_removal(world: World<'_>, pos: Pos, data: &HashMap<String, Value>) {
    let (Some(stacks), Some(Value::List(items))) = (STACKS.get(), data.get(ITEM_OVERFLOW)) else {
        return;
    };
    for item in items.iter().filter(|item| valid_item(item)) {
        if let Ok(bytes) = fastnbt::to_bytes(item) {
            stacks.spawn(world, pos.center(), [0.0, 0.125, 0.0], &bytes);
        }
    }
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
    let Some((output, source_saved)) = take_paid_item(&source_before.nbt) else {
        return;
    };
    let Some((next_depot, depot_saved)) =
        depot::prepare_basin_arrival(kinetics, target, &target_before, &output)
    else {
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

fn settle_paid_item<T>(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    target: Pos,
    mut propose: impl FnMut(&EntitySnapshot, &Value) -> Option<(i32, Vec<u8>, T)>,
) -> Option<T> {
    let cas = multi_entity_cas::require().ok()?;
    let source_before = world.entity_snapshot(pos)?;
    if !is_basin(states, source_before.state) {
        return None;
    }
    let mut source = Basin::from_bytes(&source_before.nbt)?;
    let (origin, accepted, target_before, target_saved, update) = {
        let mut offered = paid_items(&source).peekable();
        offered.peek()?;
        let target_before = world.entity_snapshot(target)?;
        // Java continues through Overflow after a receiver rejects one batch.
        let (origin, accepted, target_saved, update) = offered.find_map(|(origin, item)| {
            let (accepted, saved, update) = propose(&target_before, &item)?;
            let accepted = u32::try_from(accepted).ok().filter(|&amount| amount > 0)?;
            Some((origin, accepted, saved, update))
        })?;
        (origin, accepted, target_before, target_saved, update)
    };
    debit_paid_item(&mut source, origin, accepted)?;
    let source_saved = source.saved()?;
    if !cas.compare(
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
        return None;
    }
    world.update_comparator_output(pos);
    world.update_comparator_output(target);
    Some(update)
}

#[derive(Clone, Copy)]
enum PaidSlot {
    Queue(usize),
    Inventory(usize),
}

fn paid_items(source: &Basin) -> impl Iterator<Item = (PaidSlot, Value)> {
    let queue: &[Value] = match source.data.get(ITEM_OVERFLOW) {
        Some(Value::List(items)) => items,
        _ => &[],
    };
    let ready = queue
        .iter()
        .enumerate()
        .filter(|(_, item)| valid_item(item))
        .map(|(index, item)| (PaidSlot::Queue(index), item.clone()));
    let inventory = (0..BASIN_SLOTS)
        .filter_map(|i| Some((PaidSlot::Inventory(i), source.inventories[1].slot(i)?.nbt())));
    ready.chain(inventory)
}

fn debit_paid_item(source: &mut Basin, origin: PaidSlot, amount: u32) -> Option<()> {
    match origin {
        PaidSlot::Queue(index) => {
            let Value::List(pending) = source.data.get_mut(ITEM_OVERFLOW)? else {
                return None;
            };
            let item = pending.get(index)?;
            let remaining = BasinStack::from_nbt(item)?.amount.checked_sub(amount)?;
            if remaining == 0 {
                pending.remove(index);
            } else {
                pending[index] = belt_inventory::with_count(item, remaining as i32);
            }
        }
        PaidSlot::Inventory(index) => {
            source.inventories[1].extract(index, amount, false)?;
        }
    }
    Some(())
}

fn take_paid_item(saved: &[u8]) -> Option<(Value, Vec<u8>)> {
    let mut source = Basin::from_bytes(saved)?;
    let (origin, item) = paid_items(&source).next()?;
    let amount = BasinStack::from_nbt(&item)?.amount;
    debit_paid_item(&mut source, origin, amount)?;
    Some((item, source.saved()?))
}

fn forward_to_belt(
    world: World<'_>,
    states: &StateIds,
    kinetics: &mut Kinetics,
    pos: Pos,
    target: Pos,
    outlet: u8,
    aperture: BasinOutlet,
) {
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    if !is_basin(states, before.state) {
        return;
    }
    let Some((output, saved)) = take_paid_item(&before.nbt) else {
        return;
    };
    let source = Participant {
        position: pos,
        expected: &before,
        replacement: &saved,
    };
    if belt_inventory::settle_basin_arrival(
        world, kinetics, target, outlet, aperture, output, source,
    )
    .is_some()
    {
        world.update_comparator_output(pos);
    }
}
