//! The v3.2.1 Autocrafting Monitor (`AutocraftingMonitorScreen`): the network's
//! tasks with their progress, the current task's items, Cancel and Cancel all.

use super::{Runtime, Stack, autocrafters, autocrafting, decorated, graph, indicator, task};
use moddedmc_api::{Pos, content::World, inventory_menu::Control};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const TASK: u64 = 1400;
pub const CANCEL: u64 = 1450;
pub const CANCEL_ALL: u64 = 1451;
pub const PREVIOUS: u64 = 1452;
pub const NEXT: u64 = 1453;
pub const ITEMS_PREVIOUS: u64 = 1454;
pub const ITEMS_NEXT: u64 = 1455;
pub const TASKS_PER_PAGE: usize = 9;
const ITEM_SLOTS: std::ops::Range<usize> = 9..45;
const PREVIOUS_SLOT: usize = 45;
const ITEMS_PREVIOUS_SLOT: usize = 46;
const CANCEL_SLOT: usize = 48;
const CANCEL_ALL_SLOT: usize = 50;
const ITEMS_NEXT_SLOT: usize = 52;
const NEXT_SLOT: usize = 53;

/// The current task per player; the source keeps it in the open menu.
#[derive(Clone, Copy, Default)]
struct Selection {
    task: u64,
    item_page: usize,
}

static CURRENT: LazyLock<Mutex<HashMap<String, Selection>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A task the menu listed: the Autocrafter running it and its id.
pub type Listed = (Pos, u64);

/// `AutocraftingNetworkComponentImpl.getStatuses`: every provider's tasks in order.
fn tasks(api: Runtime, world: World<'_>, site: Pos) -> Vec<(Pos, task::Task<autocrafting::Item>)> {
    let Ok(net) = graph(api, world, site) else {
        return Vec::new();
    };
    autocrafters(&net)
        .into_iter()
        .filter_map(|provider| Some((provider, autocrafting::load(world, provider)?)))
        .flat_map(|(provider, state)| state.tasks.into_iter().map(move |task| (provider, task)))
        .collect()
}

/// The network's tasks now, for Cancel all.
pub fn listed(api: Runtime, world: World<'_>, site: Pos) -> Vec<Listed> {
    tasks(api, world, site)
        .iter()
        .map(|(provider, task)| (*provider, task.id))
        .collect()
}

/// The selected task, or the first one as the source falls back to.
pub fn current(player: &str, listed: &[Listed]) -> Option<Listed> {
    let chosen = CURRENT
        .lock()
        .ok()
        .and_then(|current| current.get(player).copied());
    listed
        .iter()
        .find(|(_, id)| Some(*id) == chosen.map(|selection| selection.task))
        .or(listed.first())
        .copied()
}

pub fn select(player: &str, id: u64) {
    if let Ok(mut current) = CURRENT.lock() {
        current.insert(
            player.to_owned(),
            Selection {
                task: id,
                item_page: 0,
            },
        );
    }
}

fn clamp_item_page(page: usize, count: usize) -> usize {
    page.min(count.max(1).div_ceil(ITEM_SLOTS.len()) - 1)
}

fn item_page(player: &str, task: u64, count: usize) -> usize {
    let Ok(mut current) = CURRENT.lock() else {
        return 0;
    };
    let selection = current.entry(player.to_owned()).or_default();
    if selection.task != task {
        *selection = Selection { task, item_page: 0 };
    }
    selection.item_page = clamp_item_page(selection.item_page, count);
    selection.item_page
}

pub fn move_items(player: &str, listed: &[Listed], next: bool) {
    let Some((_, id)) = current(player, listed) else {
        return;
    };
    if let Ok(mut current) = CURRENT.lock() {
        let selection = current.entry(player.to_owned()).or_default();
        if selection.task != id {
            *selection = Selection {
                task: id,
                item_page: 0,
            };
        }
        selection.item_page = if next {
            selection.item_page.saturating_add(1)
        } else {
            selection.item_page.saturating_sub(1)
        };
    }
}

fn state_name(state: task::TaskState) -> &'static str {
    match state {
        task::TaskState::Ready => "Ready",
        task::TaskState::ExtractingInitialResources => "Extracting initial resources",
        task::TaskState::Running => "Running",
        task::TaskState::ReturningInternalStorage => "Returning internal storage",
        task::TaskState::Completed => "Completed",
    }
}

/// `AutocraftingTaskButton.getRunningTimeText`.
fn running_time(started: u64) -> String {
    let total = autocrafting::now_millis().saturating_sub(started) / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn shown(item: &Stack, count: u64, lore: &[String], glint: bool) -> Option<Vec<u8>> {
    let mut item = item.clone();
    item.count = u32::try_from(count.clamp(1, 64)).ok()?;
    decorated(&item, None, lore, glint)
}

fn button(id: &str, name: &str) -> Option<Vec<u8>> {
    Stack::of(id).and_then(|icon| decorated(&icon, Some(name), &[], false))
}

/// Fills the menu with the tasks on `page` and the current task's items.
/// Returns the title and every task listed, in order.
pub fn build(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &str,
    page: &mut usize,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> (String, Vec<Listed>) {
    let tasks = tasks(api, world, site);
    let listed: Vec<Listed> = tasks
        .iter()
        .map(|(provider, task)| (*provider, task.id))
        .collect();
    let current = current(player, &listed);
    let pages = tasks.len().max(1).div_ceil(TASKS_PER_PAGE);
    *page = (*page).min(pages - 1);
    for (index, (provider, task)) in tasks
        .iter()
        .enumerate()
        .skip(*page * TASKS_PER_PAGE)
        .take(TASKS_PER_PAGE)
    {
        let status = task.status();
        let percent = (status.percentage_completed * 100.0).round();
        let lore = [
            format!("{percent}%"),
            state_name(status.state).to_owned(),
            format!("Running for {}", running_time(task.started)),
        ];
        let slot = index - *page * TASKS_PER_PAGE;
        slots[slot] = shown(
            &task.resource.0,
            task.amount,
            &lore,
            current == Some((*provider, task.id)),
        );
        controls.push(Control {
            slot: slot as u8,
            tag: TASK + slot as u64,
        });
    }
    if let Some(task) = current
        .and_then(|current| {
            tasks
                .iter()
                .find(|(provider, task)| (*provider, task.id) == current)
        })
        .map(|(_, task)| task)
    {
        let status = task.status();
        let item_page = item_page(player, task.id, status.items.len());
        let item_pages = status.items.len().max(1).div_ceil(ITEM_SLOTS.len());
        for (slot, item) in ITEM_SLOTS.zip(status.items.iter().skip(item_page * ITEM_SLOTS.len())) {
            let mut lines: Vec<String> = [
                ("Extracting", item.extracting),
                ("Stored", item.stored),
                ("Processing", item.processing),
                ("Scheduled", item.scheduled),
                ("Crafting", item.crafting),
            ]
            .into_iter()
            .filter(|(_, amount)| *amount > 0)
            .map(|(label, amount)| format!("{label}: {amount}"))
            .collect();
            let error = match item.kind {
                task::ItemType::Normal => None,
                task::ItemType::Rejected => Some("Machine doesn't accept resource"),
                task::ItemType::NoneFound => Some("No machine found"),
                task::ItemType::Locked => Some("Autocrafter is locked"),
            };
            lines.extend(error.map(str::to_owned));
            let count = [
                item.extracting,
                item.stored,
                item.processing,
                item.scheduled,
                item.crafting,
            ]
            .into_iter()
            .max()
            .unwrap_or(1);
            slots[slot] = shown(&item.resource.0, count, &lines, error.is_some());
        }
        slots[CANCEL_SLOT] = button("minecraft:barrier", "Cancel");
        controls.push(Control {
            slot: CANCEL_SLOT as u8,
            tag: CANCEL,
        });
        if item_page > 0 {
            slots[ITEMS_PREVIOUS_SLOT] = button("minecraft:arrow", "Previous items");
            controls.push(Control {
                slot: ITEMS_PREVIOUS_SLOT as u8,
                tag: ITEMS_PREVIOUS,
            });
        }
        if item_page + 1 < item_pages {
            slots[ITEMS_NEXT_SLOT] = button("minecraft:arrow", "Next items");
            controls.push(Control {
                slot: ITEMS_NEXT_SLOT as u8,
                tag: ITEMS_NEXT,
            });
        }
    }
    if !tasks.is_empty() {
        slots[CANCEL_ALL_SLOT] = button("minecraft:tnt", "Cancel all");
        controls.push(Control {
            slot: CANCEL_ALL_SLOT as u8,
            tag: CANCEL_ALL,
        });
    }
    if *page > 0 {
        slots[PREVIOUS_SLOT] = indicator("minecraft:arrow");
        controls.push(Control {
            slot: PREVIOUS_SLOT as u8,
            tag: PREVIOUS,
        });
    }
    if *page + 1 < pages {
        slots[NEXT_SLOT] = indicator("minecraft:arrow");
        controls.push(Control {
            slot: NEXT_SLOT as u8,
            tag: NEXT,
        });
    }
    ("Autocrafting Monitor".to_owned(), listed)
}

/// `cancel(TaskId)`, or every listed task for Cancel all. Returns whether any changed.
pub fn cancel(world: World<'_>, targets: &[Listed]) -> bool {
    let mut providers: Vec<Pos> = targets.iter().map(|(provider, _)| *provider).collect();
    providers.dedup();
    let mut changed = false;
    for provider in providers {
        changed |= autocrafting::update(world, provider, |state| {
            let mut any = false;
            for task in &mut state.tasks {
                if targets.contains(&(provider, task.id)) {
                    task.cancel();
                    any = true;
                }
            }
            any.then_some(())
        })
        .is_some();
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_pages_clamp_on_task_shrink_and_reset_on_selection() {
        let player = "monitor-pagination-test";
        let listed = [(Pos { x: 0, y: 0, z: 0 }, 11)];
        assert_eq!(item_page(player, 11, 73), 0);
        move_items(player, &listed, true);
        assert_eq!(item_page(player, 11, 73), 1);
        move_items(player, &listed, true);
        assert_eq!(item_page(player, 11, 73), 2);
        assert_eq!(item_page(player, 11, 36), 0);
        move_items(player, &listed, true);
        assert_eq!(item_page(player, 11, 37), 1);
        select(player, 12);
        assert_eq!(item_page(player, 12, 73), 0);
        assert_eq!(item_page(player, 13, 0), 0);
    }
}
