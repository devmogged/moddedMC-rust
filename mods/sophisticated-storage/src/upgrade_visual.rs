//! The permanently visible upgrade row on a barrel's front face.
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
    limited::Direction,
    locking, packing, stack_upgrades,
};

const UPGRADE_ITEM_SCALE: f32 = 0.125;

struct Row {
    state: u32,
    stacks: Vec<Vec<u8>>,
    handles: Vec<i32>,
}

static ROWS: LazyLock<Mutex<HashMap<(usize, Pos), Row>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn is_barrel(state: u32) -> bool {
    storage(state).is_some_and(|storage| storage.family == Family::Barrel)
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !is_barrel(event.state) && !is_barrel(event.previous) {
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
    let storage = storage(snapshot.state).filter(|storage| storage.family == Family::Barrel)?;
    if packing::is_packed_bytes(&snapshot.nbt) {
        return None;
    }
    let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    if !locking::shows_upgrades(&data) {
        return None;
    }
    let installed = stack_upgrades::read_slots(&data, storage.upgrade_slots)?;
    let stacks = installed
        .iter()
        .flatten()
        .map(fastnbt::to_bytes)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!stacks.is_empty()).then_some((snapshot.state, Direction::read(snapshot.state)?, stacks))
}

pub(crate) fn refresh(world: World<'_>, pos: Pos) {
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
    for (index, stack) in (0u8..).zip(&contents) {
        let right = 7.0 / 16.0 - f64::from(index) / 8.0;
        let (anchor, rotation) = facing.display(pos, right, -7.0 / 16.0, 0.502);
        let transform = BlockDisplay {
            position: center,
            translation: std::array::from_fn(|axis| (anchor[axis] - center[axis]) as f32),
            rotation,
            scale: [UPGRADE_ITEM_SCALE; 3],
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
