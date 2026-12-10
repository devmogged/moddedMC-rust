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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrafterGridPlan {
    Blocked,
    Ready,
    Fill { slot: u32, count: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrafterStep {
    pub moved: u32,
    /// A changed persisted in-flight marker; not atomic with machine slot writes.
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

/// Plan the next exact Crafter slot fill without mutating either inventory.
/// Any unexpected item or overfilled slot blocks the entire pattern; shaped
/// positions and empty cells are never compacted or shifted.
pub fn crafter_grid_plan(pattern: &[Option<Stack>], actual: &[Option<Stack>]) -> CrafterGridPlan {
    if pattern.len() != 9 || actual.len() != 9 || pattern.iter().all(Option::is_none) {
        return CrafterGridPlan::Blocked;
    }
    for (slot, (expected, current)) in pattern.iter().zip(actual).enumerate() {
        match (expected, current) {
            (None, None) => {}
            (None, Some(_)) => return CrafterGridPlan::Blocked,
            (Some(_), None) => {
                return CrafterGridPlan::Fill {
                    slot: slot as u32,
                    count: 1,
                };
            }
            (Some(expected), Some(current)) => {
                if !current.same_item(expected) || current.count > expected.count {
                    return CrafterGridPlan::Blocked;
                }
                if current.count < expected.count {
                    return CrafterGridPlan::Fill {
                        slot: slot as u32,
                        count: expected.count - current.count,
                    };
                }
            }
        }
    }
    CrafterGridPlan::Ready
}

/// Fill one configured 3x3 pattern into a vanilla Crafter. The recipe matcher
/// is the world's real built-in/datapack matcher; this code only supplies the
/// ingredients. Vanilla redstone still triggers crafting and ejects the result.
pub fn feed_crafter(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    crafting: Crafting,
    world: World<'_>,
) -> CrafterStep {
    if cable.role != Role::Process {
        return CrafterStep::default();
    }
    let pattern = &policy.process.crafting_grid;
    let Some(grid) = recipe_grid(pattern) else {
        return CrafterStep::default();
    };
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let Some(slots) = store.slots(machine) else {
        return CrafterStep::default();
    };
    if slots != 9 {
        return CrafterStep::default();
    }
    let mut actual = Vec::with_capacity(9);
    for slot in 0..9 {
        match store.stack(machine, slot) {
            None => actual.push(None),
            Some(raw) => {
                let Some(item) = Stack::parse(&raw) else {
                    return CrafterStep::default();
                };
                actual.push(Some(item));
            }
        }
    }
    let empty = actual.iter().all(Option::is_none);
    if empty && policy.process.crafting_loaded {
        return CrafterStep {
            finished: true,
            ..CrafterStep::default()
        };
    }
    let plan = crafter_grid_plan(pattern, &actual);
    if plan == CrafterGridPlan::Blocked {
        return CrafterStep::default();
    }
    // A partial grid on restart may predate the persisted marker. Infer it from
    // the Crafter's actual slots so a crash after a successful transfer cannot
    // leave the recipe editable while ingredients remain staged.
    let mut loaded = (!empty && !policy.process.crafting_loaded).then_some(true);
    if !policy.process.active() {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    }
    let Some(recipe) = crafting.match_recipe(world, 3, 3, &grid) else {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    };
    if Stack::parse(&recipe.result).is_none() {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    }
    let Some(entries) = inventory::list(store, net) else {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    };
    let mut moved = 0u32;
    for (slot, expected) in pattern.iter().enumerate() {
        let Some(expected) = expected else {
            continue;
        };
        let have = actual[slot].as_ref().map_or(0, |item| item.count);
        if have >= expected.count {
            continue;
        }
        let needed = expected.count - have;
        let accepted = inventory::fill_slot_from_entries(
            store,
            &entries,
            machine,
            slot as u32,
            expected,
            needed,
        );
        moved = moved.saturating_add(accepted);
        if accepted == needed {
            // Avoid a second transfer to this cell during the same tick. The
            // next tick always reconstructs its view from the live inventory.
            actual[slot] = Some(expected.clone());
        }
    }
    if moved > 0 && !policy.process.crafting_loaded {
        loaded = Some(true);
    }
    CrafterStep {
        moved,
        loaded,
        finished: false,
    }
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
            .endpoints
            .iter()
            .copied()
            .filter(|endpoint| endpoint.role == Role::Link && endpoint.target != source)
            .filter(|endpoint| {
                net.filters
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
        for slot in 0..slots.min(inventory::MAX_SLOTS as u32) {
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
