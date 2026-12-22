//! A player callback cannot enter another mod's automation callbacks. Ask the
//! normal serial tick for a read-only quote, never a reservation or mutation.
use super::{Resource, Runtime, network, registered_slots, transfer};
use crate::{Stack, blocks, task::List};
use moddedmc_api::{
    Pos,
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

struct Quote {
    source: EntitySnapshot,
    stock: Vec<Stack>,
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

fn request(key: Key, before: &EntitySnapshot, visit: impl FnOnce(&[Stack])) {
    let Ok(mut views) = VIEWS.lock() else { return };
    if let Some(q) = views.ready.get(&key)
        && q.source.incarnation == before.incarnation
        && q.source.state == before.state
        && q.source.nbt == before.nbt
    {
        visit(&q.stock);
    } else {
        views.ready.remove(&key);
        views.pending.insert(key);
        PENDING.store(true, Ordering::Release);
    }
}

pub(crate) fn warm(api: Runtime, world: World<'_>, net: &network::Network) {
    for (endpoint, policy) in transfer::external_connections(world, net) {
        if policy.can_extract
            && let Some((key, before)) = source(api, world, endpoint)
        {
            request(key, &before, |_| {});
        }
    }
}

pub(super) fn quote(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
    policy: &transfer::External,
    list: &mut List<Resource>,
) -> bool {
    let Some((key, before)) = source(api, world, endpoint) else {
        return false;
    };
    request(key, &before, |items| {
        for item in items
            .iter()
            .filter(|item| policy.can_extract && policy.allows(item))
        {
            list.add(&Resource::Item(item.clone()), u64::from(item.count));
        }
    });
    true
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
    let slots = registered_slots(api, world, endpoint)?;
    // Record only what this owner exposes and can actually extract. The live
    // bridge filter is applied at each read and again before committing.
    let open = transfer::External::default();
    let stock = (0..slots.size)
        .filter_map(|slot| {
            let sample = slots.sample(slot)??;
            let (paid, seen, _) = slots.task_extract(slot, &open, &sample, sample.count)?;
            (seen.incarnation == before.incarnation
                && seen.state == before.state
                && seen.nbt == before.nbt)
                .then_some(paid)
        })
        .collect();
    Some(Quote {
        source: before,
        stock,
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
    let endpoints = transfer::external_connections(world, &net);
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
