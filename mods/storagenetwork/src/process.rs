//! Processing cable: queue recipe inputs into an adjacent machine and return
//! its real output to linked storage. Its optional 3x3 Crafter mode fills exact
//! shaped-grid slots; vanilla recipe matching and redstone still perform craft.

use crate::{
    filter::{Filter, ProcessPhase},
    inventory::{self, SlotCheckpoint, Store},
    stack::Stack,
    topology::{Endpoint, Network, Role},
};
use moddedmc_api::{content::World, crafting::Crafting};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrafterStep {
    pub moved: u32,
    /// Adopt a pre-existing pattern when no transaction has already marked it loaded.
    pub loaded: Option<bool>,
    /// The previously loaded grid has been emptied by crafting or manual clearing.
    pub finished: bool,
}

/// Convert the persisted nine-cell row-major pattern to the exact input shape
/// expected by Minecraft's own datapack recipe matcher.
pub fn recipe_grid(pattern: &[Option<Stack>]) -> Option<Vec<Vec<u8>>> {
    if pattern.len() != 9 || pattern.iter().all(Option::is_none) {
        return None;
    }
    pattern
        .iter()
        .map(|cell| match cell {
            Some(item) if item.count == 1 => item.with_count(1),
            Some(_) => None,
            None => Some(Vec::new()),
        })
        .collect()
}

/// Validate all nine positions before taking a single item. A later unexpected stack
/// or disabled ingredient slot must block the earlier empty cells too.
fn missing_cells(
    store: &mut impl Store,
    machine: Endpoint,
    pattern: &[Option<Stack>],
) -> Option<Vec<usize>> {
    if store.slots(machine)? != 9 {
        return None;
    }
    let mut missing = Vec::new();
    for (slot, expected) in pattern.iter().enumerate() {
        match (expected, store.stack(machine, slot as u32)) {
            (None, None) => {}
            (Some(_), None) => missing.push(slot),
            (None, Some(_)) => return None,
            (Some(item), Some(raw)) => {
                let actual = Stack::parse(&raw)?;
                if actual.count != 1 || !actual.same_item(item) {
                    return None;
                }
            }
        }
    }
    Some(missing)
}

/// One journal decision moves the exact ingredient into the cable. A second
/// publishes it into the saved empty cell and clears the cable in the same write.
fn deliver_crafter_item(
    store: &mut impl Store,
    machine: Endpoint,
    staged: &Filter,
) -> Option<Filter> {
    let process = &staged.process;
    let item = process.escrow.as_ref()?;
    if process.escrow_source?.0 == machine.target {
        return None;
    }
    let mut delivered = staged.clone();
    delivered.process.index = 0;
    delivered.process.escrow = None;
    delivered.process.escrow_source = None;
    store
        .checkpoint_slot(SlotCheckpoint {
            cable: machine.cable,
            expected_filter: staged,
            replacement_filter: &delivered,
            endpoint: machine,
            slot: process.index as u32,
            expected: &[],
            moved: &item.raw,
            insert: true,
        })
        .then_some(delivered)
}

fn stage_crafter_item(
    store: &mut impl Store,
    entries: &[inventory::Entry],
    machine: Endpoint,
    policy: &Filter,
    slot: usize,
) -> Option<Filter> {
    let requested = policy.process.crafting_grid[slot].as_ref()?;
    for entry in entries {
        if entry.endpoint.target == machine.target || !entry.item.same_item(requested) {
            continue;
        }
        // Multiple grid cells can draw from the same stack in this pass.
        let Some(current) = store
            .stack(entry.endpoint, entry.slot)
            .and_then(|raw| Stack::parse(&raw))
            .filter(|item| item.same_item(requested))
        else {
            continue;
        };
        let mut staged = policy.clone();
        staged.process.crafting_loaded = true;
        staged.process.index = slot;
        staged.process.escrow = Some(requested.clone());
        staged.process.escrow_source = Some((entry.endpoint.target, entry.endpoint.face));
        if store.checkpoint_slot(SlotCheckpoint {
            cable: machine.cable,
            expected_filter: policy,
            replacement_filter: &staged,
            endpoint: entry.endpoint,
            slot: entry.slot,
            expected: &current.raw,
            moved: &requested.raw,
            insert: false,
        }) {
            return Some(staged);
        }
    }
    None
}

/// Supply one shaped 3?3 pattern. Vanilla still matches the recipe and handles redstone.
pub fn feed_crafter(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    crafting: Crafting,
    world: World<'_>,
) -> CrafterStep {
    let pattern = &policy.process.crafting_grid;
    let Some(grid) = recipe_grid(pattern) else {
        return CrafterStep::default();
    };
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let Some(missing) = missing_cells(store, machine, pattern) else {
        return CrafterStep::default();
    };
    if policy.process.escrow.is_some() {
        // A crash between debit and delivery may leave the entire grid empty.
        // Only the recorded cell may claim the ingredient, even for repeated items.
        let delivered = missing.contains(&policy.process.index)
            && deliver_crafter_item(store, machine, policy).is_some();
        return CrafterStep {
            moved: u32::from(delivered),
            ..CrafterStep::default()
        };
    }
    let empty = missing.len() == pattern.iter().flatten().count();
    if empty && policy.process.crafting_loaded {
        return CrafterStep {
            finished: true,
            ..CrafterStep::default()
        };
    }
    // A filled grid may predate checkpointed transfers or have been edited by a player.
    let mut step = CrafterStep {
        loaded: (!empty && !policy.process.crafting_loaded).then_some(true),
        ..CrafterStep::default()
    };
    if !policy.process.active()
        || missing.is_empty()
        || crafting
            .match_recipe(world, 3, 3, &grid)
            .and_then(|recipe| Stack::parse(&recipe.result))
            .is_none()
        || missing.iter().any(|&slot| {
            !store
                .insert_slot(machine, slot as u32, &grid[slot], true)
                .is_some_and(|rest| rest.is_empty())
        })
    {
        return step;
    }
    let Some(entries) = inventory::list(store, net) else {
        return step;
    };
    let mut current = policy.clone();
    for slot in missing {
        let Some(staged) = stage_crafter_item(store, &entries, machine, &current, slot) else {
            continue;
        };
        step.moved += 1;
        step.loaded = None; // The in-flight marker was committed with the source debit.
        let Some(delivered) = deliver_crafter_item(store, machine, &staged) else {
            break;
        };
        current = delivered;
    }
    step
}

/// Move one processing stack through the persisted cable escrow. The source
/// debit and escrow write share one journal transaction; destination insertion,
/// escrow clearing and stage progress share the next one.
pub fn step(store: &mut impl Store, net: &Network, cable: Endpoint, policy: &Filter) -> u32 {
    if cable.role != Role::Process
        || policy.patterns.is_empty()
        || policy.process.outputs.is_empty()
    {
        return 0;
    }
    if let Some(escrow) = &policy.process.escrow {
        return deliver_escrow(store, net, cable, policy, escrow);
    }
    if !policy.process.active() {
        return 0;
    }
    match policy.process.phase {
        ProcessPhase::Exporting => {
            let Some(pattern) = policy.patterns.get(policy.process.index) else {
                return 0;
            };
            escrow_input(store, net, cable, policy, pattern)
        }
        ProcessPhase::Importing => {
            let Some(output) = policy.process.outputs.get(policy.process.index) else {
                return 0;
            };
            escrow_output(store, cable, policy, output)
        }
    }
}

fn escrow_input(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    requested: &Stack,
) -> u32 {
    let Some(entries) = inventory::list(store, net) else {
        return 0;
    };
    for entry in entries {
        if !policy.matches(&entry.item, requested) {
            continue;
        }
        let remaining = requested.count.saturating_sub(policy.process.progress);
        let amount = remaining.min(entry.item.count);
        let Some(moved) = entry.item.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        replacement.process.escrow_source = Some((entry.endpoint.target, entry.endpoint.face));
        if store.checkpoint_slot(SlotCheckpoint {
            cable: cable.cable,
            expected_filter: policy,
            replacement_filter: &replacement,
            endpoint: entry.endpoint,
            slot: entry.slot,
            expected: &entry.item.raw,
            moved: &moved,
            insert: false,
        }) {
            return amount;
        }
    }
    0
}

fn escrow_output(store: &mut impl Store, cable: Endpoint, policy: &Filter, output: &Stack) -> u32 {
    let machine = Endpoint {
        face: policy.process.output_face,
        ..cable
    };
    let Some(slots) = store.slots(machine) else {
        return 0;
    };
    for slot in 0..slots.min(256) {
        let Some(raw) = store.stack(machine, slot) else {
            continue;
        };
        let Some(stack) = Stack::parse(&raw) else {
            continue;
        };
        if !policy.matches(&stack, output) {
            continue;
        }
        let remaining = output.count.saturating_sub(policy.process.progress);
        let amount = remaining.min(stack.count);
        let Some(moved) = stack.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        replacement.process.escrow_source = Some((machine.target, machine.face));
        if store.checkpoint_slot(SlotCheckpoint {
            cable: cable.cable,
            expected_filter: policy,
            replacement_filter: &replacement,
            endpoint: machine,
            slot,
            expected: &stack.raw,
            moved: &moved,
            insert: false,
        }) {
            return amount;
        }
    }
    0
}

fn deliver_escrow(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    escrow: &Stack,
) -> u32 {
    let Some((source, _)) = policy.process.escrow_source else {
        return 0;
    };
    let targets: Vec<Endpoint> = match policy.process.phase {
        ProcessPhase::Exporting => {
            let target = Endpoint {
                face: policy.process.input_face,
                ..cable
            };
            if target.target == source {
                Vec::new()
            } else {
                vec![target]
            }
        }
        ProcessPhase::Importing => net
            .local
            .endpoints
            .iter()
            .copied()
            .filter(|endpoint| endpoint.role == Role::Link && endpoint.target != source)
            .filter(|endpoint| {
                net.local
                    .filters
                    .get(&endpoint.cable)
                    .is_none_or(|filter| filter.allows(escrow))
            })
            .collect(),
    };
    let Some(required) = (match policy.process.phase {
        ProcessPhase::Exporting => policy.patterns.get(policy.process.index),
        ProcessPhase::Importing => policy.process.outputs.get(policy.process.index),
    }) else {
        return 0;
    };
    for target in targets {
        let Some(slots) = store.slots(target) else {
            continue;
        };
        let slots = if target.is_cradle() {
            1
        } else {
            slots.min(inventory::MAX_SLOTS as u32)
        };
        for slot in 0..slots {
            let expected = store.stack(target, slot).unwrap_or_default();
            let Some(remainder) = store.insert_slot(target, slot, &escrow.raw, true) else {
                continue;
            };
            let accepted = if remainder.is_empty() {
                escrow.count
            } else {
                let Some(rest) = Stack::parse(&remainder) else {
                    continue;
                };
                if !rest.same_item(escrow) || rest.count >= escrow.count {
                    continue;
                }
                escrow.count - rest.count
            };
            if accepted == 0 || accepted > required.count.saturating_sub(policy.process.progress) {
                continue;
            }
            let Some(moved) = escrow.with_count(accepted) else {
                continue;
            };
            let leftover = (accepted < escrow.count)
                .then(|| escrow.with_count(escrow.count - accepted))
                .flatten()
                .and_then(|raw| Stack::parse(&raw));
            let mut replacement = policy.clone();
            replacement.process.escrow = leftover;
            if replacement.process.escrow.is_none() {
                replacement.process.escrow_source = None;
            }
            replacement
                .process
                .advanced(policy.patterns.len(), required.count, accepted);
            if store.checkpoint_slot(SlotCheckpoint {
                cable: cable.cable,
                expected_filter: policy,
                replacement_filter: &replacement,
                endpoint: target,
                slot,
                expected: &expected,
                moved: &moved,
                insert: true,
            }) {
                return accepted;
            }
        }
    }
    0
}
