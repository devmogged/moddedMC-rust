//! The tier is a separate render layer, as in the released storage models.
//! Do not allocate a new physical carrier for every tier/wood/facing combination:
//! the saved setting is authoritative and the trim has no collision.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::BlockDisplay,
    content::{self, ContentEvent, World},
    stacks,
};

use crate::{
    API,
    blocks::{Family, Storage, storage},
    inventory::Compound,
    limited::Direction,
    locking,
};

type Frames = HashMap<(usize, Pos), (u32, i32)>;
static FRAMES: LazyLock<Mutex<Frames>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_item_transforms()?;
    stacks::require_displays()?;
    Ok(())
}

pub(crate) fn supports(storage: &Storage) -> bool {
    matches!(storage.family, Family::Chest | Family::Barrel)
}

fn model(storage: &Storage, description: &str) -> Option<String> {
    let (_, properties) = description.strip_suffix(']')?.split_once('[')?;
    let property = |key: &str| {
        properties.split(',').find_map(|entry| {
            let (name, value) = entry.split_once('=')?;
            (name == key).then_some(value)
        })
    };
    let shape = match storage.family {
        Family::Barrel => "barrel",
        Family::Chest => match property("type")? {
            "single" => "chest",
            "left" => "chest_left",
            "right" => "chest_right",
            _ => return None,
        },
        Family::Shulker => return None,
    };
    // Limited barrels have one to four slots regardless of their tier.
    let id = storage.id.strip_prefix("sophisticatedstorage:")?;
    let id = id.strip_prefix("limited_").unwrap_or(id);
    let tier = ["copper", "iron", "gold", "diamond", "netherite"]
        .into_iter()
        .find(|tier| {
            id.strip_prefix(tier)
                .is_some_and(|rest| rest.starts_with('_'))
        })
        .unwrap_or("wood");
    let name = if tier == "wood" && storage.family == Family::Chest {
        property("wood").map_or_else(|| shape.to_owned(), |wood| format!("{wood}_{shape}"))
    } else {
        shape.to_owned()
    };
    Some(format!(
        "sophisticatedstorage:moddedmc/parts/tier/{tier}/{name}"
    ))
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !storage(event.state).is_some_and(supports)
            && !storage(event.previous).is_some_and(supports)
        {
            continue;
        }
        if event.reason == content::UNLOADED {
            remove(world, event.position);
        } else {
            refresh(world, event.position);
        }
    }
}

fn remove(world: World<'_>, position: Pos) {
    let old = FRAMES
        .lock()
        .ok()
        .and_then(|mut frames| frames.remove(&(world.id(), position)));
    if let (Some((_, handle)), Ok(displays)) = (old, stacks::require_displays()) {
        displays.remove(world, handle);
    }
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    let placement = || {
        let snapshot = world.entity_snapshot(position)?;
        let storage = storage(snapshot.state)?;
        if !supports(storage) {
            return None;
        }
        let data: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        if !locking::shows_tier(&data) {
            return None;
        }
        let description = API.get()?.content.describe_state(snapshot.state)?;
        let model = model(storage, &description)?;
        let (center, rotation) = Direction::read(snapshot.state)?.display(position, 0.0, 0.0, 0.0);
        Some((snapshot.state, model, center, rotation))
    };
    let Some((state, model, center, rotation)) = placement() else {
        remove(world, position);
        return;
    };
    let key = (world.id(), position);
    if FRAMES
        .lock()
        .ok()
        .is_some_and(|frames| frames.get(&key).is_some_and(|(saved, _)| *saved == state))
    {
        return;
    }
    remove(world, position);
    let Ok(items) = stacks::require_item_transforms() else {
        return;
    };
    let stack = Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Compound::from([
                ("minecraft:item_model".into(), Value::String(model)),
                (
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "moddedmc:display_light_exterior".into(),
                        Value::Byte(1),
                    )])),
                ),
            ])),
        ),
    ]);
    let Ok(bytes) = fastnbt::to_bytes(&stack) else {
        return;
    };
    if let Some(handle) = items.spawn(
        world,
        &bytes,
        &BlockDisplay {
            position: center,
            translation: [0.0; 3],
            rotation,
            scale: [1.0; 3],
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: -1,
        },
        // The trim is authored in block coordinates. The fixed item context
        // applies the inherited block-model half-scale, burying it in the chest.
        0,
    ) {
        if let Ok(mut frames) = FRAMES.lock() {
            frames.insert(key, (state, handle));
        } else if let Ok(displays) = stacks::require_displays() {
            displays.remove(world, handle);
        }
    }
}
