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

    fn inspect(self, world: World<'_>, target: Endpoint, state: u32) -> Option<u32> {
        // The native preflight checks both reciprocal, loaded half records without opening
        // deferred loot. A subsequent 54-slot check refuses a lone or replaced half.
        containers::require_catalogue_bucket()
            .ok()?
            .can_inspect_native(world, target.pos, state)
            .then_some(match self {
                Self::Single => 27,
                Self::Paired => 54,
            })
    }
}

/// What the actual machine contact can pay without invoking a mutable
/// foreign callback. Old v1 providers remain a compatibility alternative
/// for the already shipped native-mixed route.
#[derive(Clone, Copy)]
enum Admission {
    Native,
    Planned,
    Legacy,
}

fn admission(api: Runtime, world: World<'_>, root: Pos) -> Option<Admission> {
    let (endpoint, state) = receiver(api, world, root)?;
    if Receiver::at(api, state).is_some_and(|receiver| receiver.payment().is_some()) {
        Some(Admission::Native)
    } else if planned_target(api, world, endpoint, state) {
        Some(Admission::Planned)
    } else if registered_target(api, world, endpoint, state) {
        Some(Admission::Legacy)
    } else {
        None
    }
}

fn oversized(api: Runtime, resource: &Resource, amount: u64) -> bool {
    amount > u64::from(crate::STACK_CHUNK)
        || (amount > 1
            && resource
                .item()
                .and_then(|item| native_stack(item, 1))
                .and_then(|raw| api.stacks.info(&raw))
                .is_some_and(|info| amount > u64::from(info.max_count)))
}

fn pattern_batch(api: Runtime, pattern: &crate::task::TaskPattern<Resource>) -> bool {
    pattern.layout.ingredients.len() > 1
        || pattern
            .ingredients
            .values()
            .any(|chosen| chosen.entries().len() > 1)
        || pattern.layout.ingredients.iter().any(|ingredient| {
            ingredient
                .inputs
                .iter()
                .any(|resource| oversized(api, resource, ingredient.amount))
        })
}

/// Use the existing exact machine journal for a complete item Processing
/// order when a real multi-stack layout needs it and every external layout
/// has a transactional receiver. A duplicate
/// card with a cut or rejected receiver is only an alternative, not a reason
/// to pay a prefix at the first machine. Older native-mixed jobs keep their
/// prior v1 compatibility; newly admitted registered-only jobs need real
/// opted-in snapshots, not just the presence of a live handler.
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
            && !task.guarded_items
            && !super::uses_fluid(task)
            && task
                .patterns
                .iter()
                .any(|p| p.layout.external && pattern_batch(api, p))
    }) {
        let live = providers.get_or_insert_with(|| crate::patterns(api, world, net, false));
        let mut has_native = false;
        let mut has_planned = false;
        let mut all_legacy = true;
        let mut all_exact = true;
        for pattern in task.patterns.iter().filter(|p| p.layout.external) {
            let mut legacy = false;
            let mut exact = false;
            for (_, provider) in live
                .layouts
                .iter()
                .zip(&live.providers)
                .filter(|(layout, _)| *layout == &pattern.layout)
            {
                let Some(root) = crate::chaining_root(api, world, *provider) else {
                    continue;
                };
                match admission(api, world, root) {
                    Some(Admission::Native) => {
                        has_native = true;
                        legacy = true;
                        exact = true;
                    }
                    Some(Admission::Planned) => {
                        has_planned = true;
                        legacy = true;
                        exact = true;
                    }
                    Some(Admission::Legacy) => legacy = true,
                    None => {}
                }
            }
            all_legacy &= legacy;
            all_exact &= exact;
        }
        if (has_native && all_legacy) || (has_planned && all_exact) {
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

/// An opted-in foreign owner has both exact item plans, tied to this
/// physically loaded sided snapshot. Its live v1 handle is needed only to
/// compose the existing staged image proposals, never for execution.
fn planned_target(api: Runtime, world: World<'_>, target: Endpoint, state: u32) -> bool {
    let Some(before) = world
        .entity_snapshot(target.pos)
        .filter(|cell| cell.state == state)
    else {
        return false;
    };
    if crate::blocks::node(api.content, state)
        .is_some_and(|node| node.role == crate::Role::Interface)
    {
        return true;
    }
    let Ok(plans) = containers::require_snapshot_item_plans() else {
        return false;
    };
    containers::require_item_plans().is_ok()
        && plans
            .view(containers::ItemSnapshotCell {
                world,
                position: target.pos,
                face: target.face,
                before: &before,
            })
            .is_some_and(|view| view.slots != 0)
        && crate::item_exchange::ExternalSlots::open_readonly(api, world, target).is_some()
}

/// A mixed-topology task may still be handled by the earlier executor.
/// Decline a known atomic receiver's unsafe multi-stack vector there, while
/// allowing another real receiver to be tried. A single oversized quantity
/// is also a batch if the legacy loop would offer several native stacks.
pub(crate) fn guard_ordinary(
    api: Runtime,
    world: World<'_>,
    root: Pos,
    resources: &[(Resource, u64)],
) -> bool {
    let batch = resources.len() > 1
        || resources
            .iter()
            .any(|(resource, amount)| oversized(api, resource, *amount));
    batch
        && receiver(api, world, root).is_some_and(|(target, state)| {
            Receiver::at(api, state).is_some_and(|receiver| {
                // A paired native chest cannot safely receive a legacy prefix
                // even on a host predating the exact paired plan.
                matches!(receiver, Receiver::Paired) || receiver.payment().is_some()
            }) || planned_target(api, world, target, state)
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
    let slots = receiver.inspect(world, target, state)?;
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
