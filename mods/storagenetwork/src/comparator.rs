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
    owner: Option<u64>,
    last: Option<u8>,
    dirty: bool,
}

impl Root {
    fn observe(&mut self, owner: u64) {
        if self.owner != Some(owner) {
            // TileMain starts each new block entity with lastComparatorSignal=-1.
            self.owner = Some(owner);
            self.last = None;
            self.dirty = true;
        }
    }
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
    let store = crate::live(api, world);
    inventory::comparator_signal(&store, &net).unwrap_or(0)
}

fn owner_at(api: Runtime, world: World<'_>, pos: Pos) -> Option<u64> {
    let owner = world.entity_snapshot(pos)?;
    blocks::node(api.content, owner.state)
        .is_some_and(|node| node.role == Role::Root)
        .then_some(owner.incarnation)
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

pub fn mark_root(root: &crate::receiver::Address) {
    // A receiver can outlive its master. Only load events create tracked roots.
    if let Ok(mut roots) = ROOTS.lock()
        && let Some(dimension) = roots.get_mut(&root.dimension)
        && let Some(tracked) = dimension.get_mut(&root.pos)
    {
        tracked.dirty = true;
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
        let Some(owner) = owner_at(api, world, pos) else {
            continue;
        };
        let value = signal(api, world, pos);
        if owner_at(api, world, pos) != Some(owner) {
            continue;
        }
        let should_notify = ROOTS
            .lock()
            .ok()
            .and_then(|mut roots| {
                let root = roots.get_mut(dimension)?.get_mut(&pos)?;
                root.observe(owner);
                Some(root.last != Some(value))
            })
            .unwrap_or(false);
        if !should_notify {
            continue;
        }
        let delivered = world.update_comparator_output(pos);
        let same_owner = owner_at(api, world, pos) == Some(owner);
        if let Ok(mut roots) = ROOTS.lock()
            && let Some(root) = roots
                .get_mut(dimension)
                .and_then(|current| current.get_mut(&pos))
            && root.owner == Some(owner)
        {
            if delivered && same_owner {
                root.last = Some(value);
            } else {
                root.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_signal_requires_publication_for_replacement_root() {
        let mut root = Root {
            owner: Some(8),
            last: Some(5),
            ..Root::default()
        };
        root.observe(8);
        assert_eq!(root.last, Some(5));
        assert!(!root.dirty);
        root.observe(9);
        assert_eq!(root.owner, Some(9));
        assert_eq!(root.last, None);
        assert!(root.dirty);
    }
}
