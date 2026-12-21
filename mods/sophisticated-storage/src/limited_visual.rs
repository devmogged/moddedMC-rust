use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_displays::{self, BlockDisplay, BlockDisplays},
    content::{self, ContentEvent, World},
    stacks::{self, ItemDisplay, TextDisplay, TextDisplayHandle},
};

use crate::{
    API,
    blocks::storage,
    inventory::{Inventory, stack_limit},
    limited::{Direction, slot_color},
    packing, stack_upgrades,
};

struct Face {
    state: u32,
    slots: [Option<Slot>; 4],
    fills: [Option<Fill>; 4],
}

struct Fill {
    handle: i32,
    ratio: f32,
}

struct Slot {
    item: i32,
    count: u32,
    color: u32,
    label: Option<TextDisplayHandle>,
}

type Faces = HashMap<(usize, Pos), Face>;
type Dirty = HashMap<usize, HashSet<Pos>>;
static FACES: LazyLock<Mutex<Faces>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static DIRTY: LazyLock<Mutex<Dirty>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_DIRTY: AtomicBool = AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_displays()?;
    stacks::require_text_displays()?;
    Ok(())
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    if let Ok(mut dirty) = DIRTY.lock() {
        dirty.entry(world.id()).or_default().insert(position);
        HAS_DIRTY.store(true, Ordering::Release);
    }
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let has_dirty = HAS_DIRTY.load(Ordering::Acquire);
    if events.is_empty() && !has_dirty {
        return;
    }
    let mut dirty = if has_dirty {
        let Ok(mut map) = DIRTY.lock() else {
            return;
        };
        if events.is_empty() && !map.contains_key(&world.id()) {
            return;
        }
        let removed = map.remove(&world.id()).unwrap_or_default();
        HAS_DIRTY.store(
            map.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
        removed
    } else {
        HashSet::new()
    };
    for event in events {
        if ![event.state, event.previous]
            .into_iter()
            .any(|state| storage(state).is_some_and(|storage| storage.is_limited()))
        {
            continue;
        }
        if event.reason == content::UNLOADED {
            dirty.remove(&event.position);
            if let Some(face) = take_face(world, event.position) {
                face.remove(world);
            }
        } else {
            dirty.insert(event.position);
        }
    }
    for position in dirty {
        refresh(world, position);
    }
}

fn take_face(world: World<'_>, position: Pos) -> Option<Face> {
    FACES.lock().ok()?.remove(&(world.id(), position))
}

impl Face {
    fn remove(self, world: World<'_>) {
        for slot in self.slots.into_iter().flatten() {
            slot.remove(world);
        }
        if let Ok(displays) = block_displays::require() {
            for fill in self.fills.into_iter().flatten() {
                displays.remove(world, fill.handle);
            }
        }
    }
}

impl Slot {
    fn remove(self, world: World<'_>) {
        if let Ok(displays) = stacks::require_displays() {
            displays.remove(world, self.item);
        }
        if let (Ok(labels), Some(label)) = (stacks::require_text_displays(), self.label) {
            labels.remove(world, label);
        }
    }
}

fn refresh(world: World<'_>, position: Pos) {
    let before = take_face(world, position);
    let after = || {
        let snapshot = world.entity_snapshot(position)?;
        let storage = storage(snapshot.state).filter(|storage| storage.is_limited())?;
        if packing::is_packed_bytes(&snapshot.nbt) {
            return None;
        }
        let physical = if crate::linked_storage::has_marker(&snapshot.nbt) {
            Some(fastnbt::from_bytes(&snapshot.nbt).ok()?)
        } else {
            None
        };
        let state = snapshot.state;
        let (inventory, profile) = if physical.is_some() {
            let container =
                crate::double_chests::Container::from_snapshot(world, position, snapshot)?;
            (container.inventory()?, container.storage)
        } else {
            (Inventory::read(&snapshot.nbt, storage.slots)?, storage)
        };
        Some((
            state,
            storage.slots,
            Direction::read(state)?,
            inventory,
            profile,
            physical,
        ))
    };
    let Some((state, capacity, direction, inventory, profile, physical)) = after() else {
        if let Some(face) = before {
            face.remove(world);
        }
        return;
    };
    let mut face = match before {
        Some(face) if face.state == state => face,
        other => {
            if let Some(face) = other {
                face.remove(world);
            }
            Face {
                state,
                slots: [const { None }; 4],
                fills: [const { None }; 4],
            }
        }
    };
    let shell = physical.as_ref().unwrap_or_else(|| inventory.entity_data());
    let show_fill = crate::locking::shows_fill_levels(shell);
    let show_counts = crate::locking::shows_counts(shell);
    let base_limit = stack_upgrades::base_limit(profile, inventory.entity_data());
    let block_displays = block_displays::require().ok();
    for (slot, previous) in face.slots.iter_mut().enumerate() {
        let actual = inventory.preview(slot);
        if let Some(displays) = block_displays {
            let ratio = if show_fill {
                actual.as_ref().and_then(|(count, template)| {
                    let api = API.get()?;
                    let native = api.stacks.info(template)?.max_count;
                    let limit = stack_limit(base_limit, template, native);
                    (limit != 0).then_some((*count as f32 / limit as f32).min(1.0))
                })
            } else {
                None
            };
            let fill = &mut face.fills[slot];
            *fill = render_fill(
                displays,
                world,
                direction,
                position,
                capacity,
                slot,
                ratio,
                fill.take(),
            );
        }
        *previous = match actual
            .or_else(|| crate::locking::remembered_visual(inventory.entity_data(), slot))
        {
            Some((count, template)) => render_slot(
                world,
                position,
                direction,
                capacity,
                slot,
                count,
                show_counts,
                slot_color(shell, slot),
                &template,
                previous.take(),
            ),
            None => {
                if let Some(previous) = previous.take() {
                    previous.remove(world);
                }
                None
            }
        };
    }
    if (face.slots.iter().any(Option::is_some) || face.fills.iter().any(Option::is_some))
        && let Ok(mut faces) = FACES.lock()
    {
        faces.insert((world.id(), position), face);
    }
}

#[allow(clippy::too_many_arguments)] // The fill bar shares the drawer plane and has its own display handle.
fn render_fill(
    displays: BlockDisplays,
    world: World<'_>,
    direction: Direction,
    block: Pos,
    slots: usize,
    slot: usize,
    ratio: Option<f32>,
    previous: Option<Fill>,
) -> Option<Fill> {
    let Some(ratio) = ratio.filter(|ratio| *ratio > 0.0) else {
        if let Some(previous) = previous {
            displays.remove(world, previous.handle);
        }
        return None;
    };
    if previous
        .as_ref()
        .is_some_and(|before| before.ratio.to_bits() == ratio.to_bits())
    {
        return previous;
    }
    let (x, y) = match (slots, slot) {
        (2 | 3, 0) | (4, 1) => (1, 9),
        (4, 0) => (14, 9),
        (4, 2) | (3, 1) => (14, 1),
        _ => (1, 1),
    };
    let width = 3.0 / 80.0;
    let height = if slots == 1 { 68.0 } else { 28.0 } / 80.0;
    let (position, rotation) = direction.display(
        block,
        (f64::from(x) + 0.2) / 16.0 - 0.5 + f64::from(width),
        (f64::from(y) + 0.2) / 16.0 - 0.5,
        0.51,
    );
    let display = BlockDisplay {
        position,
        translation: [0.0; 3],
        rotation,
        scale: [width, height * ratio, 0.008],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    };
    if let Some(previous) = previous {
        if displays.update(world, previous.handle, &display) {
            return Some(Fill { ratio, ..previous });
        }
        displays.remove(world, previous.handle);
    }
    let state = API.get()?.content.state("minecraft:lime_concrete")?;
    displays
        .spawn(world, state, &display)
        .map(|handle| Fill { handle, ratio })
}

#[allow(clippy::too_many_arguments)] // Each face slot has independent handles and a fixed position.
fn render_slot(
    world: World<'_>,
    position: Pos,
    direction: Direction,
    capacity: usize,
    slot: usize,
    count: u32,
    show_count: bool,
    color: u32,
    template: &[u8],
    previous: Option<Slot>,
) -> Option<Slot> {
    let displays = stacks::require_displays().ok()?;
    let labels = stacks::require_text_displays().ok()?;
    if let Some(mut previous) = previous {
        if previous.label.is_some() == show_count
            && displays.set_item(world, previous.item, template)
        {
            if let Some(label) = previous.label
                && (previous.count != count || previous.color != color)
            {
                labels.set_text(world, label, &count.to_string(), color);
            }
            previous.count = count;
            previous.color = color;
            return Some(previous);
        }
        previous.remove(world);
    }
    let (x, y) = match capacity {
        2 => (0.0, if slot == 0 { 0.25 } else { -0.25 }),
        3 if slot == 0 => (0.0, 0.25),
        3 => (if slot == 1 { -0.25 } else { 0.25 }, -0.25),
        4 => (
            if slot.is_multiple_of(2) { -0.25 } else { 0.25 },
            if slot < 2 { 0.25 } else { -0.25 },
        ),
        _ => (0.0, 0.0),
    };
    let scale = if capacity == 1 { 0.5 } else { 0.25 };
    let (item_position, rotation) = direction.display(position, x, y, 0.54);
    let item = displays.spawn_item(
        world,
        template,
        &ItemDisplay {
            position: item_position,
            rotation,
            scale,
            context: 8,
            interpolation: 0,
        },
    )?;
    let count_offset = if capacity == 1 { 0.25 } else { 0.11 };
    let count_scale = if capacity == 1 { 0.52 } else { 0.26 };
    // Text displays anchor below the line, while the barrel renderer anchors above it.
    let line_height = f64::from(count_scale) * 9.0 * 0.025;
    let (pos, rotation) = direction.display(position, x, y - count_offset - line_height, 0.51);
    let label = show_count
        .then(|| {
            labels.spawn(
                world,
                &count.to_string(),
                color,
                &TextDisplay {
                    transform: BlockDisplay {
                        position: pos,
                        translation: [0.0; 3],
                        rotation,
                        scale: [count_scale; 3],
                        transform_interpolation: 0,
                        position_interpolation: 0,
                        brightness: -1,
                    },
                    billboard: 0,
                    alignment: 0,
                    opacity: u8::MAX,
                    flags: 0,
                    background: 0,
                    line_width: 128,
                },
            )
        })
        .flatten();
    Some(Slot {
        item,
        count,
        color,
        label,
    })
}
