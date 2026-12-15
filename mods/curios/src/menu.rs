//! Page through immutable (slot type, index) addresses. Only occupied retired
//! addresses are shown after a slot shrink, and they can only be emptied.
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Player,
    block_output::ArchiveEdit,
    content::World,
    inventory_menu::{Access, Action, Control, ManagedChange, ManagedSlots, Validity},
    native_screen::{Layout, Role, Slot, State},
};
use serde::{Deserialize, Serialize};

use crate::{
    ARCHIVE_LOCK, Archive, RUNTIME, Runtime, SlotType, UUID_BYTES, archive, bytes_u8, config, hex,
    item_id, player_slots, same_stack, slots,
};

const STOCK_COLUMNS: usize = 9;
const SLOT_SIZE: u16 = 18;
const TOP: u16 = 30;
const INVENTORY_GAP: u16 = 13;
const HOTBAR_OFFSET: u16 = 58;
const SCREEN_WIDTH: u16 = 176;
const SCREEN_BOTTOM: u16 = 83;
static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);

type Cell = (String, usize);

#[derive(Serialize, Deserialize)]
struct View {
    owner: [u8; UUID_BYTES],
    generation: u64,
    page: usize,
    cells: Vec<Cell>,
}

fn current(runtime: Runtime, context: &[u8]) -> Option<View> {
    let view: View = serde_json::from_slice(context).ok()?;
    (view.generation == runtime.resources.generation()).then_some(view)
}

fn active<'a>(slots: &'a [SlotType], (id, index): &Cell) -> Option<&'a SlotType> {
    slots
        .iter()
        .find(|slot| slot.id == *id && slot.use_native_gui && *index < slot.size as usize)
}

fn page(
    slots: &[SlotType],
    saved: Option<&BTreeMap<String, Vec<ByteArray>>>,
    requested: usize,
    limit: usize,
) -> Option<(usize, usize, Vec<Cell>)> {
    let visible = slots.iter().filter(|slot| slot.use_native_gui);
    let count = visible
        .clone()
        .try_fold(0usize, |count, slot| count.checked_add(slot.size as usize))?;
    let mut retired = Vec::new();
    for (id, stacks) in saved.into_iter().flatten() {
        // A hidden slot is still equipped and belongs to its custom menu.
        let size = slots
            .iter()
            .find(|slot| slot.id == *id)
            .map_or(0, |slot| slot.size as usize);
        for (index, stack) in stacks.iter().enumerate().skip(size) {
            if !stack.is_empty() {
                retired.push((id.clone(), index));
            }
        }
    }
    let pages = count.checked_add(retired.len())?.div_ceil(limit);
    let page = requested.min(pages.checked_sub(1)?);
    let mut skip = page * limit;
    let mut cells = Vec::with_capacity(limit);
    for slot in visible {
        let size = slot.size as usize;
        if skip < size {
            let take = (size - skip).min(limit - cells.len());
            cells.extend((skip..skip + take).map(|index| (slot.id.clone(), index)));
        }
        skip = skip.saturating_sub(size);
        if cells.len() == limit {
            break;
        }
    }
    cells.extend(retired.into_iter().skip(skip).take(limit - cells.len()));
    Some((page, pages, cells))
}

fn arrow(label: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&BTreeMap::from([
        ("id", Value::String("minecraft:arrow".into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound([("minecraft:item_name".into(), Value::String(label.into()))].into()),
        ),
    ]))
    .ok()
}

fn legend(cells: &[Cell], access: &[Access]) -> String {
    let mut groups = Vec::new();
    let mut start = 0;
    while let Some((id, _)) = cells.get(start) {
        let insert = access[start].insert;
        let mut end = start + 1;
        while end < cells.len() && cells[end].0 == *id && access[end].insert == insert {
            end += 1;
        }
        let mut name = id.replace('_', " ");
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if end - start > 1 {
            name.push_str(&format!(" ×{}", end - start));
        }
        if !insert {
            name.push_str(" (take only)");
        }
        groups.push(name);
        start = end;
    }
    let mut text = groups.join(" · ");
    text.retain(|c| !c.is_control());
    text.truncate(text.floor_char_boundary(256));
    text
}

pub(super) fn open(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    owner: [u8; UUID_BYTES],
    requested: usize,
) -> Option<()> {
    let generation = runtime.resources.generation();
    let slots = player_slots(runtime);
    let (page, pages, cells) = archive(runtime, world, |current| {
        page(
            &slots,
            current.players.get(&hex(&owner)),
            requested,
            config::get().menu.max_slots_per_page,
        )
    })??;
    let view = View {
        owner,
        generation,
        page,
        cells,
    };
    let count = view.cells.len();
    let length = (count + if pages > 1 { 2 } else { 0 }).next_multiple_of(STOCK_COLUMNS);
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        length
    ];
    for (permission, cell) in access.iter_mut().zip(&view.cells) {
        permission.take = true;
        permission.insert = active(&slots, cell).is_some();
    }
    let mut controls = Vec::new();
    if page > 0 {
        controls.push(Control {
            slot: (length - 2) as u8,
            tag: (page - 1) as u64,
        });
    }
    if page + 1 < pages {
        controls.push(Control {
            slot: (length - 1) as u8,
            tag: (page + 1) as u64,
        });
    }
    let title = if pages == 1 {
        "Curios".into()
    } else {
        format!("Curios ({}/{pages})", page + 1)
    };
    let inventory = NEXT_VIEW.fetch_add(1, Ordering::Relaxed);
    let opened = runtime.menus.open(
        player,
        runtime.menu,
        inventory,
        &title,
        ManagedSlots {
            world,
            access: &access,
            controls: &controls,
            context: &serde_json::to_vec(&view).ok()?,
        },
        || {
            let mut stacks = archive(runtime, world, |current| {
                view.cells
                    .iter()
                    .map(|(id, index)| {
                        current
                            .stacks(&owner, id)
                            .and_then(|stacks| stacks.get(*index))
                            .filter(|stack| !stack.is_empty())
                            .map(bytes_u8)
                    })
                    .collect::<Vec<_>>()
            })?;
            stacks.resize(length, None);
            for control in &controls {
                let label = if control.tag < page as u64 {
                    "Previous Page"
                } else {
                    "Next Page"
                };
                stacks[usize::from(control.slot)] = Some(arrow(label)?);
            }
            Some(stacks)
        },
    );
    opened.then_some(())?;
    if let Some(screens) = runtime.screens {
        let columns = count
            .div_ceil(8)
            .clamp(count.min(config::get().menu.minimum_columns), 8);
        let mut layout: Vec<_> = (0..count)
            .map(|index| Slot {
                index: index as u8,
                role: Role::Storage,
                x: 8 + (index % columns) as u16 * SLOT_SIZE,
                y: TOP + (index / columns) as u16 * SLOT_SIZE,
            })
            .collect();
        for control in &controls {
            layout.push(Slot {
                index: control.slot,
                role: Role::Control,
                x: SCREEN_WIDTH - 24,
                y: if control.tag < page as u64 {
                    TOP
                } else {
                    TOP + SLOT_SIZE
                },
            });
        }
        let rows = count.div_ceil(columns).max(if pages > 1 { 2 } else { 1 });
        let inventory_y = TOP + rows as u16 * SLOT_SIZE + INVENTORY_GAP;
        screens.show(
            player,
            runtime.menu,
            inventory,
            Layout {
                width: SCREEN_WIDTH,
                height: inventory_y + SCREEN_BOTTOM,
                inventory: [8, inventory_y, inventory_y + HOTBAR_OFFSET],
                slots: &layout,
            },
            State {
                text: &legend(&view.cells, &access),
                ..State::default()
            },
        );
    }
    Some(())
}

pub(super) fn valid(event: Validity<'_>) -> bool {
    RUNTIME
        .get()
        .is_some_and(|&runtime| current(runtime, event.context).is_some())
}

pub(super) fn action(event: Action<'_>) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let Some((_, context)) = runtime
        .screens
        .and_then(|screens| screens.context(&event.player, runtime.menu, event.inventory))
    else {
        return;
    };
    let Some(view) = current(runtime, &context) else {
        return;
    };
    let Ok(next) = usize::try_from(event.tag) else {
        return;
    };
    if next.abs_diff(view.page) == 1 {
        open(runtime, event.world, &event.player, view.owner, next);
    }
}

pub(super) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let (Some(&runtime), Some(item)) = (RUNTIME.get(), item_id(stack)) else {
        return false;
    };
    let Some(view) = current(runtime, context) else {
        return false;
    };
    let slots = player_slots(runtime);
    view.cells
        .get(usize::from(slot))
        .and_then(|cell| active(&slots, cell))
        .is_some_and(|slot| slots::accepts(runtime.tags, slot, &item))
}

pub(super) fn route(context: &[u8], stack: &[u8]) -> u64 {
    let (Some(&runtime), Some(item)) = (RUNTIME.get(), item_id(stack)) else {
        return 0;
    };
    let Some(view) = current(runtime, context) else {
        return 0;
    };
    let slots = player_slots(runtime);
    view.cells
        .iter()
        .enumerate()
        .filter(|(_, cell)| {
            active(&slots, cell).is_some_and(|slot| slots::accepts(runtime.tags, slot, &item))
        })
        .fold(0, |mask, (index, _)| mask | (1 << index))
}

pub(super) fn changed(mut event: ManagedChange<'_>) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let Some(view) = current(runtime, event.context) else {
        return;
    };
    if event.change.player_uuid != view.owner || event.change.overflow().len() != 0 {
        return;
    }
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let proposed = event.change.slots();
    if before.len() < view.cells.len() || proposed.len() != before.len() {
        return;
    }
    let slots = player_slots(runtime);
    let world = event.change.world;
    let _guard = ARCHIVE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let image = runtime.saved.read(&world, runtime.key);
    let mut current = match image.as_deref() {
        Some(bytes) => match fastnbt::from_bytes::<Archive>(bytes) {
            Ok(current) => current,
            Err(_) => return,
        },
        None => Archive::default(),
    };
    for (position, (previous, next)) in before.zip(proposed).enumerate() {
        let Some(cell @ (id, index)) = view.cells.get(position) else {
            // Page controls and stock padding are immutable.
            if !same_stack(previous, next) {
                return;
            }
            continue;
        };
        let saved = current
            .stacks(&view.owner, id)
            .and_then(|stacks| stacks.get(*index))
            .filter(|stack| !stack.is_empty())
            .map(bytes_u8);
        if !same_stack(saved.as_deref(), previous) {
            return;
        }
        if same_stack(previous, next) {
            continue;
        }
        if let Some(stack) = next {
            let (Some(slot), Some(item)) = (active(&slots, cell), item_id(stack)) else {
                return;
            };
            // Empty positions in the saved list still cost a four-byte NBT length.
            if *index >= moddedmc_api::abi::MAX_SAVED_DATA_BYTES / size_of::<i32>()
                || !slots::accepts(runtime.tags, slot, &item)
            {
                return;
            }
        }
        current.set(&view.owner, id, *index, next);
    }
    if let Ok(record) = fastnbt::to_bytes(&current) {
        let _ = event.change.commit_checked(
            runtime.checked,
            ArchiveEdit {
                key: runtime.key,
                expected: image.as_deref(),
                replacement: &record,
            },
        );
    }
}
