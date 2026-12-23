//! TileExchange and ExchangeItemStackHandler: the whole network as one item handler.
//! Its slots mirror `NetworkModule.getStacks`; any insert goes to `TileMain.insertStack`,
//! and an extract requests that slot's item from the linked storage.

use crate::{
    OPERATIONS, RUNTIME, Runtime, comparator, graph, inventory, is_current_block, live, max_stack,
    stack::{self, Request, Stack},
    topology::Network,
};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    item_input::{ItemInput, OutputQuery, Take},
};

pub const ID: &str = crate::release_machine_owners::EXCHANGE[0];
/// `moddedmc:item_input.add_output` admits at most 256 logical hopper slots.
const HOPPER_SLOTS: u32 = 256;

pub fn require(input: ItemInput) -> Result<(), moddedmc_api::InterfaceUnavailable> {
    input.require_output()?;
    input.require_output_candidates()?;
    input.require_output_view()?;
    input.require_stack_access()
}

pub fn register(input: ItemInput, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ports = &crate::release_machine_owners::EXCHANGE_ITEM_PORTS;
    input.register_output(registry, ports[0], HOPPER_SLOTS, take)?;
    input.register_output_candidates(registry, ports, candidates)?;
    input.register_output_view(registry, ports, page, limit)?;
    input.register_stack_access(registry, ports[0], insert, extract)
}

/// The network behind one loaded exchange and its handler slots, in a stable order.
fn slots(api: Runtime, world: World<'_>, site: Pos) -> Option<(Network, Vec<Request>)> {
    if !is_current_block(api, world, site, ID) {
        return None;
    }
    let net = graph(api, world, site).ok()?;
    let entries = inventory::linked_list(&live(api, world), &net)?;
    let mut all = stack::aggregate(
        entries
            .into_iter()
            .map(|entry| (entry.item, entry.available)),
    );
    all.truncate(crate::settings::active().exchange_buffer as usize);
    Some((net, all))
}

/// One handler slot shows at most a full item stack of what the network holds.
fn shown(api: Runtime, request: &Request) -> Option<Vec<u8>> {
    let count = request
        .total
        .min(u64::from(max_stack(api, &request.sample)));
    request.sample.with_count(u32::try_from(count).ok()?)
}

/// `TileMain.request` for an exact item: drain linked slots in network order. Each
/// slot is re-read and only extracted while it still holds the listed stack.
fn request(api: Runtime, world: World<'_>, net: &Network, item: &Stack, amount: u32) -> u32 {
    let Some(entries) = inventory::linked_list(&live(api, world), net) else {
        return 0;
    };
    let mut taken = 0;
    for entry in entries {
        if taken == amount {
            break;
        }
        if !entry.item.same_item(item) {
            continue;
        }
        let remaining = amount - taken;
        let moved = crate::topology::with_storage(world, entry.dimension, |source| {
            if entry.endpoint.is_cradle() {
                let edit =
                    crate::cradle::plan(source, entry.endpoint.target, item, remaining, false)?;
                return edit.commit(source).then_some(edit.moved);
            }
            let container =
                api.containers
                    .at(source, entry.endpoint.target, entry.endpoint.face)?;
            if container.stack(entry.slot).as_deref() != Some(entry.item.raw.as_slice()) {
                return None;
            }
            let want = remaining.min(entry.item.count);
            let got = Stack::parse(&container.extract(entry.slot, want, false)?)?;
            if !got.same_item(item) || got.count > want {
                moddedmc_api::error("storagenetwork: exchange extracted an unexpected stack");
                return None;
            }
            Some(got.count)
        });
        taken += moved.flatten().unwrap_or_default();
    }
    if taken > 0 {
        comparator::mark_root(&net.root);
    }
    taken
}

/// Hopper pull: a read-only peek of one item, or removal of exactly that item.
fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let api = RUNTIME.get().copied()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let (net, entries) = slots(api, take.world, take.position)?;
    let shown = entries.get(usize::try_from(take.slot).ok()?)?;
    let one = shown.sample.with_count(1)?;
    let Some(expected) = take.expected else {
        return Some(one);
    };
    let expected = Stack::parse(expected)?;
    if expected.count != 1 || !expected.same_item(&shown.sample) {
        return None;
    }
    (request(api, take.world, &net, &shown.sample, 1) == 1).then_some(one)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let Some((_, entries)) = slots(api, query.world, query.position) else {
        return;
    };
    for slot in 0..entries.len().min(HOPPER_SLOTS as usize) {
        emit(slot as u32);
    }
}

fn page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let api = RUNTIME.get().copied()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let (_, entries) = slots(api, query.world, query.position)?;
    let end = start
        .saturating_add(max)
        .min(crate::settings::active().exchange_buffer);
    for slot in start..end {
        let Some(request) = entries.get(slot as usize) else {
            break;
        };
        if let Some(bytes) = shown(api, request) {
            emit(slot, &bytes);
        }
    }
    Some(crate::settings::active().exchange_buffer)
}

fn limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    if slot >= crate::settings::active().exchange_buffer {
        return 0;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return 0;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return 0;
    };
    slots(api, query.world, query.position).map_or(0, |(_, entries)| {
        entries
            .get(slot as usize)
            .map_or(64, |request| max_stack(api, &request.sample))
    })
}

/// `insertItem` ignores the slot and offers the whole stack to the network.
fn insert(query: OutputQuery<'_>, _slot: Option<u32>, bytes: &[u8], simulate: bool) -> u32 {
    let Some(api) = RUNTIME.get().copied() else {
        return 0;
    };
    let Some(offered) = Stack::parse(bytes) else {
        return 0;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return 0;
    };
    if !is_current_block(api, query.world, query.position, ID) {
        return 0;
    }
    let Ok(net) = graph(api, query.world, query.position) else {
        return 0;
    };
    let Some(left) = inventory::insert_links(&live(api, query.world), &net, bytes, simulate) else {
        return 0;
    };
    let remaining = if left.is_empty() {
        0
    } else {
        match Stack::parse(&left) {
            Some(rest) if rest.same_item(&offered) && rest.count <= offered.count => rest.count,
            _ => {
                moddedmc_api::error("storagenetwork: invalid exchange insert remainder");
                return 0;
            }
        }
    };
    let accepted = offered.count - remaining;
    if accepted > 0 && !simulate {
        comparator::mark_root(&net.root);
    }
    accepted
}

/// `extractItem(slot, amount)`: the slot's item, up to one stack, from anywhere in the network.
fn extract(query: OutputQuery<'_>, slot: u32, amount: u32, simulate: bool) -> Option<Vec<u8>> {
    let api = RUNTIME.get().copied()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let (net, entries) = slots(api, query.world, query.position)?;
    let entry = entries.get(usize::try_from(slot).ok()?)?;
    let want = amount.min(max_stack(api, &entry.sample));
    let taken = if simulate {
        u32::try_from(entry.total.min(u64::from(want))).ok()?
    } else {
        request(api, query.world, &net, &entry.sample, want)
    };
    entry.sample.with_count(taken)
}
