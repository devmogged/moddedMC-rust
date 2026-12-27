//! Measured external fluid iterations. Reuse the existing task's saved buffer
//! and settlement primitives so neither a tank credit nor a task debit can win alone.
use crate::{
    Runtime,
    autocrafting::{self, Resource},
    blocks, chaining_root, interface, loaded_node, network, sink_id,
    task::{Layout, SinkDetails, SinkResult, Sinks, Step, Storage, Task, TaskPattern, TaskState},
};
use moddedmc_api::{
    Pos,
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    fluid_world,
    multi_entity_cas::Participant,
    services::{fluid_handlers, item_fluid},
};
use std::cell::{Cell as Flag, RefCell};

mod native_batch;
pub(crate) use native_batch::{guard_ordinary, guarded_orders};
mod stock;
pub(crate) use stock::{
    LinkedBucketQuote, bucket_quote, linked_bucket_quote, monitor_bucket_quote, observe_requested,
    pending_quote, physical_contents, warm,
};

pub(crate) fn uses_fluid(task: &Task<Resource>) -> bool {
    task.measured_chain
        || matches!(task.resource, Resource::Fluid(_))
        || task
            .initial_requirements
            .entries()
            .iter()
            .chain(task.internal.entries())
            .any(|(key, _)| matches!(key, Resource::Fluid(_)))
        || task.patterns.iter().any(|pattern| {
            pattern.layout.ingredients.iter().any(|ingredient| {
                ingredient
                    .inputs
                    .iter()
                    .any(|key| matches!(key, Resource::Fluid(_)))
            })
        })
}

/// Ordinary initial reservations/refunds on a network with external item storage
/// use the same guarded stock movement as measured tasks. Ordinary external
/// machine recipes keep their own existing sink executor while running.
pub(crate) fn guarded(task: &Task<Resource>, external: bool) -> bool {
    task.guarded_items
        || uses_fluid(task)
        || (external
            && (task.state != TaskState::Running
                || task.patterns.iter().all(|p| !p.layout.external)))
}

pub(crate) fn supports(task: &Task<Resource>) -> bool {
    if !uses_fluid(task) {
        return true;
    }
    let supported = |pattern: &crate::task::TaskPattern<Resource>| {
        let layout = &pattern.layout;
        // Ordinary installed recipes already resolve their actual result and remainders
        // against live crafting/stonecutting/smithing. Keep all measured inputs and
        // outputs on the real external machine, never the in-memory recipe executor.
        !layout.ingredients.is_empty()
            && layout.ingredients.iter().all(|ingredient| {
                !ingredient.inputs.is_empty()
                    && (layout.external
                        || ingredient
                            .inputs
                            .iter()
                            .all(|key| matches!(key, Resource::Item(_))))
            })
            && (layout.external
                || layout
                    .outputs
                    .iter()
                    .chain(&layout.byproducts)
                    .all(|(key, _)| matches!(key, Resource::Item(_))))
    };
    let patterns = &task.patterns;
    let mut roots = patterns
        .iter()
        .enumerate()
        .filter_map(|(i, pattern)| pattern.root.then_some(i));
    let Some(root) = roots.next() else {
        return false;
    };
    if roots.next().is_some() || !patterns.iter().all(supported) {
        return false;
    }
    if patterns.len() == 1 {
        return true;
    }
    // Exact typed intermediate returns belong to the task's internal storage,
    // not a digital disk. Independent upstream machines may feed the same
    // final recipe; one producer may also supply more than one downstream step.
    connected_intermediates(
        root,
        patterns.len(),
        patterns.iter().map(|p| &p.layout),
        |consumer, index| Some(patterns.get(consumer)?.ingredients.get(&index)?.entries()),
        shared_water_coproduct(task, root).is_some(),
        shared_native_red_coproduct(task, root).is_some(),
    )
}

fn selected_amount(pattern: &TaskPattern<Resource>, key: &Resource) -> Option<u64> {
    pattern
        .ingredients
        .values()
        .flat_map(|selected| selected.entries())
        .filter(|(resource, _)| resource == key)
        .try_fold(0u64, |total, (_, amount)| total.checked_add(*amount))
}

fn output_amount(layout: &Layout<Resource>, key: &Resource) -> Option<u64> {
    layout
        .outputs
        .iter()
        .filter(|(resource, _)| resource == key)
        .try_fold(0u64, |total, (_, amount)| total.checked_add(*amount))
}

fn plain_water(resource: &Resource) -> bool {
    matches!(resource, Resource::Fluid(fluid)
        if fluid.id == "minecraft:water" && fluid.components.is_empty())
}

/// A released task keeps all dispatched child outputs in one exact resource
/// list. Two already-required external producers may therefore supply the
/// same plain water to one downstream iteration, without inventing an
/// attribution or a second custody record. Both uniquely needed item
/// co-products and the complete selected water must come from the children,
/// not from an initial stock reservation. Other ambiguous graphs stay out.
fn shared_water_coproduct(task: &Task<Resource>, root: usize) -> Option<()> {
    let consumer = task.patterns.get(root)?;
    let mut children = task
        .patterns
        .iter()
        .enumerate()
        .filter_map(|(index, pattern)| (index != root).then_some(pattern));
    let first = children.next()?;
    let second = children.next()?;
    if children.next().is_some()
        || ![consumer, first, second].iter().all(|pattern| {
            pattern.layout.external
                && pattern
                    .layout
                    .ingredients
                    .iter()
                    .all(|ingredient| ingredient.inputs.len() == 1)
                && matches!(&pattern.progress, crate::task::Progress::External(work)
                    if work.original_iterations == 1)
        })
    {
        return None;
    }
    let water = Resource::Fluid(crate::fluid_storage::Resource::vanilla("minecraft:water"));
    let first_water = output_amount(&first.layout, &water)?;
    let second_water = output_amount(&second.layout, &water)?;
    if first_water == 0
        || second_water == 0
        || task.initial_requirements.get(&water) != 0
        || selected_amount(consumer, &water)? != first_water.checked_add(second_water)?
    {
        return None;
    }
    let necessary_item = |producer: &TaskPattern<Resource>, other: &TaskPattern<Resource>| {
        producer.layout.outputs.iter().any(|(key, _)| {
            matches!(key, Resource::Item(_))
                && task.initial_requirements.get(key) == 0
                && output_amount(&other.layout, key) == Some(0)
                && output_amount(&consumer.layout, key) == Some(0)
                && selected_amount(consumer, key).is_some_and(|amount| {
                    amount > 0 && output_amount(&producer.layout, key) == Some(amount)
                })
        })
    };
    (necessary_item(first, second) && necessary_item(second, first)).then_some(())
}

fn exact_native_red(resource: &Resource) -> bool {
    matches!(resource, Resource::Fluid(fluid)
        if fluid.id == "railways:paint"
            && fluid.components.len() == 1
            && matches!(fluid.components.get("Color"),
                Some(fastnbt::Value::String(color)) if color == "red"))
}

/// A separately scoped native interoperability slice: the exact red Color,
/// one iteration, no initially supplied Paint, and two independent external
/// item inputs fund two indispensable item co-products and one full red
/// bucket each. Existing plain-water admission remains byte-for-byte.
fn shared_native_red_coproduct(task: &Task<Resource>, root: usize) -> Option<()> {
    let consumer = task.patterns.get(root)?;
    let mut children = task
        .patterns
        .iter()
        .enumerate()
        .filter_map(|(index, pattern)| (index != root).then_some(pattern));
    let first = children.next()?;
    let second = children.next()?;
    if children.next().is_some()
        || ![consumer, first, second].iter().all(|pattern| {
            pattern.layout.external
                && pattern.layout.byproducts.is_empty()
                && matches!(&pattern.progress, crate::task::Progress::External(work)
                    if work.original_iterations == 1)
        })
    {
        return None;
    }
    let red = Resource::Fluid(crate::fluid_storage::Resource {
        id: "railways:paint".into(),
        components: crate::settings::Compound::from([(
            "Color".into(),
            fastnbt::Value::String("red".into()),
        )]),
    });
    let measure = crate::fluid_storage::BUCKET;
    if !matches!(consumer.layout.outputs.as_slice(), [(Resource::Item(_), 1)])
        || consumer.layout.ingredients.len() != 4
        || consumer.layout.ingredients.iter().filter(|ingredient| {
            ingredient.amount == measure
                && ingredient.inputs.as_slice() == std::slice::from_ref(&red)
        }).count() != 2
        || consumer.layout.ingredients.iter().filter(|ingredient| {
            ingredient.amount == 1 && matches!(ingredient.inputs.as_slice(), [Resource::Item(_)])
        }).count() != 2
        || selected_amount(consumer, &red)? != measure.checked_mul(2)?
        || task.initial_requirements.get(&red) != 0
        || output_amount(&first.layout, &red)? != measure
        || output_amount(&second.layout, &red)? != measure
    {
        return None;
    }
    fn leaf_input(pattern: &TaskPattern<Resource>) -> Option<&Resource> {
        let [ingredient] = pattern.layout.ingredients.as_slice() else {
            return None;
        };
        let [input] = ingredient.inputs.as_slice() else {
            return None;
        };
        (ingredient.amount == 1
            && matches!(input, Resource::Item(_))
            && pattern.layout.outputs.len() == 2
            && pattern.layout.outputs.iter().any(|(resource, amount)| {
                matches!(resource, Resource::Item(_)) && *amount == 1
            }))
        .then_some(input)
    }
    let first_input = leaf_input(first)?;
    let second_input = leaf_input(second)?;
    // Admission is at the original plan, before paid task stock consumes
    // these declared initial requirements. Both exact leaf items are needed.
    if first_input == second_input
        || task.initial_requirements.entries().len() != 2
        || task.initial_requirements.get(first_input) != 1
        || task.initial_requirements.get(second_input) != 1
    {
        return None;
    }
    let necessary_item = |producer: &TaskPattern<Resource>, other: &TaskPattern<Resource>| {
        producer.layout.outputs.iter().any(|(key, amount)| {
            matches!(key, Resource::Item(_))
                && *amount == 1
                && task.initial_requirements.get(key) == 0
                && output_amount(&other.layout, key) == Some(0)
                && output_amount(&consumer.layout, key) == Some(0)
                && selected_amount(consumer, key) == Some(1)
        })
    };
    (necessary_item(first, second) && necessary_item(second, first)).then_some(())
}

fn connected_intermediates<'a>(
    root: usize,
    count: usize,
    layouts: impl Iterator<Item = &'a Layout<Resource>> + Clone,
    selected: impl Fn(usize, usize) -> Option<&'a [(Resource, u64)]>,
    shared_water: bool,
    shared_red: bool,
) -> bool {
    fn identity(key: &Resource) -> (bool, &str) {
        match key {
            Resource::Fluid(fluid) => (true, &fluid.id),
            Resource::Item(item) => (false, &item.id),
        }
    }
    let mut outputs = std::collections::HashMap::<_, Vec<_>>::new();
    for (provider, layout) in layouts.clone().enumerate() {
        for (resource, _) in &layout.outputs {
            outputs
                .entry(identity(resource))
                .or_default()
                .push((provider, resource));
        }
    }
    if root >= count {
        return false;
    }
    let mut upstream = vec![Vec::new(); count];
    let mut consumers = vec![0usize; count];
    let mut edges = std::collections::HashSet::new();
    for (consumer, layout) in layouts.enumerate() {
        for (index, ingredient) in layout.ingredients.iter().enumerate() {
            // AbstractTaskPattern keeps an order-preserving allocation per
            // ingredient. An ordinary recipe with two paid alternatives may
            // require a stored variant in one iteration and an exact child
            // output in the next. Only the actual calculator allocation is
            // authority here, never all the members of the allowed tag.
            let wanted: Vec<_> = match selected(consumer, index) {
                Some(chosen) => {
                    if chosen.is_empty()
                        || chosen
                            .iter()
                            .any(|(key, amount)| *amount == 0 || !ingredient.inputs.contains(key))
                    {
                        return false;
                    }
                    chosen.iter().map(|(key, _)| key).collect()
                }
                None if ingredient.inputs.len() == 1 => ingredient.inputs.iter().collect(),
                None => return false,
            };
            for wanted in wanted {
                let mut supplier = None;
                for &(provider, produced) in outputs.get(&identity(wanted)).into_iter().flatten() {
                    if produced != wanted {
                        continue;
                    }
                    // The single measured co-product exception already proves
                    // both producers have their own unique item dependency.
                    // It needs no new graph edge or return attribution.
                    if provider == consumer
                        || provider == root
                        || (supplier.is_some_and(|known| known != provider)
                            && !(consumer == root
                                && ((shared_water && plain_water(wanted))
                                    || (shared_red && exact_native_red(wanted)))))
                    {
                        return false;
                    }
                    supplier = Some(provider);
                }
                if let Some(provider) = supplier
                    && edges.insert((provider, consumer))
                {
                    upstream[consumer].push(provider);
                    consumers[provider] += 1;
                }
            }
        }
    }
    // Peel from the single requested product, releasing a shared supplier
    // only when all its consumers were visited. This rejects detached stages
    // and cycles, including cycles with an outgoing path to the root.
    let mut pending = vec![root];
    let mut visited = 0;
    while let Some(consumer) = pending.pop() {
        visited += 1;
        for &provider in &upstream[consumer] {
            consumers[provider] -= 1;
            if consumers[provider] == 0 {
                pending.push(provider);
            }
        }
    }
    visited == count
}

struct Cell {
    pos: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
}

impl Cell {
    fn participant(&self) -> Participant<'_> {
        Participant {
            position: self.pos,
            expected: &self.before,
            replacement: &self.after,
        }
    }
}

#[derive(Clone, Copy)]
enum LiveFluidOp {
    Dispatch {
        empty: bool,
    },
    /// A plain Empty-mode dispatch must retain the complete input, not
    /// merely receive the provider's ordinary accepted/Void amount.
    RetainedDispatch,
    Reserve,
    Refund,
}

impl LiveFluidOp {
    fn requires_empty(self) -> bool {
        matches!(
            self,
            Self::Dispatch { empty: true } | Self::RetainedDispatch
        )
    }

    fn retained(self) -> bool {
        matches!(self, Self::RetainedDispatch | Self::Refund)
    }

    fn inserts(self) -> bool {
        matches!(
            self,
            Self::Dispatch { .. } | Self::RetainedDispatch | Self::Refund
        )
    }
}

enum Staged {
    Storage(Cell),
    NativeBatch(native_batch::Proposal),
    Interface(Cell),
    LiveFluid {
        attachment: (Pos, EntitySnapshot),
        endpoint: crate::transfer::Endpoint,
        provider: EntitySnapshot,
        provider_cells: usize,
        fluid: item_fluid::Fluid,
        amount: u32,
        operation: LiveFluidOp,
    },
    Inventory {
        target: crate::transfer::Endpoint,
        state: u32,
        slot: u32,
        expected: Vec<u8>,
        moved: Vec<u8>,
        insert: bool,
        bridge: Option<Cell>,
    },
    ExternalItems {
        provider: Cell,
        bridge: Cell,
    },
    ExternalFluid {
        endpoint: crate::transfer::Endpoint,
        provider: EntitySnapshot,
        fluid: item_fluid::Fluid,
        amount: u32,
        insert: bool,
        bridge: Cell,
    },
    Vessel {
        pos: Pos,
        side: u8,
        state: u32,
        id: String,
        amount: u32,
    },
}

struct Stock<'a, 'w> {
    api: Runtime,
    world: World<'w>,
    net: &'a network::Network,
    staged: &'a RefCell<Option<Staged>>,
}

/// Locks belong to the *machine-side* provider, which need not own the task.
/// Keep the real dispatch / completion edge in the same settle as the task;
/// no independent lock save, and no payment or lock on a simulated insertion.
#[derive(Default)]
struct SinkLocks(Vec<(Pos, EntitySnapshot, bool)>);

impl SinkLocks {
    fn read(
        &self,
        world: World<'_>,
        site: Pos,
    ) -> Option<(EntitySnapshot, autocrafting::Autocrafter)> {
        if let Some((_, before, locked)) = self.0.iter().find(|(p, ..)| *p == site) {
            let mut state = autocrafting::from_nbt(&before.nbt)?;
            state.locked = *locked;
            return Some((before.clone(), state));
        }
        let before = world.entity_snapshot(site)?;
        let state = autocrafting::from_nbt(&before.nbt)?;
        Some((before, state))
    }

    fn stage(&mut self, site: Pos, before: EntitySnapshot, locked: bool) {
        if let Some(edit) = self.0.iter_mut().find(|(p, ..)| *p == site) {
            edit.2 = locked;
        } else {
            self.0.push((site, before, locked));
        }
    }

    fn finish(
        self,
        site: Pos,
        before: &EntitySnapshot,
        state: &mut autocrafting::Autocrafter,
    ) -> Option<Vec<Cell>> {
        let mut cells = Vec::new();
        for (pos, expected, locked) in self.0 {
            if pos == site {
                if expected.incarnation != before.incarnation
                    || expected.state != before.state
                    || expected.nbt != before.nbt
                {
                    return None;
                }
                state.locked = locked;
            } else {
                // A Never/high/low machine is still the exact physical route
                // witness, but the unchanged lock must not rewrite its NBT.
                let after = if autocrafting::from_nbt(&expected.nbt)?.locked == locked {
                    expected.nbt.clone()
                } else {
                    autocrafting::with_lock(&expected.nbt, locked)?
                };
                cells.push(Cell {
                    pos,
                    before: expected,
                    after,
                });
            }
        }
        Some(cells)
    }
}

struct Machines<'a, 'w> {
    patterns: &'a mut crate::Patterns<'w>,
    locks: SinkLocks,
    staged: &'a RefCell<Option<Staged>>,
    failed: &'a Flag<bool>,
}

/// Both fluid-only and mixed recipes compose exact proposals against one
/// registered sided receiver, never publish an accepted prefix, and only
/// require an item handler when the batch actually contains an item.
fn registered_fluid_inputs(
    api: Runtime,
    world: World<'_>,
    target: crate::transfer::Endpoint,
    before: &EntitySnapshot,
    inputs: &[(Resource, u64)],
    empty: bool,
) -> Option<Vec<u8>> {
    let slots = if inputs.iter().any(|(resource, _)| resource.item().is_some()) {
        Some(crate::item_exchange::ExternalSlots::open_readonly(
            api, world, target,
        )?)
    } else {
        None
    };
    let tanks = crate::fluid_storage::external_tanks(world, target)?;
    if tanks.is_empty() || (empty && tanks.iter().any(|t| t.amount != 0)) {
        return None;
    }
    let plans = fluid_world::require_provider_plans().ok()?;
    let mut staged = before.clone();
    for row in inputs {
        match &row.0 {
            Resource::Item(_) => {
                staged.nbt =
                    slots
                        .as_ref()?
                        .machine_batch(api, &staged, std::slice::from_ref(row), empty)?
            }
            Resource::Fluid(resource) => {
                let n = u32::try_from(row.1).ok().filter(|v| *v > 0)?;
                let key = item_fluid::Fluid {
                    id: resource.id.clone(),
                    components: if resource.components.is_empty() {
                        Vec::new()
                    } else {
                        fastnbt::to_bytes(&resource.components).ok()?
                    },
                };
                let next = plans.plan(world, (target.pos, target.face, &staged), &key, n, true)?;
                let original =
                    fastnbt::from_bytes::<crate::settings::Compound>(&staged.nbt).ok()?;
                if fastnbt::from_bytes::<crate::settings::Compound>(&next).ok()? == original {
                    return None;
                }
                staged.nbt = next;
                if empty {
                    // A voiding provider may accept a fill without retaining it.
                    // The exact drain must succeed; its postimage may normalize
                    // empty slots, so it need not have the original NBT encoding.
                    let drained =
                        plans.plan(world, (target.pos, target.face, &staged), &key, n, false)?;
                    if fastnbt::from_bytes::<crate::settings::Compound>(&drained).ok()?
                        == fastnbt::from_bytes::<crate::settings::Compound>(&staged.nbt).ok()?
                    {
                        return None;
                    }
                }
            }
        }
    }
    Some(staged.nbt)
}

impl Machines<'_, '_> {
    fn predict(
        &self,
        root: Pos,
        machine: &EntitySnapshot,
        inputs: &[(Resource, u64)],
        lock: autocrafting::LockMode,
    ) -> Option<Staged> {
        let api = self.patterns.api;
        let world = self.patterns.world;
        let node = loaded_node(api, world, root).ok()??;
        let pos = network::neighbor(root, node.face)?;
        let side = node.face ^ 1;
        let mut state = [UNLOADED_STATE];
        if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        if blocks::node(api.content, state[0])
            .is_some_and(|node| node.role == crate::Role::Interface)
        {
            let before = world
                .entity_snapshot(pos)
                .filter(|before| before.state == state[0])?;
            let after = interface::Interface::plan_processing_batch(&before.nbt, inputs)?;
            return Some(Staged::Interface(Cell { pos, before, after }));
        }
        if inputs.len() > 1 && inputs.iter().any(|(r, _)| matches!(r, Resource::Fluid(_))) {
            let before = world
                .entity_snapshot(pos)
                .filter(|cell| cell.state == state[0])?;
            let target = crate::transfer::Endpoint { pos, face: side };
            let empty = lock == autocrafting::LockMode::UntilConnectedMachineIsEmpty;
            if empty && crate::machine_empty(api, world, root) != Some(true) {
                return None;
            }
            let after = registered_fluid_inputs(api, world, target, &before, inputs, empty)?;
            return Some(Staged::Storage(Cell { pos, before, after }));
        }
        // A registered, single-cell sided storage can receive more than one
        // item kind in a single transaction; never publish a successful prefix.
        if inputs.iter().all(|(resource, _)| resource.item().is_some())
            && let Some(before) = world.entity_snapshot(pos)
        {
            let endpoint = crate::transfer::Endpoint { pos, face: side };
            let slots = crate::item_exchange::ExternalSlots::open_readonly(api, world, endpoint)?;
            let empty_lock = lock == autocrafting::LockMode::UntilConnectedMachineIsEmpty;
            if empty_lock && crate::machine_empty(api, world, root) != Some(true) {
                return None;
            }
            let after = slots.machine_batch(api, &before, inputs, empty_lock)?;
            return Some(Staged::Storage(Cell { pos, before, after }));
        }
        if inputs.iter().all(|(resource, _)| resource.item().is_some())
            && let Some(receiver) = native_batch::Receiver::at(api, state[0])
            && receiver.handles(inputs.len())
        {
            return native_batch::plan(
                api,
                world,
                root,
                crate::transfer::Endpoint { pos, face: side },
                state[0],
                inputs,
                receiver,
                lock == autocrafting::LockMode::UntilConnectedMachineIsEmpty,
            )
            .map(Staged::NativeBatch);
        }
        // An item-only step is still part of a measured task when another
        // recipe supplies its ingredient. Do not route that paid return to a
        // disk or pay it in part if an ordinary native machine cannot accept it.
        if let [(Resource::Item(item), amount)] = inputs {
            return native_item_input(
                api,
                world,
                crate::transfer::Endpoint { pos, face: side },
                state[0],
                item,
                *amount,
            );
        }
        // A foreign fluid handler must also accept its whole batch.
        let [(Resource::Fluid(resource), amount)] = inputs else {
            return None;
        };
        let qty = u32::try_from(*amount).ok().filter(|amount| *amount > 0)?;
        let fluid = crate::fluid_storage::as_provider_fluid(resource)?;
        if let Some(before) = world
            .entity_snapshot(pos)
            .filter(|before| before.state == state[0])
        {
            let target = crate::transfer::Endpoint { pos, face: side };
            let empty_lock = lock == autocrafting::LockMode::UntilConnectedMachineIsEmpty;
            // The already shipped V7 retained planner covers a complete
            // ordinary loaded column, including a plain resource at an upper
            // member. Its positive prefix must equal this whole iteration.
            // Do not reinterpret an explicit refusal as legacy permission.
            if empty_lock
                && fluid.components.is_empty()
                && let Ok(transfer) = fluid_world::require_live_retained_provider_transfer()
            {
                use fluid_world::LiveFluidQuote;
                match transfer.quote(world, (pos, side, &before), &fluid, qty) {
                    LiveFluidQuote::Unsupported => {}
                    LiveFluidQuote::Amount {
                        amount,
                        provider_cells,
                    } if amount == qty => {
                        return Some(Staged::LiveFluid {
                            attachment: (root, machine.clone()),
                            endpoint: target,
                            provider: before,
                            provider_cells,
                            fluid,
                            amount,
                            operation: LiveFluidOp::RetainedDispatch,
                        });
                    }
                    _ => return None,
                }
            }
            // An ordinary live quote describes accepted amount, not retained
            // amount. Preserve the pre-existing typed dispatch and the older
            // reversible single-cell plain Empty-mode probe.
            if (!empty_lock || !fluid.components.is_empty())
                && let Ok(transfer) = fluid_world::require_live_provider_transfer()
            {
                use fluid_world::LiveFluidQuote;
                match transfer.quote(world, (pos, side, &before), &fluid, qty, true) {
                    LiveFluidQuote::Unsupported => {}
                    LiveFluidQuote::Amount {
                        amount,
                        provider_cells,
                    } if amount == qty => {
                        if empty_lock && crate::machine_empty(api, world, root) != Some(true) {
                            return None;
                        }
                        return Some(Staged::LiveFluid {
                            attachment: (root, machine.clone()),
                            endpoint: target,
                            provider: before,
                            provider_cells,
                            fluid,
                            amount,
                            operation: LiveFluidOp::Dispatch { empty: empty_lock },
                        });
                    }
                    // Processing requests a complete iteration. A foreign
                    // grouped store may accept a prefix for ordinary IO, but
                    // that must not pay any part of this pattern or its lock.
                    _ => return None,
                }
            }
            // The released single-cell route still serves providers with no
            // live planner and older hosts.
            let tanks = crate::fluid_storage::external_tanks(world, target)?;
            if tanks.is_empty() {
                return None;
            }
            let plans = fluid_world::require_provider_plans().ok()?;
            let filled = EntitySnapshot {
                state: before.state,
                incarnation: before.incarnation,
                nbt: plans.plan(world, (pos, side, &before), &fluid, qty, true)?,
            };
            if lock == autocrafting::LockMode::UntilConnectedMachineIsEmpty {
                // A successful offer alone might be a voiding policy. Starting
                // with an actually empty machine, make the provider demonstrate
                // that the full exact resource remains in its proposed state.
                // The inverse is purely a simulation; only the fill is paid.
                if tanks.iter().any(|tank| tank.amount != 0)
                    || crate::machine_empty(api, world, root) != Some(true)
                    || plans.plan(world, (pos, side, &filled), &fluid, qty, false)? == filled.nbt
                {
                    return None;
                }
            }
            return Some(Staged::Storage(Cell {
                pos,
                before,
                after: filled.nbt,
            }));
        }
        // The existing mixed world port admits stable cauldron fills; it does
        // not admit the separate source-placement strategy in a free world cell.
        let id = api.content.describe_state(state[0])?;
        if !fluid.components.is_empty()
            || !matches!(
                id.as_str(),
                "minecraft:cauldron"
                    | "minecraft:water_cauldron"
                    | "minecraft:water_cauldron[level=3]"
                    | "minecraft:lava_cauldron"
            )
            || fluid_handlers::require()
                .ok()?
                .insert(world, pos, side, &fluid.id, qty, true)
                != qty
        {
            return None;
        }
        Some(Staged::Vessel {
            pos,
            side,
            state: state[0],
            id: fluid.id,
            amount: qty,
        })
    }
    fn admit(
        &mut self,
        layout: &Layout<Resource>,
        sink: usize,
        resources: &[(Resource, u64)],
        simulate: bool,
    ) -> SinkResult {
        if self.staged.borrow().is_some() {
            return SinkResult::Rejected;
        }
        let Some(site) = self.patterns.sink(layout, sink) else {
            return SinkResult::Skipped;
        };
        let Some(root) = chaining_root(self.patterns.api, self.patterns.world, site) else {
            return SinkResult::Skipped;
        };
        let Some((before, mut crafter)) = self.locks.read(self.patterns.world, root) else {
            return SinkResult::Skipped;
        };
        if crafter.locked {
            return SinkResult::Locked;
        }
        if crafter.lock_mode == autocrafting::LockMode::UntilConnectedMachineIsEmpty {
            match crate::machine_empty(self.patterns.api, self.patterns.world, root) {
                Some(true) => {}
                Some(false) => return SinkResult::Locked,
                // The released absent-sink route is skipped, not a powered
                // machine lock. Unknown occupancy cannot authorize a payment.
                None => return SinkResult::Skipped,
            }
        }
        let Some(prepared) = self.predict(root, &before, resources, crafter.lock_mode) else {
            return SinkResult::Rejected;
        };
        if !simulate {
            crafter.accepted(|| Some(false));
            // Even unchanged Never/signal locks witness the real machine-side
            // root during a distinct task owner's exact settlement.
            self.locks.stage(root, before, crafter.locked);
            self.staged.replace(Some(prepared));
        }
        SinkResult::Accepted
    }
}

/// Ordinary one-cell machines with the v2 guarded inventory contract. A
/// compound chest, deferred loot and a batch spread over multiple slots have
/// no corresponding one-slot preimage here.
fn native_item_input(
    api: Runtime,
    world: World<'_>,
    target: crate::transfer::Endpoint,
    state: u32,
    item: &crate::stack::Stack,
    amount: u64,
) -> Option<Staged> {
    stock::single_inventory(world, target.pos)?;
    let moved = crate::mixed_export::native_stack(item, u32::try_from(amount).ok()?)?;
    let container = api.containers.at(world, target.pos, target.face)?;
    for slot in 0..container.slots()?.min(256) {
        let expected = container.stack(slot).unwrap_or_default();
        if container
            .insert(slot, &moved, true)
            .is_some_and(|rest| rest.is_empty())
        {
            return Some(Staged::Inventory {
                target,
                state,
                slot,
                expected,
                moved,
                insert: true,
                bridge: None,
            });
        }
    }
    None
}

impl Sinks<Resource> for Machines<'_, '_> {
    fn count(&mut self, layout: &Layout<Resource>) -> usize {
        self.patterns.count(layout)
    }

    fn insert(
        &mut self,
        layout: &Layout<Resource>,
        sink: usize,
        resources: &[(Resource, u64)],
        simulate: bool,
    ) -> SinkResult {
        let result = self.admit(layout, sink, resources, simulate);
        if !simulate && result != SinkResult::Accepted {
            self.failed.set(true);
        }
        result
    }

    fn id(&mut self, layout: &Layout<Resource>, sink: usize) -> u64 {
        self.patterns.sink(layout, sink).map_or(0, sink_id)
    }

    fn details(&mut self, layout: &Layout<Resource>, sink: usize) -> Option<SinkDetails<Resource>> {
        self.patterns.details(layout, sink)
    }

    fn received(&mut self, layout: &Layout<Resource>, sink: u64) {
        let Some(root) = (0..self.patterns.count(layout))
            .filter_map(|i| self.patterns.sink(layout, i))
            .find(|site| sink_id(*site) == sink)
            .and_then(|pos| chaining_root(self.patterns.api, self.patterns.world, pos))
        else {
            return;
        };
        if let Some((before, mut state)) = self.locks.read(self.patterns.world, root)
            && state.received()
        {
            self.locks.stage(root, before, state.locked);
        }
    }
}

pub(crate) fn tick(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &network::Network,
    admitted_orders: &std::collections::HashSet<u64>,
    steps: &mut dyn FnMut(&TaskPattern<Resource>) -> u32,
) {
    let Some(before) = world.entity_snapshot(site) else {
        return;
    };
    let Ok(root) = fastnbt::from_bytes(&before.nbt) else {
        return;
    };
    let Some(state) = autocrafting::Autocrafter::decode(&root) else {
        return;
    };
    let mut frame = Frame {
        api,
        world,
        net,
        task_cell: Cell {
            pos: site,
            before,
            after: Vec::new(),
        },
        state,
        root,
        providers: crate::patterns(api, world, net, false),
        admitted_orders,
    };
    let mut index = 0;
    while index < frame.state.tasks.len() {
        let task = &frame.state.tasks[index];
        if !admitted_orders.contains(&task.id) && !guarded(task, !net.external.is_empty()) {
            index += 1;
            continue;
        }
        let id = frame.state.tasks[index].id;
        if frame.advance_task(index, steps).is_none() {
            // A real settlement lost its exact preimage: never retry a debit.
            return;
        }
        if frame
            .state
            .tasks
            .get(index)
            .is_some_and(|task| task.id == id)
        {
            index += 1;
        }
    }
}

/// During this single native callback each successful edit becomes the exact
/// expected image for the next. Physical sink contents/locks are independently
/// read and compared on every iteration; a failed compare ends the frame.
struct Frame<'a, 'w> {
    api: Runtime,
    world: World<'w>,
    net: &'a network::Network,
    task_cell: Cell,
    state: autocrafting::Autocrafter,
    root: crate::settings::Compound,
    providers: crate::Patterns<'w>,
    admitted_orders: &'a std::collections::HashSet<u64>,
}

impl Frame<'_, '_> {
    fn advance_task(
        &mut self,
        index: usize,
        steps: &mut dyn FnMut(&TaskPattern<Resource>) -> u32,
    ) -> Option<()> {
        let task = &self.state.tasks[index];
        if task.state != TaskState::Running {
            self.advance(index, None)?;
            return Some(());
        }
        let id = task.id;
        let mut slot = 0;
        // Use the actual provider for each original pattern in task order.
        // Finishing a pattern shifts the following pattern into its index.
        while let Some(task) = self.state.tasks.get(index)
            && task.id == id
            && task.state == TaskState::Running
            && let Some(pattern) = task.patterns.get(slot)
        {
            let count = steps(pattern);
            let mut removed = false;
            for _ in 0..count {
                match self.advance(index, Some(slot))? {
                    Step::Completed => {
                        removed = true;
                        break;
                    }
                    Step::Idle | Step::Running => {}
                }
            }
            if !removed {
                slot += 1;
            }
        }
        Some(())
    }

    fn advance(&mut self, index: usize, pattern: Option<usize>) -> Option<Step> {
        let staged = RefCell::new(None);
        let failed = Flag::new(false);
        let mut stock = Stock {
            api: self.api,
            world: self.world,
            net: self.net,
            staged: &staged,
        };
        let mut machines = Machines {
            patterns: &mut self.providers,
            locks: SinkLocks::default(),
            staged: &staged,
            failed: &failed,
        };
        let mut next = self.state.tasks[index].clone();
        let pin = !next.guarded_items && self.admitted_orders.contains(&next.id);
        next.guarded_items |= pin;
        let result = if let Some(slot) = pattern {
            next.step_pattern(slot, &mut stock, &mut machines)
        } else if next.step(&mut stock, &mut machines, &mut |_| 0)
            || next.state != self.state.tasks[index].state
        {
            // Even an empty reservation/refund advances the released state:
            // cancelling after the exact inputs were dispatched owes no refund.
            Step::Running
        } else {
            Step::Idle
        };
        if failed.get() {
            return None;
        }
        if result == Step::Idle && !pin {
            return Some(result);
        }
        if next.state == TaskState::Completed {
            self.state.tasks.remove(index);
        } else {
            self.state.tasks[index] = next;
        }
        let cell = &mut self.task_cell;
        let locks = machines
            .locks
            .finish(cell.pos, &cell.before, &mut self.state)?;
        self.state.encode(&mut self.root)?;
        cell.after = fastnbt::to_bytes(&self.root).ok()?;
        if !settle(self.api, self.world, cell, &locks, staged.into_inner()) {
            return None;
        }
        cell.before.nbt = std::mem::take(&mut cell.after);
        Some(if result == Step::Idle && pin {
            Step::Running
        } else {
            result
        })
    }
}

fn settle(
    api: Runtime,
    world: World<'_>,
    task: &Cell,
    locks: &[Cell],
    target: Option<Staged>,
) -> bool {
    let mut edits: Vec<_> = std::iter::once(task)
        .chain(locks)
        .map(Cell::participant)
        .collect();
    match target.as_ref() {
        Some(Staged::NativeBatch(batch)) => batch.settle(world, &mut edits),
        Some(Staged::Storage(cell) | Staged::Interface(cell))
            if !edits.iter().any(|edit| edit.position == cell.pos) =>
        {
            edits.push(cell.participant());
            let paid = api.multi_entity_cas.compare(world, &edits);
            if paid && matches!(target, Some(Staged::Interface(_))) {
                interface::menu::queue(world, cell.pos);
            }
            paid
        }
        Some(Staged::LiveFluid {
            attachment: (site, anchor),
            endpoint,
            provider,
            provider_cells,
            fluid,
            amount,
            operation,
        }) => {
            if let Some(edit) = edits.iter().find(|edit| edit.position == *site) {
                if edit.expected.state != anchor.state
                    || edit.expected.incarnation != anchor.incarnation
                    || edit.expected.nbt != anchor.nbt
                {
                    return false;
                }
            } else {
                edits.push(Participant {
                    position: *site,
                    expected: anchor,
                    replacement: &anchor.nbt,
                });
            }
            if edits.len() + provider_cells > MAX_MULTI_ENTITY_CAS_PARTICIPANTS
                || (operation.requires_empty()
                    && crate::machine_empty(api, world, *site) != Some(true))
            {
                return false;
            }
            let target = (endpoint.pos, endpoint.face, provider);
            if operation.retained() {
                fluid_world::require_live_retained_provider_transfer().is_ok_and(|transfer| {
                    transfer.compare(world, target, fluid, *amount, &edits)
                        == fluid_world::LiveFluidOutcome::Applied
                })
            } else {
                fluid_world::require_live_provider_transfer().is_ok_and(|transfer| {
                    transfer.compare(world, target, fluid, *amount, operation.inserts(), &edits)
                        == fluid_world::LiveFluidOutcome::Applied
                })
            }
        }
        Some(Staged::Inventory {
            target,
            state,
            slot,
            expected,
            moved,
            insert,
            bridge,
        }) if !edits.iter().any(|edit| edit.position == target.pos) => {
            if let Some(bridge) = bridge {
                if edits.iter().any(|edit| edit.position == bridge.pos) {
                    return false;
                }
                edits.push(bridge.participant());
            }
            moddedmc_api::containers::require_ticking_mixed_item_transfer().is_ok_and(|native| {
                native.compare_at(
                    world,
                    target.pos,
                    target.face,
                    *slot,
                    *state,
                    expected,
                    moved,
                    *insert,
                    &edits,
                )
            })
        }
        Some(Staged::ExternalItems { provider, bridge })
            if provider.pos != bridge.pos
                && !edits
                    .iter()
                    .any(|edit| edit.position == provider.pos || edit.position == bridge.pos) =>
        {
            edits.push(bridge.participant());
            edits.push(provider.participant());
            api.multi_entity_cas.compare(world, &edits)
        }
        Some(Staged::ExternalFluid {
            endpoint,
            provider,
            fluid,
            amount,
            insert,
            bridge,
        }) if endpoint.pos != bridge.pos
            && !edits
                .iter()
                .any(|edit| edit.position == endpoint.pos || edit.position == bridge.pos) =>
        {
            edits.push(bridge.participant());
            api.mixed_fluid.compare(
                world,
                endpoint.pos,
                endpoint.face,
                provider.state,
                Some(provider),
                &fluid.id,
                &fluid.components,
                *amount,
                *insert,
                &edits,
            )
        }
        Some(Staged::Vessel {
            pos,
            side,
            state,
            id,
            amount,
        }) if !edits.iter().any(|edit| edit.position == *pos) => api.mixed_fluid.compare(
            world,
            *pos,
            *side,
            *state,
            None,
            id,
            &[],
            *amount,
            true,
            &edits,
        ),
        None if locks.is_empty() => world.compare_entity(task.pos, &task.before, &task.after),
        None => api.multi_entity_cas.compare(world, &edits),
        Some(_) => false,
    }
}

struct PendingReceipt {
    pos: Pos,
    before: EntitySnapshot,
    snapshot: crate::settings::Compound,
    state: autocrafting::Autocrafter,
    changed: bool,
}

/// Before storage, the released task may keep a dispatched child's output as
/// its own intermediate. After storage, the actual receiving policy determines
/// the credit: measured paths explicitly supply their retained amount, while
/// the ordinary item RootStorage listener supplies its accepted amount. Both
/// phases are just plans until the same provider debit commits.
pub(crate) struct ResourceReceipts {
    resource: Resource,
    unclaimed: u32,
    cells: Vec<PendingReceipt>,
}

impl ResourceReceipts {
    pub(crate) fn plan(
        world: World<'_>,
        net: &network::Network,
        resource: Resource,
        amount: u32,
    ) -> Self {
        Self::observe(world, net, resource, amount, false)
    }

    /// Ordinary item RootStorage notifies listeners of the actual accepted
    /// insertion, including an explicitly configured Void policy. Preserve
    /// waiting root order without intercepting a child or pre-crediting stock.
    pub(crate) fn accepted_item_root(
        world: World<'_>,
        net: &network::Network,
        resource: Resource,
        amount: u32,
    ) -> Self {
        Self::observe(world, net, resource, amount, true)
    }

    fn observe(
        world: World<'_>,
        net: &network::Network,
        resource: Resource,
        amount: u32,
        item_root_only: bool,
    ) -> Self {
        let mut unclaimed = u64::from(amount);
        let mut cells = Vec::new();
        for site in crate::autocrafters(net) {
            let Some(before) = world.entity_snapshot(site) else {
                continue;
            };
            let Ok(root) = fastnbt::from_bytes(&before.nbt) else {
                continue;
            };
            let Some(mut state) = autocrafting::Autocrafter::decode(&root) else {
                continue;
            };
            // Notify the dispatched output, not merely tasks that consume a
            // fluid. An ordinary item-only sink may owe a measured coproduced
            // fluid even though the player requested its other (item) output.
            if !state.tasks.iter().any(|task| {
                task.patterns.iter().any(|pattern| {
                    if item_root_only {
                        pattern.root && pattern.claimable_output(&resource) > 0
                    } else {
                        (matches!(resource, Resource::Fluid(_)) || !pattern.root)
                            && matches!(&pattern.progress, crate::task::Progress::External(work)
                            if work.expected_outputs.get(&resource) > 0)
                    }
                })
            }) {
                continue;
            }
            let initial = unclaimed;
            if !item_root_only {
                for task in &mut state.tasks {
                    unclaimed -= task.before_insert(&resource, unclaimed);
                    if unclaimed == 0 {
                        break;
                    }
                }
            }
            cells.push(PendingReceipt {
                pos: site,
                before,
                snapshot: root,
                state,
                changed: initial != unclaimed,
            });
            if unclaimed == 0 {
                break;
            }
        }
        Self {
            resource,
            unclaimed: unclaimed as u32,
            cells,
        }
    }

    pub(crate) fn unclaimed(&self) -> u32 {
        self.unclaimed
    }

    pub(crate) fn observed(&self) -> bool {
        !self.cells.is_empty()
    }

    pub(crate) fn finish(
        self,
        stored: u32,
        room: usize,
    ) -> Option<Vec<crate::fluid_storage::BucketCell>> {
        let mut stored = u64::from(stored);
        let mut edits = Vec::new();
        for mut cell in self.cells {
            let initial = stored;
            for task in &mut cell.state.tasks {
                stored -= task.after_insert(&self.resource, stored);
                if stored == 0 {
                    break;
                }
            }
            if !cell.changed && initial == stored {
                continue;
            }
            if edits.len() == room {
                return None;
            }
            cell.state.encode(&mut cell.snapshot)?;
            edits.push(crate::fluid_storage::BucketCell {
                site: cell.pos,
                before: cell.before,
                replacement: fastnbt::to_bytes(&cell.snapshot).ok()?,
            });
        }
        Some(edits)
    }
}

#[cfg(test)]
mod chain_admission {
    use super::*;
    use crate::{Stack, fluid_storage, task::Ingredient};

    fn connected_intermediates<'a>(
        root: usize,
        count: usize,
        layouts: impl Iterator<Item = &'a Layout<Resource>> + Clone,
    ) -> bool {
        super::connected_intermediates(root, count, layouts, |_, _| None, false, false)
    }

    fn fluid(id: &str) -> Resource {
        Resource::Fluid(fluid_storage::Resource::vanilla(id))
    }
    fn stage(input: Resource, output: Resource) -> Layout<Resource> {
        Layout {
            external: true,
            ingredients: vec![Ingredient {
                amount: 1,
                inputs: vec![input],
            }],
            outputs: vec![(output, 1)],
            byproducts: vec![],
        }
    }

    #[test]
    fn admission_follows_a_component_preserving_item_between_measured_stages() {
        let marked = |variant| {
            use fastnbt::Value;
            let stack = Stack::of("minecraft:stick").unwrap();
            let mut nbt: crate::settings::Compound = fastnbt::from_bytes(&stack.raw).unwrap();
            nbt.insert(
                "components".into(),
                Value::Compound(std::collections::HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(std::collections::HashMap::from([(
                        "PatternSeal".into(),
                        Value::Int(variant),
                    )])),
                )])),
            );
            Resource::Item(Stack::parse(&fastnbt::to_bytes(&nbt).unwrap()).unwrap())
        };
        let mut middle = stage(marked(11), fluid("minecraft:water"));
        let first = stage(fluid("minecraft:lava"), marked(11));
        let last = stage(
            fluid("minecraft:water"),
            Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
        );
        assert!(connected_intermediates(
            2,
            3,
            [&first, &middle, &last].into_iter()
        ));
        middle.ingredients[0].inputs[0] = marked(12);
        assert!(!connected_intermediates(
            2,
            3,
            [&first, &middle, &last].into_iter()
        ));
    }

    #[test]
    fn links_three_external_providers_by_exact_intermediates_not_listing_order() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let honey = fluid("create:honey");
        let result = Resource::Item(Stack::of("minecraft:water_bucket").unwrap());
        let mut layouts = [
            stage(water.clone(), result),
            stage(honey, lava.clone()),
            stage(lava, water.clone()),
        ];
        assert!(connected_intermediates(0, 3, layouts.iter()));
        let Resource::Fluid(typed) = &mut layouts[0].ingredients[0].inputs[0] else {
            unreachable!()
        };
        typed
            .components
            .insert("test:variant".into(), fastnbt::Value::Int(1));
        assert!(!connected_intermediates(0, 3, layouts.iter()));
    }

    #[test]
    fn competing_producers_fuzzy_links_and_cycles_are_not_paid() {
        let a = fluid("minecraft:water");
        let b = fluid("minecraft:lava");
        let stock = fluid("create:honey");
        let result = Resource::Item(Stack::of("minecraft:bucket").unwrap());
        let root = stage(a.clone(), result);
        let first = stage(stock.clone(), a.clone());
        let duplicate = stage(b.clone(), a.clone());
        assert!(!connected_intermediates(
            0,
            3,
            [&root, &first, &duplicate].into_iter()
        ));
        let mut alternative = root.clone();
        alternative.ingredients[0].inputs.push(stock.clone());
        assert!(!connected_intermediates(
            0,
            2,
            [&alternative, &first].into_iter()
        ));
        let cycle_a = stage(b.clone(), a.clone());
        let cycle_b = stage(a, b);
        assert!(!connected_intermediates(
            0,
            3,
            [&root, &cycle_a, &cycle_b].into_iter()
        ));
    }

    #[test]
    fn selected_alternatives_can_split_between_initial_stock_and_a_typed_dependency() {
        let coal = Resource::Item(Stack::of("minecraft:coal").unwrap());
        let charcoal = Resource::Item(Stack::of("minecraft:charcoal").unwrap());
        let torch = Resource::Item(Stack::of("minecraft:torch").unwrap());
        let mut root = stage(coal.clone(), torch);
        root.external = false;
        root.ingredients[0].inputs.push(charcoal.clone());
        let child = stage(fluid("minecraft:lava"), charcoal.clone());
        let layouts = [&root, &child];
        let chosen = [(coal.clone(), 1), (charcoal.clone(), 1)];
        assert!(super::connected_intermediates(
            0,
            2,
            layouts.into_iter(),
            |consumer, index| (consumer == 0 && index == 0).then_some(chosen.as_slice()),
            false,
            false
        ));
        // A permitted but unallocated output is not an edge.
        let unchosen = [(coal.clone(), 2)];
        assert!(!super::connected_intermediates(
            0,
            2,
            layouts.into_iter(),
            |consumer, index| (consumer == 0 && index == 0).then_some(unchosen.as_slice()),
            false,
            false
        ));
        let absent = Resource::Item(Stack::of("minecraft:iron_ingot").unwrap());
        let wrong = [(coal, 1), (absent, 1)];
        assert!(!super::connected_intermediates(
            0,
            2,
            layouts.into_iter(),
            |consumer, index| (consumer == 0 && index == 0).then_some(wrong.as_slice()),
            false,
            false
        ));
        assert!(!super::connected_intermediates(
            0,
            3,
            [&root, &child, &child].into_iter(),
            |consumer, index| (consumer == 0 && index == 0).then_some(chosen.as_slice()),
            false,
            false
        ));
    }

    #[test]
    fn two_independently_paid_returns_join_only_at_the_exact_root_pattern() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let seal = Resource::Item(Stack::of("minecraft:stick").unwrap());
        let mut root = stage(
            water.clone(),
            Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
        );
        root.ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![seal.clone()],
        });
        let first = stage(fluid("create:honey"), seal);
        let second = stage(lava, water);
        assert!(connected_intermediates(
            1,
            3,
            [&first, &root, &second].into_iter()
        ));
    }

    struct CoproductGraph([Layout<Resource>; 3]);

    impl crate::task::Repository<Resource> for CoproductGraph {
        fn by_output(&self, key: &Resource) -> Vec<usize> {
            self.0
                .iter()
                .enumerate()
                .filter_map(|(index, layout)| {
                    output_amount(layout, key)
                        .is_some_and(|amount| amount > 0)
                        .then_some(index)
                })
                .collect()
        }

        fn layout(&self, pattern: usize) -> &Layout<Resource> {
            &self.0[pattern]
        }
    }

    fn coproduct_task() -> Result<(Task<Resource>, [Resource; 3]), &'static str> {
        let item = |id| Stack::of(id).map(Resource::Item).ok_or("item");
        let first_input = item("minecraft:iron_nugget")?;
        let second_input = item("minecraft:gold_nugget")?;
        let first_item = item("minecraft:amethyst_shard")?;
        let second_item = item("minecraft:quartz")?;
        let result = item("minecraft:emerald")?;
        let water = fluid("minecraft:water");
        let mut root = stage(first_item.clone(), result.clone());
        root.ingredients.extend([
            Ingredient {
                amount: 1,
                inputs: vec![second_item.clone()],
            },
            Ingredient {
                amount: 1_000,
                inputs: vec![water.clone()],
            },
            Ingredient {
                amount: 1_000,
                inputs: vec![water.clone()],
            },
        ]);
        let mut first = stage(first_input.clone(), first_item.clone());
        first.outputs.push((water.clone(), 1_000));
        let mut second = stage(second_input.clone(), second_item.clone());
        second.outputs.push((water.clone(), 1_000));
        let repo = CoproductGraph([root, first, second]);
        let mut stock = crate::task::List::default();
        stock.add(&first_input, 1);
        stock.add(&second_input, 1);
        let plan = crate::task::calculate_plan(&repo, &stock, &result, 1)
            .ok_or("both child patterns should be selected")?;
        Ok((Task::new(&repo, plan), [first_item, second_item, water]))
    }

    fn paid_child_for_unit(job: &mut Task<Resource>, key: &Resource) -> Option<()> {
        let pattern = job
            .patterns
            .iter_mut()
            .find(|pattern| !pattern.root && output_amount(&pattern.layout, key) == Some(1))?;
        let crate::task::Progress::External(work) = &mut pattern.progress else {
            return None;
        };
        // Model only the already-paid dispatch boundary; the Survival cases
        // observe the real machine input and the same saved receipts.
        work.iterations_to_send = 0;
        Some(())
    }

    fn component_coproduct_task(
        iterations: u64,
        initial: u64,
        paint: Resource,
    ) -> Result<(Task<Resource>, [Resource; 3]), &'static str> {
        let item = |id| Stack::of(id).map(Resource::Item).ok_or("item");
        let first_input = item("minecraft:iron_nugget")?;
        let second_input = item("minecraft:gold_nugget")?;
        let first_item = item("minecraft:amethyst_shard")?;
        let second_item = item("minecraft:quartz")?;
        let result = item("minecraft:emerald")?;
        let mut root = stage(first_item.clone(), result.clone());
        root.ingredients.extend([
            Ingredient {
                amount: 1,
                inputs: vec![second_item.clone()],
            },
            Ingredient {
                amount: 1_000,
                inputs: vec![paint.clone()],
            },
            Ingredient {
                amount: 1_000,
                inputs: vec![paint.clone()],
            },
        ]);
        if initial != 0 {
            root.ingredients.push(Ingredient {
                amount: crate::fluid_storage::BUCKET,
                inputs: vec![paint.clone()],
            });
        }
        let mut first = stage(first_input.clone(), first_item.clone());
        first.outputs.push((paint.clone(), 1_000));
        let mut second = stage(second_input.clone(), second_item.clone());
        second.outputs.push((paint.clone(), 1_000));
        let repo = CoproductGraph([root, first, second]);
        let mut stock = crate::task::List::default();
        if initial != 0 {
            stock.add(&paint, initial);
        }
        stock.add(&first_input, iterations);
        stock.add(&second_input, iterations);
        let plan = crate::task::calculate_plan(&repo, &stock, &result, iterations)
            .ok_or("both typed child patterns should be selected")?;
        Ok((Task::new(&repo, plan), [first_item, second_item, paint]))
    }

    #[test]
    fn independently_required_native_red_children_claim_only_exact_paid_color()
    -> Result<(), &'static str> {
        let paint = |color: &str| {
            Resource::Fluid(fluid_storage::Resource {
                id: "railways:paint".into(),
                components: crate::settings::Compound::from([(
                    "Color".into(),
                    fastnbt::Value::String(color.into()),
                )]),
            })
        };
        let red = paint("red");
        let blue = paint("blue");
        let (mut job, [first, second, _]) = component_coproduct_task(1, 0, red.clone())?;
        assert!(supports(&job));
        assert!(!supports(&component_coproduct_task(2, 0, red.clone())?.0));
        assert!(!supports(&component_coproduct_task(1, 1_000, red.clone())?.0));
        assert!(!supports(&component_coproduct_task(1, 0, blue.clone())?.0));
        let mut extra = red.clone();
        let Resource::Fluid(fluid) = &mut extra else {
            return Err("paint");
        };
        fluid.components.insert("extra".into(), fastnbt::Value::Int(1));
        assert!(!supports(&component_coproduct_task(1, 0, extra)?.0));
        assert_eq!(job.before_insert(&red, 2_000), 0);
        paid_child_for_unit(&mut job, &first).ok_or("first child")?;
        assert_eq!(job.before_insert(&blue, 1_000), 0);
        assert_eq!(job.before_insert(&red, 2_000), 1_000);
        assert_eq!(job.before_insert(&red, 1_000), 0);
        assert_eq!(job.before_insert(&first, 1), 1);
        assert_eq!(job.internal.get(&red), 1_000);
        paid_child_for_unit(&mut job, &second).ok_or("second child")?;
        assert_eq!(job.before_insert(&blue, 1_000), 0);
        assert_eq!(job.before_insert(&red, 1_000), 1_000);
        assert_eq!(job.before_insert(&second, 1), 1);
        assert_eq!(job.before_insert(&red, 1_000), 0);
        assert_eq!(job.internal.get(&red), 2_000);
        assert_eq!(job.internal.get(&blue), 0);
        Ok(())
    }

    #[test]
    fn independently_required_children_share_only_dispatched_plain_water()
    -> Result<(), &'static str> {
        let (mut job, [first, second, water]) = coproduct_task()?;
        assert!(supports(&job));
        assert_eq!(job.before_insert(&water, 2_000), 0);

        paid_child_for_unit(&mut job, &first).ok_or("first child")?;
        assert_eq!(job.before_insert(&water, 2_000), 1_000);
        assert_eq!(job.before_insert(&water, 1_000), 0);
        assert_eq!(job.before_insert(&first, 1), 1);
        assert_eq!(job.before_insert(&first, 1), 0);
        assert_eq!(job.internal.get(&water), 1_000);

        paid_child_for_unit(&mut job, &second).ok_or("second child")?;
        assert_eq!(job.before_insert(&water, 1_000), 1_000);
        assert_eq!(job.before_insert(&second, 1), 1);
        assert_eq!(job.before_insert(&water, 1_000), 0);
        assert_eq!(job.internal.get(&water), 2_000);
        assert_eq!(job.internal.get(&first), 1);
        assert_eq!(job.internal.get(&second), 1);
        Ok(())
    }

    #[test]
    fn shared_water_exception_refuses_initial_credit_or_inexact_allocation()
    -> Result<(), &'static str> {
        let (job, [first, _, water]) = coproduct_task()?;
        assert!(supports(&job));
        let mut reserved = job.clone();
        reserved.initial_requirements.add(&water, 1);
        assert!(!supports(&reserved));
        let mut reserved = job.clone();
        reserved.initial_requirements.add(&first, 1);
        assert!(!supports(&reserved));
        let mut fuzzy = job.clone();
        let root = fuzzy
            .patterns
            .iter_mut()
            .find(|pattern| pattern.root)
            .ok_or("root")?;
        root.layout.ingredients[2]
            .inputs
            .push(fluid("minecraft:lava"));
        assert!(!supports(&fuzzy));
        let mut short = job;
        let root = short
            .patterns
            .iter_mut()
            .find(|pattern| pattern.root)
            .ok_or("root")?;
        root.ingredients
            .get_mut(&2)
            .ok_or("water allocation")?
            .remove(&water, 1);
        assert!(!supports(&short));
        Ok(())
    }

    #[test]
    fn one_supplier_can_feed_two_consumers_but_the_root_cannot_supply_itself() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let honey = fluid("create:honey");
        let item = Resource::Item(Stack::of("minecraft:bucket").unwrap());
        let mut layouts = [
            stage(water.clone(), item.clone()),
            stage(honey, lava.clone()),
            stage(lava.clone(), water.clone()),
        ];
        layouts[0].ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![lava],
        });
        assert!(connected_intermediates(0, 3, layouts.iter()));
        layouts[0].ingredients.pop();
        layouts[1].outputs.push((item.clone(), 1));
        layouts[2].ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![item],
        });
        assert!(!connected_intermediates(0, 3, layouts.iter()));
    }
}
