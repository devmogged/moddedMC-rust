//! Page through immutable (slot type, index, layer) addresses. Only occupied retired
//! addresses are shown after a slot shrink, and they can only be emptied.
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Player,
    block_output::ArchiveEdit,
    content::World,
    entities::Entity,
    inventory_menu::{Access, Action, Control, ManagedChange, ManagedSlots, Validity},
    native_screen::{Layout, Role, Slot, State},
};
use serde::{Deserialize, Serialize};

use crate::{
    ARCHIVE_LOCK, Archive, LAYERS, Layer, RUNTIME, Runtime, SlotType, UUID_BYTES, archive,
    attributes, bytes_u8, config, hex, item_id, player_slots, same_stack, slots,
};

const STOCK_COLUMNS: usize = 9;
const SLOT_SIZE: u16 = 18;
const TOP: u16 = 30;
const INVENTORY_GAP: u16 = 13;
const HOTBAR_OFFSET: u16 = 58;
const SCREEN_WIDTH: u16 = 176;
const SCREEN_BOTTOM: u16 = 83;
const TOGGLE_COSMETICS: u64 = u64::MAX;
static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);
type Refreshes = BTreeMap<(usize, [u8; UUID_BYTES]), u64>;
static REFRESH: Mutex<Refreshes> = Mutex::new(BTreeMap::new());

type Cell = (String, usize, Layer);

#[derive(Serialize, Deserialize)]
struct View {
    owner: [u8; UUID_BYTES],
    generation: u64,
    page: usize,
    cosmetics: bool,
    cells: Vec<Cell>,
    insertable: u64,
}

impl View {
    fn accepts(&self, index: usize, runtime: Runtime, slots: &[SlotType], item: &str) -> bool {
        self.cells.get(index).is_some_and(|(id, _, _)| {
            self.insertable & (1 << index) != 0
                && slots
                    .iter()
                    .find(|slot| slot.id == *id)
                    .is_some_and(|slot| slots::accepts(runtime.tags, slot, item))
        })
    }
}

fn current(runtime: Runtime, context: &[u8]) -> Option<View> {
    let view: View = serde_json::from_slice(context).ok()?;
    (view.generation == runtime.resources.generation()).then_some(view)
}

fn active<'a>(slots: &'a [SlotType], (id, index, layer): &Cell) -> Option<&'a SlotType> {
    slots.iter().find(|slot| {
        slot.id == *id
            && slot.use_native_gui
            && *index < slot.size as usize
            && (*layer == Layer::Equipped || slot.add_cosmetic)
    })
}

fn page(
    slots: &[SlotType],
    saved: &Archive,
    owner: &[u8; UUID_BYTES],
    requested: usize,
    limit: usize,
    cosmetics: bool,
) -> Option<(usize, usize, Vec<Cell>)> {
    let visible = slots.iter().filter(|slot| slot.use_native_gui);
    let count = visible
        .clone()
        .try_fold(0usize, |count, slot| count.checked_add(slot.size as usize))?;
    let mut retired = Vec::new();
    let key = hex(owner);
    for layer in LAYERS {
        for (id, stacks) in saved.inventories(layer).get(&key).into_iter().flatten() {
            // Hidden slots still belong to their custom menu. Disabling cosmetics
            // retires only the cosmetic layer, even when the slot count is unchanged.
            let size = slots
                .iter()
                .find(|slot| slot.id == *id && (layer == Layer::Equipped || slot.add_cosmetic))
                .map_or(0, |slot| slot.size as usize);
            for (index, stack) in stacks.iter().enumerate().skip(size) {
                if !stack.is_empty() {
                    retired.push((id.clone(), index, layer));
                }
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
            let layer = if cosmetics && slot.add_cosmetic {
                Layer::Cosmetic
            } else {
                Layer::Equipped
            };
            cells.extend((skip..skip + take).map(|index| (slot.id.clone(), index, layer)));
        }
        skip = skip.saturating_sub(size);
        if cells.len() == limit {
            break;
        }
    }
    cells.extend(retired.into_iter().skip(skip).take(limit - cells.len()));
    Some((page, pages, cells))
}

fn button(item: &str, label: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&BTreeMap::from([
        ("id", Value::String(item.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound([("minecraft:item_name".into(), Value::String(label.into()))].into()),
        ),
    ]))
    .ok()
}

#[test]
fn removing_cosmetics_retires_the_correct_layer_without_exposing_hidden_equipment() {
    let owner = [1; UUID_BYTES];
    let mut saved = Archive::default();
    saved.set(&owner, "back", 0, Layer::Equipped, Some(&[1]));
    saved.set(&owner, "back", 0, Layer::Cosmetic, Some(&[2]));
    saved.set(&owner, "back", 1, Layer::Cosmetic, Some(&[3]));
    let mut files = vec![
        (
            "first".into(),
            "slots/back".into(),
            br#"{"size":2,"entities":["player"],"add_cosmetic":true}"#.to_vec(),
        ),
        (
            "second".into(),
            "slots/back".into(),
            br#"{"add_cosmetic":false}"#.to_vec(),
        ),
    ];
    let slots = slots::player_slots(&files, &config::Config::default(), |_| true);
    let cell = |index, layer| ("back".to_owned(), index, layer);
    assert_eq!(
        page(&slots, &saved, &owner, 1, 1, true),
        Some((1, 2, vec![cell(1, Layer::Cosmetic)]))
    );
    files.push((
        "third".into(),
        "slots/back".into(),
        br#"{"replace":true,"size":1,"use_native_gui":false,"add_cosmetic":false}"#.to_vec(),
    ));
    let slots = slots::player_slots(&files, &config::Config::default(), |_| true);
    let retired = vec![cell(0, Layer::Cosmetic), cell(1, Layer::Cosmetic)];
    assert!(retired.iter().all(|cell| active(&slots, cell).is_none()));
    assert_eq!(
        page(&slots, &saved, &owner, 0, 48, false),
        Some((0, 1, retired))
    );
    assert_eq!(page(&slots, &saved, &[2; UUID_BYTES], 0, 48, false), None);
}

fn legend(cells: &[Cell], access: &[Access]) -> String {
    let mut groups = Vec::new();
    let mut start = 0;
    while let Some((id, _, layer)) = cells.get(start) {
        let insert = access[start].insert;
        let mut end = start + 1;
        while end < cells.len()
            && cells[end].0 == *id
            && cells[end].2 == *layer
            && access[end].insert == insert
        {
            end += 1;
        }
        let mut name = id.replace('_', " ");
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if *layer == Layer::Cosmetic {
            name.push_str(" (Cosmetic)");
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
    cosmetics: bool,
) -> Option<()> {
    let generation = runtime.resources.generation();
    let base = player_slots(runtime);
    let (slots, cells) = archive(runtime, world, |current| {
        let slots = attributes::worn(current, &owner, &base).slots;
        let cells = page(
            &slots,
            current,
            &owner,
            requested,
            config::get().menu.max_slots_per_page,
            cosmetics,
        );
        (slots, cells)
    })?;
    let (page, pages, cells) = cells?;
    let toggle = slots
        .iter()
        .any(|slot| slot.use_native_gui && slot.add_cosmetic && slot.size != 0);
    let cosmetics = toggle && cosmetics;
    let mut view = View {
        owner,
        generation,
        page,
        cosmetics,
        cells,
        insertable: 0,
    };
    let count = view.cells.len();
    let arrows = if pages > 1 { 2 } else { 0 };
    let length = (count + arrows + usize::from(toggle)).next_multiple_of(STOCK_COLUMNS);
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        length
    ];
    for (index, (permission, cell)) in access.iter_mut().zip(&view.cells).enumerate() {
        permission.take = true;
        permission.insert = active(&slots, cell).is_some();
        if permission.insert {
            view.insertable |= 1 << index;
        }
    }
    let mut controls = Vec::new();
    if toggle {
        controls.push(Control {
            slot: (length - arrows - 1) as u8,
            tag: TOGGLE_COSMETICS,
        });
    }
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
    let title = if cosmetics {
        "Curios (Cosmetic)"
    } else {
        "Curios"
    };
    let title = if pages == 1 {
        title.into()
    } else {
        format!("{title} ({}/{pages})", page + 1)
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
                    .map(|(id, index, layer)| {
                        current
                            .stacks(&owner, id, *layer)
                            .and_then(|stacks| stacks.get(*index))
                            .filter(|stack| !stack.is_empty())
                            .map(bytes_u8)
                    })
                    .collect::<Vec<_>>()
            })?;
            stacks.resize(length, None);
            for control in &controls {
                let icon = if control.tag == TOGGLE_COSMETICS {
                    let item = if cosmetics {
                        "minecraft:glow_ink_sac"
                    } else {
                        "minecraft:ink_sac"
                    };
                    button(item, "Toggle Cosmetics")
                } else if control.tag < page as u64 {
                    button("minecraft:arrow", "Previous Page")
                } else {
                    button("minecraft:arrow", "Next Page")
                };
                stacks[usize::from(control.slot)] = Some(icon?);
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
                y: if control.tag == TOGGLE_COSMETICS {
                    TOP + arrows as u16 * SLOT_SIZE
                } else if control.tag < page as u64 {
                    TOP
                } else {
                    TOP + SLOT_SIZE
                },
            });
        }
        let rows = count.div_ceil(columns).max(arrows + usize::from(toggle));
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

// Rebuild after the click has committed and released the managed menu lock.
// A player who closed or switched menus in the meantime stays out.
pub(super) fn refresh(
    runtime: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    owner: [u8; UUID_BYTES],
) -> Option<()> {
    let inventory = REFRESH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), owner))?;
    let player = entity.as_player()?;
    let (_, context) = runtime.screens?.context(&player, runtime.menu, inventory)?;
    let view = current(runtime, &context)?;
    open(runtime, world, &player, owner, view.page, view.cosmetics)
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
    let (page, cosmetics) = match event.tag {
        TOGGLE_COSMETICS => (view.page, !view.cosmetics),
        next if next.abs_diff(view.page as u64) == 1 => (next as usize, view.cosmetics),
        _ => return,
    };
    open(
        runtime,
        event.world,
        &event.player,
        view.owner,
        page,
        cosmetics,
    );
}

pub(super) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let (Some(&runtime), Some(item)) = (RUNTIME.get(), item_id(stack)) else {
        return false;
    };
    let Some(view) = current(runtime, context) else {
        return false;
    };
    view.accepts(usize::from(slot), runtime, &player_slots(runtime), &item)
}

pub(super) fn route(context: &[u8], stack: &[u8]) -> u64 {
    let (Some(&runtime), Some(item)) = (RUNTIME.get(), item_id(stack)) else {
        return 0;
    };
    let Some(view) = current(runtime, context) else {
        return 0;
    };
    let slots = player_slots(runtime);
    (0..view.cells.len())
        .filter(|&index| view.accepts(index, runtime, &slots, &item))
        .fold(0, |mask, index| mask | (1 << index))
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
    let base = player_slots(runtime);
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
    let slots = attributes::worn(&current, &view.owner, &base).slots;
    for (position, (previous, next)) in before.zip(proposed).enumerate() {
        let Some(cell @ (id, index, layer)) = view.cells.get(position) else {
            // Page controls and stock padding are immutable.
            if !same_stack(previous, next) {
                return;
            }
            continue;
        };
        let saved = current
            .stacks(&view.owner, id, *layer)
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
        current.set(&view.owner, id, *index, *layer, next);
    }
    let changed_size = current.resize(&view.owner, &base, &slots);
    if let Ok(record) = fastnbt::to_bytes(&current)
        && event.change.commit_checked(
            runtime.checked,
            ArchiveEdit {
                key: runtime.key,
                expected: image.as_deref(),
                replacement: &record,
            },
        )
        && changed_size
    {
        REFRESH
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((world.id(), view.owner), event.change.inventory);
    }
}
