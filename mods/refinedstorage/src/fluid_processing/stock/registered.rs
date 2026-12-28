//! A player callback cannot enter another mod's automation callbacks. Ask the
//! normal serial tick for a read-only quote, never a reservation or mutation.
use super::{Resource, Runtime, network, registered_slots, transfer};
use crate::{Stack, blocks, fluid_storage, mixed_fluid::Sided, task::List};
use moddedmc_api::{
    Pos,
    containers::{self, ItemSnapshotCell},
    content::{self, ContentEvent, EntitySnapshot, World},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    dim: &'static str,
    pos: Pos,
    face: u8,
}

type FluidRows = Vec<(fluid_storage::Resource, Option<(Pos, u32)>)>;

struct Quote {
    source: EntitySnapshot,
    items: Option<ItemQuote>,
    fluids: FluidRows,
}

struct ItemQuote {
    stock: Vec<Stack>,
    bucket: Option<Vec<u8>>,
    linked_bucket: Option<Option<u32>>,
}

pub(crate) struct BucketDebit {
    pub before: EntitySnapshot,
    pub replacement: Vec<u8>,
}

/// A fresh exact empty view may fall through to lower-priority stock.
pub(crate) enum LinkedBucketQuote {
    Empty,
    Slot { before: EntitySnapshot, slot: u32 },
}

pub(crate) fn linked_bucket_quote(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
) -> Option<LinkedBucketQuote> {
    let (key, before) = source(api, world, endpoint)?;
    let slot = request(key, &before, |quote| quote.items.as_ref()?.linked_bucket)??;
    Some(match slot {
        Some(slot) => LinkedBucketQuote::Slot { before, slot },
        None => LinkedBucketQuote::Empty,
    })
}

// Only the real serial callback borrows this explicit pure snapshot. A
// matching occupied slot whose extraction refuses is not an empty source.
fn exact_linked_bucket(cell: ItemSnapshotCell<'_>, plain: &Stack) -> Option<Option<u32>> {
    let plans = containers::require_snapshot_item_plans().ok()?;
    let mut present = false;
    for (slot, bytes) in plans.view(cell)?.occupied {
        if !Stack::parse(&bytes)?.same_item(plain) {
            continue;
        }
        present = true;
        if plans.extract(cell, slot, 1).is_some_and(|plan| {
            Stack::parse(&plan.stack).is_some_and(|paid| paid.count == 1 && paid.same_item(plain))
                && crate::item_exchange::changed_image(&cell.before.nbt, &plan.entity)
        }) {
            return Some(Some(slot));
        }
    }
    (!present).then_some(None)
}

/// The real Storage Monitor replay is already in the serial owner tick.
pub(crate) fn monitor_bucket_quote(
    world: World<'_>,
    endpoint: transfer::Endpoint,
    before: EntitySnapshot,
    plain: &Stack,
) -> Option<LinkedBucketQuote> {
    let cell = ItemSnapshotCell {
        world,
        position: endpoint.pos,
        face: endpoint.face,
        before: &before,
    };
    Some(match exact_linked_bucket(cell, plain)? {
        Some(slot) => LinkedBucketQuote::Slot { before, slot },
        None => LinkedBucketQuote::Empty,
    })
}

fn same_source(a: &EntitySnapshot, b: &EntitySnapshot) -> bool {
    a.incarnation == b.incarnation && a.state == b.state && a.nbt == b.nbt
}
#[derive(Default)]
struct Views {
    ready: HashMap<Key, Quote>,
    pending: HashSet<Key>,
}
static VIEWS: LazyLock<Mutex<Views>> = LazyLock::new(Mutex::default);
static PENDING: AtomicBool = AtomicBool::new(false);

fn source(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
) -> Option<(Key, EntitySnapshot)> {
    let before = world.entity_snapshot(endpoint.pos)?;
    if blocks::node(api.content, before.state).is_some() {
        return None;
    }
    Some((
        Key {
            dim: world.dimension_id()?,
            pos: endpoint.pos,
            face: endpoint.face,
        },
        before,
    ))
}

fn request<T>(key: Key, before: &EntitySnapshot, visit: impl FnOnce(&Quote) -> T) -> Option<T> {
    let mut views = VIEWS.lock().ok()?;
    if let Some(quote) = views.ready.get(&key)
        && same_source(&quote.source, before)
    {
        return Some(visit(quote));
    }
    views.ready.remove(&key);
    views.pending.insert(key);
    PENDING.store(true, Ordering::Release);
    None
}

/// A legacy Grid may consume the provider's already planned after-image only
/// by including its exact live preimage in the normal menu transaction.
/// No fresh quote means defer, not assume a higher-priority provider is empty.
pub(crate) fn bucket_quote(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
) -> Option<Option<BucketDebit>> {
    let (key, before) = source(api, world, endpoint)?;
    request(key, &before, |quote| {
        Some(
            quote
                .items
                .as_ref()?
                .bucket
                .clone()
                .map(|replacement| BucketDebit {
                    before: before.clone(),
                    replacement,
                }),
        )
    })?
}

pub(crate) fn warm(api: Runtime, world: World<'_>, net: &network::Network) {
    for (endpoint, policy) in transfer::external_connections(world, net, false) {
        if policy.can_extract
            && let Some((key, before)) = source(api, world, endpoint)
        {
            let _ = request(key, &before, |_| {});
        }
    }
}

pub(super) fn quote(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
    policy: &transfer::External,
    list: &mut List<Resource>,
    credited: &mut Vec<(Pos, fluid_storage::Resource)>,
) -> (bool, Vec<fluid_storage::Resource>) {
    let Some((key, before)) = source(api, world, endpoint) else {
        return (false, Vec::new());
    };
    let live = request(key, &before, |quote| {
        if let Some(items) = &quote.items {
            for item in items
                .stock
                .iter()
                .filter(|item| policy.permits_item(item, false))
            {
                list.add(&Resource::Item(item.clone()), u64::from(item.count));
            }
        }
        let mut handled = Vec::new();
        for (fluid, stock) in &quote.fluids {
            handled.push(fluid.clone());
            if let Some((bank, count)) = stock
                && policy.permits_fluid(fluid, false)
                && !credited
                    .iter()
                    .any(|(site, key)| site == bank && key == fluid)
            {
                credited.push((*bank, fluid.clone()));
                list.add(&Resource::Fluid(fluid.clone()), u64::from(*count));
            }
        }
        handled
    })
    .unwrap_or_default();
    (true, live)
}

fn capture(api: Runtime, world: World<'_>, key: Key) -> Option<Quote> {
    let endpoint = transfer::Endpoint {
        pos: key.pos,
        face: key.face,
    };
    let bridge = network::neighbor(endpoint.pos, endpoint.face)?;
    let cable = world.entity_snapshot(bridge)?;
    let node = blocks::node(api.content, cable.state)?;
    let policy = transfer::load_external(world, bridge)?;
    if node.role != crate::Role::External
        || node.face != (endpoint.face ^ 1)
        || !policy.can_extract
        || !policy.enabled(world.has_neighbor_signal(bridge))
    {
        return None;
    }
    let (_, before) = source(api, world, endpoint)?;
    let items = capture_items(api, world, endpoint, &before);
    let fluid = Sided::open(api, world, endpoint);
    if items.is_none() && fluid.is_none() {
        return None;
    }
    let fluids = fluid.map_or_else(Vec::new, |fluid| fluid.task_live_stock());
    Some(Quote {
        source: before,
        items,
        fluids,
    })
}

fn capture_items(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
    before: &EntitySnapshot,
) -> Option<ItemQuote> {
    // Record only what this owner exposes and can actually extract. The live
    // bridge filter is applied at each read and again before committing.
    let open = transfer::External::default();
    let plain = Stack::of("minecraft:bucket")?;
    let linked_bucket = containers::require_linked_registered_bucket()
        .ok()
        .and_then(|_| {
            exact_linked_bucket(
                ItemSnapshotCell {
                    world,
                    position: endpoint.pos,
                    face: endpoint.face,
                    before,
                },
                &plain,
            )
        });
    let mut bucket = None;
    let mut stock = Vec::new();
    let slots = registered_slots(api, world, endpoint)?;
    for slot in 0..slots.size {
        let Some(Some(sample)) = slots.sample(slot) else {
            continue;
        };
        let Some((paid, seen, after)) = slots.task_extract(slot, &open, &sample, sample.count)
        else {
            continue;
        };
        if !same_source(&seen, before) {
            return None;
        }
        if bucket.is_none() && paid.same_item(&plain) {
            bucket = if paid.count == 1 {
                Some(after)
            } else {
                slots
                    .task_extract(slot, &open, &plain, 1)
                    .filter(|(item, seen, _)| item.count == 1 && same_source(seen, before))
                    .map(|(_, _, after)| after)
            };
        }
        stock.push(paid);
    }
    Some(ItemQuote {
        stock,
        bucket,
        linked_bucket,
    })
}

pub(crate) fn observe_requested(api: Runtime, world: World<'_>, events: &[ContentEvent]) {
    if !PENDING.load(Ordering::Acquire) && events.is_empty() {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    // Retire a view with the actual loaded cable, not an arbitrary elapsed
    // time while a player is still reading an unchanged menu.
    for event in events
        .iter()
        .filter(|e| e.previous != e.state || e.reason == content::UNLOADED)
    {
        if let Some(node) = blocks::node(api.content, event.previous)
            && node.role == crate::Role::External
            && let Some(old) = transfer::endpoint(event.position, node.face)
            && let Ok(mut views) = VIEWS.lock()
        {
            let key = Key {
                dim,
                pos: old.pos,
                face: old.face,
            };
            views.ready.remove(&key);
        }
    }
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let work = {
        let Ok(mut views) = VIEWS.lock() else {
            return;
        };
        let work: Vec<_> = views.pending.extract_if(|key| key.dim == dim).collect();
        PENDING.store(!views.pending.is_empty(), Ordering::Release);
        work
    };
    for key in work {
        if let Some(q) = capture(api, world, key)
            && let Ok(mut views) = VIEWS.lock()
        {
            views.ready.insert(key, q);
        }
    }
}

/// If a preceding calculation just requested a fresh foreign quote, don't
/// tell the player that a currently unobserved ingredient is actually absent.
pub(crate) fn pending(api: Runtime, world: World<'_>, site: Pos) -> bool {
    if !PENDING.load(Ordering::Acquire) {
        return false;
    }
    let (Some(dim), Ok(net)) = (world.dimension_id(), crate::graph(api, world, site)) else {
        return false;
    };
    let endpoints = transfer::external_connections(world, &net, false);
    VIEWS.lock().is_ok_and(|views| {
        endpoints.into_iter().any(|(ep, policy)| {
            policy.can_extract
                && views.pending.contains(&Key {
                    dim,
                    pos: ep.pos,
                    face: ep.face,
                })
        })
    })
}
