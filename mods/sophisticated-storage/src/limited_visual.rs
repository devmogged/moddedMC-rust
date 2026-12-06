use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_displays::BlockDisplay,
    content::{self, ContentEvent, World},
    stacks::{self, ItemDisplay, TextDisplay, TextDisplayHandle},
};

use crate::{
    blocks::storage,
    inventory::Inventory,
    limited::{Direction, slot_color},
    packing,
};

struct Face {
    state: u32,
    slots: [Option<Slot>; 4],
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

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_displays()?;
    stacks::require_text_displays()?;
    Ok(())
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    if let Ok(mut dirty) = DIRTY.lock() {
        dirty.entry(world.id()).or_default().insert(position);
    }
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let mut dirty = DIRTY
        .lock()
        .ok()
        .and_then(|mut dirty| dirty.remove(&world.id()))
        .unwrap_or_default();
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
        let inventory = Inventory::read(&snapshot.nbt, storage.slots)?;
        Some((
            snapshot.state,
            storage.slots,
            Direction::read(snapshot.state)?,
            inventory,
        ))
    };
    let Some((state, capacity, direction, inventory)) = after() else {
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
            }
        }
    };
    for (slot, previous) in face.slots.iter_mut().enumerate() {
        *previous = match inventory
            .preview(slot)
            .or_else(|| crate::locking::remembered_visual(inventory.entity_data(), slot))
        {
            Some((count, template)) => render_slot(
                world,
                position,
                direction,
                capacity,
                slot,
                count,
                crate::locking::shows_counts(inventory.entity_data()),
                slot_color(inventory.entity_data(), slot),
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
    if face.slots.iter().any(Option::is_some)
        && let Ok(mut faces) = FACES.lock()
    {
        faces.insert((world.id(), position), face);
    }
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
