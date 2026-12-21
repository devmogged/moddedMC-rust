//! Release processing input vectors for a single ordinary vanilla receiver.
use super::{Resource, Runtime};
use crate::{mixed_export::native_stack, stack::Stack, transfer::Endpoint};
use moddedmc_api::{
    Pos,
    containers::{self, MixedItemBatch},
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

#[derive(Clone, Copy)]
pub(super) enum Receiver {
    Single,
    Paired,
}

impl Receiver {
    pub(super) fn at(api: Runtime, state: u32) -> Option<Self> {
        let full = api.content.describe_state(state)?;
        let id = full.split('[').next()?;
        match id {
            "minecraft:barrel" => Some(Self::Single),
            "minecraft:chest" | "minecraft:trapped_chest" if full.contains("type=single") => {
                Some(Self::Single)
            }
            "minecraft:chest" | "minecraft:trapped_chest" => Some(Self::Paired),
            _ => None,
        }
    }

    pub(super) fn handles(self, input_kinds: usize) -> bool {
        self.payment().is_some() || (input_kinds > 1 && matches!(self, Self::Paired))
    }

    fn payment(self) -> Option<MixedItemBatch> {
        match self {
            Self::Single => containers::require_mixed_item_batch().ok(),
            Self::Paired => containers::require_paired_mixed_item_batch().ok(),
        }
    }

    fn inspect(self, api: Runtime, world: World<'_>, target: Endpoint, state: u32) -> Option<u32> {
        // Resolve both half records without opening native deferred loot. Do not present a
        // lone half, replaced peer or a partially unloaded chest as a 27-slot receiver.
        match self {
            Self::Single => containers::require_catalogue_bucket()
                .ok()?
                .can_inspect_native(world, target.pos, state)
                .then_some(27),
            Self::Paired => {
                containers::chest_pair(
                    api.content,
                    world,
                    target.pos,
                    &api.content.describe_state(state)?,
                )?;
                let probe = containers::require_archive_slot_transfer().ok()?;
                (probe.checkpointable_at(world, target.pos, target.face, 0)
                    && probe.checkpointable_at(world, target.pos, target.face, 27))
                .then_some(54)
            }
        }
    }
}

/// If an item order can use an ordinary batch receiver, every external layout
/// needs a transactional destination, not every copy of that layout. A duplicate
/// card may be attached to a registered machine or temporarily have no receiver.
/// Keep those alternatives in the same executor: a refusal cannot hide a later
/// eligible native receiver or pay any prefix before trying the next copy.
pub(crate) fn guarded_orders(
    api: Runtime,
    world: World<'_>,
    net: &crate::Network,
    tasks: &[crate::task::Task<Resource>],
) -> std::collections::HashSet<u64> {
    let mut selected = std::collections::HashSet::new();
    let mut providers = None;
    for task in tasks.iter().filter(|task| {
        task.state == crate::task::TaskState::Running
            && !super::uses_fluid(task)
            && task
                .patterns
                .iter()
                .any(|p| p.layout.external && p.layout.ingredients.len() > 1)
    }) {
        if containers::require_mixed_item_batch().is_err() {
            break;
        }
        let live = providers.get_or_insert_with(|| crate::patterns(api, world, net, false));
        let mut has_native = false;
        let staged = task.patterns.iter().filter(|p| p.layout.external).all(|p| {
            let mut found = false;
            for (_, provider) in live
                .layouts
                .iter()
                .zip(&live.providers)
                .filter(|(l, _)| *l == &p.layout)
            {
                let Some(root) = crate::chaining_root(api, world, *provider) else {
                    continue;
                };
                let Some((endpoint, state)) = receiver(api, world, root) else {
                    continue;
                };
                if Receiver::at(api, state).is_some_and(|receiver| receiver.payment().is_some()) {
                    has_native = true;
                    found = true;
                } else if registered_target(api, world, endpoint, state) {
                    found = true;
                }
            }
            found
        });
        if staged && has_native {
            selected.insert(task.id);
        }
    }
    selected
}

fn receiver(api: Runtime, world: World<'_>, root: Pos) -> Option<(Endpoint, u32)> {
    let node = crate::loaded_node(api, world, root).ok()??;
    let target = crate::transfer::endpoint(root, node.face)?;
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    (world.read(&[target.pos], &mut state) && state[0] != moddedmc_api::content::UNLOADED_STATE)
        .then_some((target, state[0]))
}

fn registered_target(api: Runtime, world: World<'_>, endpoint: Endpoint, state: u32) -> bool {
    world
        .entity_snapshot(endpoint.pos)
        .is_some_and(|cell| cell.state == state)
        && (crate::blocks::node(api.content, state)
            .is_some_and(|node| node.role == crate::Role::Interface)
            || (containers::require_item_plans().is_ok()
                && crate::item_exchange::ExternalSlots::open_readonly(api, world, endpoint)
                    .is_some()))
}

/// A mixed-topology task may still be handled by the earlier executor. Decline
/// this native candidate instead of paying a prefix, while trying other sinks.
pub(crate) fn guard_ordinary(api: Runtime, world: World<'_>, root: Pos, inputs: usize) -> bool {
    inputs > 1
        && receiver(api, world, root)
            .and_then(|(_, state)| Receiver::at(api, state))
            .is_some_and(|receiver| {
                // The old per-stack executor can leave a paid prefix in a double chest.
                // Refuse that physical topology even on an older Host without v2.
                matches!(receiver, Receiver::Paired) || receiver.payment().is_some()
            })
}

struct Offer {
    slot: u32,
    expected: Vec<u8>,
    offered: Vec<u8>,
}

pub(super) struct Proposal {
    payment: MixedItemBatch,
    require_empty: bool,
    target: Endpoint,
    state: u32,
    source: Pos,
    source_before: EntitySnapshot,
    offers: Vec<Offer>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    api: Runtime,
    world: World<'_>,
    source: Pos,
    target: Endpoint,
    state: u32,
    inputs: &[(Resource, u64)],
    receiver: Receiver,
    require_empty: bool,
) -> Option<Proposal> {
    let payment = receiver.payment()?;
    let slots = receiver.inspect(api, world, target, state)?;
    let live = api.containers.at(world, target.pos, target.face)?;
    if live.slots()? != slots
        || (require_empty && (0..slots).any(|slot| live.stack(slot).is_some_and(|s| !s.is_empty())))
    {
        return None;
    }
    let mut amounts: Vec<(&Stack, u64)> = Vec::new();
    for (resource, quantity) in inputs {
        let item = resource.item()?;
        if *quantity == 0 {
            return None;
        }
        if let Some((_, count)) = amounts.iter_mut().find(|(known, _)| known.same_item(item)) {
            *count = count.checked_add(*quantity)?;
        } else {
            amounts.push((item, *quantity));
        }
    }
    let mut offers = Vec::new();
    for (item, mut left) in amounts {
        let max = u64::from(api.stacks.info(&native_stack(item, 1)?)?.max_count);
        if max == 0 || left > max.checked_mul(u64::from(slots))? {
            return None;
        }
        for empty in [false, true] {
            for slot in 0..slots {
                if left == 0 {
                    break;
                }
                if offers.iter().any(|o: &Offer| o.slot == slot) {
                    continue;
                }
                let expected = live.stack(slot).unwrap_or_default();
                if expected.is_empty() != empty
                    || (!empty && !Stack::parse(&expected)?.same_item(item))
                {
                    continue;
                }
                let n = u32::try_from(left.min(max)).ok()?;
                let rest = live.insert(slot, &native_stack(item, n)?, true)?;
                let rem = if rest.is_empty() {
                    0
                } else {
                    Stack::parse(&rest).filter(|s| s.same_item(item))?.count
                };
                let paid = n.checked_sub(rem)?;
                if paid != 0 {
                    offers.push(Offer {
                        slot,
                        expected,
                        offered: native_stack(item, paid)?,
                    });
                    left -= u64::from(paid);
                }
            }
        }
        if left != 0 {
            return None;
        }
    }
    if offers.is_empty() {
        return None;
    }
    Some(Proposal {
        payment,
        require_empty,
        target,
        state,
        source,
        source_before: world.entity_snapshot(source)?,
        offers,
    })
}

impl Proposal {
    pub(super) fn settle<'a>(&'a self, world: World<'_>, cells: &mut Vec<Participant<'a>>) -> bool {
        if cells.iter().any(|p| p.position == self.target.pos) {
            return false;
        }
        if let Some(p) = cells.iter().find(|p| p.position == self.source) {
            if p.expected.state != self.source_before.state
                || p.expected.incarnation != self.source_before.incarnation
                || p.expected.nbt != self.source_before.nbt
            {
                return false;
            }
        } else {
            cells.push(Participant {
                position: self.source,
                expected: &self.source_before,
                replacement: &self.source_before.nbt,
            });
        }
        let offers: Vec<_> = self
            .offers
            .iter()
            .map(|o| containers::BatchCredit {
                slot: o.slot,
                expected: &o.expected,
                offered: &o.offered,
            })
            .collect();
        self.payment.credit(
            world,
            self.target.pos,
            self.target.face,
            self.state,
            self.require_empty,
            &offers,
            cells,
        )
    }
}
