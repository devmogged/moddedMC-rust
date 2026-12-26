//! Root comparator occupancy and change notification.
use crate::{RUNTIME, Runtime, blocks, graph, inventory, topology::Role};
use moddedmc_api::{
    Player, Pos,
    content::{self, ContentEvent, World},
    lifecycle,
};
use std::{
    collections::{BTreeMap, HashMap},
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
    let store = crate::live(api, world);
    inventory::comparator_signal(&store, &net).unwrap_or(0)
}

fn inspection_message(player: &Player<'_>, component: &str, fallback: &str) {
    if !lifecycle::require().is_ok_and(|api| api.send_component(*player, component, false)) {
        player.send_message(fallback);
    }
}

fn inspection_rows(grouped: BTreeMap<&'static str, usize>) -> Vec<(&'static str, usize)> {
    let mut rows: Vec<_> = grouped.into_iter().collect();
    // The release sorts by descending count. Its hash-map tie order is unspecified.
    rows.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    rows
}

/// The released Root's empty-hand status is based on actual linked inventory
/// cells and grouped connectables, not the mounted item counts.
pub(crate) fn inspect(api: Runtime, world: World<'_>, pos: Pos, player: &Player<'_>) {
    let Ok(net) = graph(api, world, pos) else {
        return;
    };
    let mut grouped = BTreeMap::new();
    for (dimension, segment) in std::iter::once((net.origin.as_str(), &net.local)).chain(
        net.remote
            .iter()
            .map(|(dimension, segment)| (dimension.as_str(), segment)),
    ) {
        let _ = crate::topology::with_storage(
            world,
            (world.dimension_id() != Some(dimension)).then_some(dimension),
            |world| {
                for (&position, _) in segment
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.role != Role::Root)
                {
                    let mut state = [content::UNLOADED_STATE];
                    if world.read(&[position], &mut state)
                        && let Some((block, _)) = blocks::kind(api.content, state[0])
                    {
                        *grouped.entry(block.id).or_insert(0usize) += 1;
                    }
                }
            },
        );
    }
    if grouped.is_empty() {
        return;
    }
    if let Some((filled, total)) = inventory::occupancy(&crate::live(api, world), &net) {
        let empty = total.saturating_sub(filled);
        inspection_message(
            player,
            &format!(
                r#"{{"translate":"chat.main.emptyslots","fallback":"Potential Empty Slots: ","color":"light_purple","extra":[{{"text":"{empty}"}}]}}"#
            ),
            &format!("Potential Empty Slots: {empty}"),
        );
    }
    let count: usize = grouped.values().sum();
    inspection_message(
        player,
        &format!(
            r#"{{"translate":"chat.main.connectables","fallback":"Connectables: ","color":"dark_aqua","extra":[{{"text":"{count}"}}]}}"#
        ),
        &format!("Connectables: {count}"),
    );
    for (kind, count) in inspection_rows(grouped) {
        // The release displays the block description ID, not its translated name.
        // These are the registered static SSN IDs from blocks::kind, not user text.
        let description = format!("block.{}", kind.replace(':', "."));
        let line = format!("    {count}: {description}");
        inspection_message(
            player,
            &format!(r#"{{"text":"{line}","color":"aqua"}}"#),
            &line,
        );
    }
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

#[cfg(test)]
mod inspection_tests {
    use super::*;

    #[test]
    fn inspection_counts_distinct_ids_and_sorts_greater_counts_first() {
        let rows = inspection_rows(BTreeMap::from([
            ("storagenetwork:storage_kabel", 1),
            ("storagenetwork:kabel", 2),
            ("storagenetwork:request", 1),
        ]));
        assert_eq!(
            rows,
            [
                ("storagenetwork:kabel", 2),
                ("storagenetwork:request", 1),
                ("storagenetwork:storage_kabel", 1),
            ]
        );
    }
}
