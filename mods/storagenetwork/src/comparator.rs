//! Root comparator occupancy and change notification.
use crate::{RUNTIME, Runtime, blocks, graph, inventory, topology::Role};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
struct Root {
    last: Option<u8>,
    dirty: bool,
}
static ROOTS: LazyLock<Mutex<HashMap<String, HashMap<Pos, Root>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_ROOTS: AtomicBool = AtomicBool::new(false);

fn signal(api: Runtime, world: World<'_>, pos: Pos) -> u8 {
    let Ok(net) = graph(api, world, pos) else {
        return 0;
    };
    if net.root.pos != pos || world.dimension_id() != Some(net.root.dimension.as_str()) {
        return 0;
    }
    let mut store = inventory::Live {
        api: api.containers,
        transfers: api.transfers,
        mixed: api.mixed,
        world,
    };
    inventory::comparator_signal(&mut store, &net).unwrap_or(0)
}

pub fn query(world: World<'_>, pos: Pos, state: u32) -> u8 {
    let Some(api) = RUNTIME.get().copied() else {
        return 0;
    };
    if !blocks::node(api.content, state).is_some_and(|n| n.role == Role::Root) {
        return 0;
    }
    signal(api, world, pos)
}

pub fn mark(world: World<'_>, pos: Pos) {
    if let Some(dimension) = world.dimension_id() {
        mark_in(dimension, pos);
    }
}

pub fn mark_root(root: &crate::receiver::Address) {
    mark_in(&root.dimension, root.pos);
}

fn mark_in(dimension: &str, pos: Pos) {
    if let Ok(mut roots) = ROOTS.lock() {
        let current = if let Some(existing) = roots.get_mut(dimension) {
            existing
        } else {
            roots.entry(dimension.into()).or_default()
        };
        current.entry(pos).or_default().dirty = true;
    }
}

pub fn mark_dimension(world: World<'_>) {
    if let Some(dimension) = world.dimension_id()
        && let Ok(mut roots) = ROOTS.lock()
        && let Some(current) = roots.get_mut(dimension)
    {
        for root in current.values_mut() {
            root.dirty = true;
        }
    }
}

pub fn tick(api: Runtime, world: World<'_>, tick: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_ROOTS.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let due = {
        let Ok(mut roots) = ROOTS.lock() else { return };
        let current = if let Some(existing) = roots.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            roots.entry(dimension.into()).or_default()
        };
        for event in events {
            if event.reason != content::UNLOADED
                && event.reason != content::MOVED_STATE_CHANGED
                && blocks::node(api.content, event.state).is_some_and(|n| n.role == Role::Root)
            {
                current.entry(event.position).or_default().dirty = true;
            } else {
                current.remove(&event.position);
            }
        }
        let due = current
            .iter_mut()
            .filter_map(|(pos, root)| {
                // Periodically rescan for changes made directly to vanilla inventories.
                if root.dirty || !events.is_empty() || tick.is_multiple_of(200) {
                    root.dirty = false;
                    Some(*pos)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if !events.is_empty() {
            HAS_ROOTS.store(
                roots.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        due
    };
    for pos in due {
        let value = signal(api, world, pos);
        let changed = ROOTS
            .lock()
            .ok()
            .and_then(|mut roots| {
                let root = roots.get_mut(dimension)?.get_mut(&pos)?;
                let changed = root.last != Some(value);
                root.last = Some(value);
                Some(changed)
            })
            .unwrap_or(false);
        if changed {
            world.update_comparator_output(pos);
        }
    }
}
