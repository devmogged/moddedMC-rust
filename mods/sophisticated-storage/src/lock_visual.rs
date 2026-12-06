use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use crate::{
    blocks::{Family, storage},
    inventory::Compound,
    limited::Direction,
    locking, packing, tanks,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::{self, ItemDisplay},
};

type Icons = HashMap<(usize, Pos), (u32, i32)>;
static ICONS: LazyLock<Mutex<Icons>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !supports_lock(event.state) && !supports_lock(event.previous) {
            continue;
        }
        if event.reason == content::UNLOADED {
            remove(world, event.position);
        } else {
            refresh(world, event.position);
        }
    }
}

fn supports_lock(state: u32) -> bool {
    storage(state).is_some() || tanks::is_state(state)
}

fn remove(world: World<'_>, position: Pos) {
    let previous = ICONS
        .lock()
        .ok()
        .and_then(|mut icons| icons.remove(&(world.id(), position)));
    if let (Some((_, handle)), Ok(displays)) = (previous, stacks::require_displays()) {
        displays.remove(world, handle);
    }
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    let placement = || {
        let snapshot = world.entity_snapshot(position)?;
        let nbt = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        if !locking::shows_lock(&nbt) || packing::is_packed_bytes(&snapshot.nbt) {
            return None;
        }
        let direction = Direction::read(snapshot.state)?;
        let (right, top, depth) = if tanks::is_state(snapshot.state) {
            (0.0, 0.38, 0.52)
        } else {
            let storage = storage(snapshot.state)?;
            match storage.family {
                Family::Chest => (0.0, 0.09, 0.46),
                _ if storage.is_limited() => (0.34, 0.38, 0.52),
                _ => (0.0, 0.08, 0.52),
            }
        };
        let (position, rotation) = direction.display(position, right, top, depth);
        Some((snapshot.state, position, rotation))
    };
    let Some((state, center, rotation)) = placement() else {
        remove(world, position);
        return;
    };
    if ICONS.lock().ok().is_some_and(|icons| {
        icons
            .get(&(world.id(), position))
            .is_some_and(|(saved, _)| *saved == state)
    }) {
        return;
    }
    remove(world, position);
    let Ok(displays) = stacks::require_displays() else {
        return;
    };
    let stack = Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:item_model".into(),
                Value::String("sophisticatedstorage:moddedmc/parts/storage_lock".into()),
            )])),
        ),
    ]);
    let Ok(bytes) = fastnbt::to_bytes(&stack) else {
        return;
    };
    if let Some(handle) = displays.spawn_item(
        world,
        &bytes,
        &ItemDisplay {
            position: center,
            rotation,
            scale: 0.22,
            context: 8,
            interpolation: 0,
        },
    ) && let Ok(mut icons) = ICONS.lock()
    {
        icons.insert((world.id(), position), (state, handle));
    }
}
