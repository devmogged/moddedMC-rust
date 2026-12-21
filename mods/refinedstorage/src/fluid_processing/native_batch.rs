//! Release processing input vectors for a single ordinary vanilla receiver.
use super::{Resource, Runtime};
use crate::{mixed_export::native_stack, stack::Stack, transfer::Endpoint};
use moddedmc_api::{
    Pos,
    containers::{self, MixedItemBatch},
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

pub(super) fn eligible(api: Runtime, state: u32) -> bool {
    api.content.describe_state(state).is_some_and(|full| {
        let id = full.split('[').next().unwrap_or("");
        id == "minecraft:barrel"
            || (matches!(id, "minecraft:chest" | "minecraft:trapped_chest")
                && full.contains("type=single"))
    })
}

/// Select only orders whose active external layouts have known ordinary receivers.
/// Other machines keep their released executor; never sequentially write a batch
/// to a negotiated native receiver from that fallback.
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
        if task.patterns.iter().filter(|p| p.layout.external).all(|p| {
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
                if !ordinary_target(api, world, root) {
                    return false;
                }
                found = true;
            }
            found
        }) {
            selected.insert(task.id);
        }
    }
    selected
}

fn ordinary_target(api: Runtime, world: World<'_>, root: Pos) -> bool {
    let Some(pos) = crate::loaded_node(api, world, root)
        .ok()
        .flatten()
        .and_then(|n| crate::network::neighbor(root, n.face))
    else {
        return false;
    };
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    world.read(&[pos], &mut state) && eligible(api, state[0])
}

/// A mixed-topology task may still be handled by the earlier executor. Decline
/// this native candidate instead of paying a prefix, while trying other sinks.
pub(crate) fn guard_ordinary(api: Runtime, world: World<'_>, root: Pos, inputs: usize) -> bool {
    inputs > 1
        && containers::require_mixed_item_batch().is_ok()
        && ordinary_target(api, world, root)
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
    payment: MixedItemBatch,
    require_empty: bool,
) -> Option<Proposal> {
    // Ordinary container lookup can resolve a deferred loot table. Inspect the real native
    // record before lookup; the Host independently refuses such a cell again at commit.
    if !containers::require_catalogue_bucket()
        .ok()?
        .can_inspect_native(world, target.pos, state)
    {
        return None;
    }
    let live = api.containers.at(world, target.pos, target.face)?;
    if live.slots()? != 27
        || (require_empty && (0..27).any(|slot| live.stack(slot).is_some_and(|s| !s.is_empty())))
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
        if max == 0 || left > max.checked_mul(27)? {
            return None;
        }
        for empty in [false, true] {
            for slot in 0..27 {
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
