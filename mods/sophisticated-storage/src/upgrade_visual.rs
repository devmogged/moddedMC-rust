//! Permanently visible upgrade rows on storage front faces.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    Pos,
    abi::BlockDisplay,
    content::{self, ContentEvent, World},
    stacks,
};

use crate::{
    blocks::{Family, storage},
    double_chests::Container,
    limited::Direction,
    locking, packing, stack_upgrades, tanks,
};

const UPGRADE_ITEM_SCALE: f32 = 0.125;

struct Row {
    state: u32,
    stacks: Vec<Vec<u8>>,
    handles: Vec<i32>,
}

static ROWS: LazyLock<Mutex<HashMap<(usize, Pos), Row>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn supports_row(state: u32) -> bool {
    tanks::is_state(state) || storage(state).is_some()
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !supports_row(event.state) && !supports_row(event.previous) {
            continue;
        }
        if event.reason == content::UNLOADED {
            remove(world, event.position);
        } else {
            refresh(world, event.position);
        }
    }
}

fn remove(world: World<'_>, pos: Pos) {
    let old = ROWS
        .lock()
        .ok()
        .and_then(|mut rows| rows.remove(&(world.id(), pos)));
    if let (Some(row), Ok(displays)) = (old, stacks::require_displays()) {
        for handle in row.handles {
            displays.remove(world, handle);
        }
    }
}

fn ingredients(world: World<'_>, pos: Pos) -> Option<(u32, Direction, Vec<Vec<u8>>)> {
    let snapshot = world.entity_snapshot(pos)?;
    if packing::is_packed_bytes(&snapshot.nbt) {
        return None;
    }
    let (data, upgrade_slots) = if tanks::is_state(snapshot.state) {
        let (view, _, data) = tanks::upgrade_view(world, pos)?;
        // A column has one wrapper and renders its upgrade row on the primary cell.
        if view.position != pos {
            return None;
        }
        (data, usize::from(view.upgrade_slots))
    } else {
        let storage = storage(snapshot.state)?;
        let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        let count = crate::upgrade_slots::count(storage, &data);
        (data, count)
    };
    if !locking::shows_upgrades(&data) {
        return None;
    }
    let installed = stack_upgrades::read_slots(&data, upgrade_slots)?;
    let stacks = installed
        .iter()
        .flatten()
        .map(fastnbt::to_bytes)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!stacks.is_empty()).then_some((snapshot.state, Direction::read(snapshot.state)?, stacks))
}

pub(crate) fn refresh(world: World<'_>, pos: Pos) {
    // The right chest owns both halves' upgrade slots. Resolve a click or
    // neighbor event on the left half to that same row and discard any old row.
    if let Some(snapshot) = world.entity_snapshot(pos)
        && storage(snapshot.state).is_some_and(|storage| storage.family == Family::Chest)
        && let Some(container) = Container::from_snapshot(world, pos, snapshot)
        && container.position != pos
    {
        remove(world, pos);
        refresh(world, container.position);
        return;
    }
    let Some((state, facing, contents)) = ingredients(world, pos) else {
        remove(world, pos);
        return;
    };
    let key = (world.id(), pos);
    if ROWS.lock().ok().is_some_and(|rows| {
        rows.get(&key)
            .is_some_and(|row| row.state == state && row.stacks == contents)
    }) {
        return;
    }
    remove(world, pos);
    let (Ok(items), Ok(displays)) = (
        stacks::require_item_transforms(),
        stacks::require_displays(),
    ) else {
        return;
    };
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let mut handles = Vec::with_capacity(contents.len());
    // The chest front is inset by one pixel; its row starts one pixel inward.
    let (start, depth) = match storage(state).map(|storage| storage.family) {
        Some(Family::Chest) => (6.0 / 16.0, 7.0 / 16.0 + 0.0075),
        Some(Family::Shulker) => (7.0 / 16.0, 0.5075),
        _ => (7.0 / 16.0, 0.502),
    };
    let width = 2.0 * start + f64::from(UPGRADE_ITEM_SCALE);
    let scale = UPGRADE_ITEM_SCALE.min((width / contents.len() as f64) as f32);
    let start = start + f64::from(UPGRADE_ITEM_SCALE - scale) / 2.0;
    for (index, stack) in (0u8..).zip(&contents) {
        let right = start - f64::from(index) * f64::from(scale);
        let (anchor, rotation) = facing.display(pos, right, -7.0 / 16.0, depth);
        let transform = BlockDisplay {
            position: center,
            translation: std::array::from_fn(|axis| (anchor[axis] - center[axis]) as f32),
            rotation,
            scale: [scale; 3],
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: -1,
        };
        let Some(handle) = items.spawn(world, stack, &transform, 8) else {
            break;
        };
        handles.push(handle);
    }
    if handles.len() == contents.len()
        && let Ok(mut rows) = ROWS.lock()
    {
        rows.insert(
            key,
            Row {
                state,
                stacks: contents,
                handles,
            },
        );
    } else {
        for handle in handles {
            displays.remove(world, handle);
        }
    }
}
