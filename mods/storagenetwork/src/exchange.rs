//! TileExchange and ExchangeItemStackHandler: the whole network as one item handler.
//! Its slots mirror `NetworkModule.getStacks`; any insert goes to `TileMain.insertStack`,
//! and an extract requests that slot's item from the linked storage.

use crate::{
    OPERATIONS, RUNTIME, Runtime, comparator, graph, inventory, is_current_block, live, max_stack,
    stack::{self, Request, Stack},
    topology::{Endpoint, Network, Role, with_storage},
};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    containers::{self, LinkedItemEnd},
    content::World,
    item_input::{HopperTransfer, ItemInput, OutputQuery, SparseOutput, Take},
};

use std::cell::RefCell;

pub const ID: &str = crate::release_machine_owners::EXCHANGE[0];
// The base callback's dense slot count is limited. The required sparse
// callback supplies the actual configured Exchange window, up to 5,000.
const DENSE_OUTPUT_SLOTS: u32 = moddedmc_api::abi::MAX_CONTAINER_PAGE_SLOTS;

#[derive(Clone, Copy, Eq, PartialEq)]
struct ScanKey {
    world: usize,
    pos: Pos,
    state: u32,
    face: u8,
    tick: i64,
}

impl ScanKey {
    fn at(world: World<'_>, pos: Pos, state: u32, face: u8) -> Option<Self> {
        Some(Self {
            world: world.id(),
            pos,
            state,
            face,
            tick: world.game_time()?,
        })
    }
}

thread_local! {
    // The native Hopper invokes candidates once, then peeks those slots in
    // the same call. This is only a read projection; no cached key is ever
    // authority to remove stock or even to reuse a scan from another cell.
    static SCAN: RefCell<Option<(ScanKey, Vec<Request>)>> = const { RefCell::new(None) };
}

pub fn require(input: ItemInput) -> Result<(), moddedmc_api::InterfaceUnavailable> {
    input.require_sparse_output()?;
    input.require_stack_access()
}

pub fn register(input: ItemInput, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ports = &crate::release_machine_owners::EXCHANGE_ITEM_PORTS;
    input.register_sparse_output(
        registry,
        ports,
        SparseOutput {
            dense_slots: DENSE_OUTPUT_SLOTS,
            take,
            candidates,
            page,
            limit,
        },
    )?;
    input.register_stack_access(registry, ports[0], insert, extract)?;
    // Both real input ports share the native one-item settlement. Only
    // Exchange exposes a native output handler.
    input.register_hopper_transfer(
        registry,
        &[ports[0], crate::release_machine_owners::COLLECTOR_ITEM_PORTS[0]],
        transfer_hopper,
    )
}

/// The network behind one loaded exchange and its handler slots, in a stable order.
fn slots(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    hopper_preview_or_transfer: bool,
) -> Option<(Network, Vec<Request>)> {
    if !is_current_block(api, world, site, ID) {
        return None;
    }
    // Native Hopper phases can read opted-in foreign providers. Keep their
    // physical attachment in topology without waking their legacy handler.
    let net = crate::receiver::graph(api, world, site, hopper_preview_or_transfer).ok()?;
    let store = live(api, world);
    let entries = if hopper_preview_or_transfer {
        inventory::terminal_list(&store, &net)
    } else {
        inventory::linked_list(&store, &net)
    }?;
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

/// The actual native Hopper supplies the paid item's physical source or destination.
/// A preview row never debits stock and a changed slot never receives a late payout.
fn transfer_hopper(request: HopperTransfer<'_>) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return false;
    };
    let Some(item) = Stack::parse(request.item).filter(|item| item.count == 1) else {
        return false;
    };
    let mut store = live(api, request.world);
    let Ok(mixed) = containers::require_ticking_mixed_item_transfer() else {
        return false;
    };
    store.mixed = mixed;
    let hopper = Endpoint {
        cable: request.position,
        target: request.hopper,
        face: containers::NO_FACE,
        role: Role::Import,
    };
    if store
        .stack(hopper, request.hopper_slot)
        .as_deref()
        .unwrap_or_default()
        != request.expected
    {
        return false;
    }
    let Some((definition, _)) = crate::blocks::kind(api.content, request.state) else {
        return false;
    };
    let (net, rows) = if definition.role == Role::Collector {
        let mut state = [crate::content::UNLOADED_STATE];
        if request.output_slot.is_some()
            || crate::topology::neighbor(request.position, request.face) != Some(request.hopper)
            || !request.world.read(&[request.position], &mut state)
            || state[0] != request.state
            || !crate::collection_allows(request.world, request.position, definition.id, &item)
        {
            return false;
        }
        let foreign = crate::collection_native_hopper(
            api,
            request.world,
            request.position,
            request.face,
        );
        let Ok(net) = crate::receiver::graph(api, request.world, request.position, foreign) else {
            return false;
        };
        // Collection is insert-only: it must never project the Exchange output rows.
        (net, Vec::new())
    } else {
        let Some(view) = slots(api, request.world, request.position, true) else {
            return false;
        };
        view
    };
    let moved = if let Some(slot) = request.output_slot {
        let Some(row) = rows.get(slot as usize) else {
            return false;
        };
        if !row.sample.same_item(&item) {
            return false;
        }
        inventory::terminal_list(&store, &net).is_some_and(|entries| {
            entries.into_iter().any(|entry| {
                if !entry.item.same_item(&item)
                    || (entry.dimension.is_none() && entry.endpoint.target == request.hopper)
                {
                    return false;
                }
                with_storage(request.world, entry.dimension, |source| {
                    let source = store.in_world(source);
                    let from = (entry.endpoint, entry.slot);
                    let to = (hopper, request.hopper_slot);
                    if source.registered_snapshot(entry.endpoint).is_some() {
                        source.transfer_registered(from, &entry.item, &store, to, 1)
                    } else {
                        source.transfer(from, &entry.item, &store, to, 1)
                    }
                })
                .flatten()
                    == Some(1)
            })
        })
    } else {
        inventory::terminal_deposit(&store, &net, &item, 1, |world, credit, moved, _| {
            let credit = credit.destination();
            if let LinkedItemEnd::Native {
                position,
                face,
                slot,
                expected,
                ..
            } = credit
                && world.id() == request.world.id()
            {
                if position == request.hopper
                    || api
                        .containers
                        .at(world, position, face)
                        .and_then(|container| container.stack(slot))
                        .as_deref()
                        .unwrap_or_default()
                        != expected
                {
                    return false;
                }
                return api.transfers.transfer(
                    request.world,
                    (request.hopper, containers::NO_FACE, request.hopper_slot),
                    request.expected,
                    (position, face, slot),
                    1,
                ) == 1;
            }
            store.commit(
                LinkedItemEnd::Native {
                    position: request.hopper,
                    state: request.hopper_state,
                    slot: request.hopper_slot,
                    face: containers::NO_FACE,
                    expected: request.expected,
                },
                world,
                credit,
                moved,
            )
        }) == 1
    };
    if moved {
        comparator::mark_root(&net.root);
    }
    moved
}

/// Hopper pull: a read-only peek of one item, or removal of exactly that item.
fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let api = RUNTIME.get().copied()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    if take.expected.is_none()
        && let Some(key) = ScanKey::at(take.world, take.position, take.state, take.face)
        && let Some(found) = SCAN.with_borrow(|scan| {
            let (_, entries) = scan.as_ref().filter(|(cert, _)| *cert == key)?;
            Some(
                entries
                    .get(take.slot as usize)
                    .and_then(|row| row.sample.with_count(1)),
            )
        })
    {
        return found;
    }
    let (net, entries) = slots(api, take.world, take.position, take.expected.is_none())?;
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
    SCAN.with_borrow_mut(|scan| *scan = None);
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let Some((_, entries)) = slots(api, query.world, query.position, true) else {
        return;
    };
    // slots() already applies the released exchangeBufferSize, before any
    // candidate can reach a real Hopper. Do not widen the registered view.
    let count = entries.len() as u32;
    if let Some(key) = ScanKey::at(query.world, query.position, query.state, query.face) {
        SCAN.with_borrow_mut(|scan| *scan = Some((key, entries)));
    }
    for slot in 0..count {
        emit(slot);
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
    let (_, entries) = slots(api, query.world, query.position, false)?;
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
    slots(api, query.world, query.position, false).map_or(0, |(_, entries)| {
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
    let (net, entries) = slots(api, query.world, query.position, false)?;
    let entry = entries.get(usize::try_from(slot).ok()?)?;
    let want = amount.min(max_stack(api, &entry.sample));
    let taken = if simulate {
        u32::try_from(entry.total.min(u64::from(want))).ok()?
    } else {
        request(api, query.world, &net, &entry.sample, want)
    };
    entry.sample.with_count(taken)
}
