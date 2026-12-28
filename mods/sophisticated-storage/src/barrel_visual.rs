//! One visual per decorated barrel, composed from its actual seven saved surfaces.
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
    barrel_material::{self, MATERIALS},
    blocks::{self, Family},
    filters,
    inventory::Compound,
    limited::Direction,
    packing,
};

pub(crate) const MODEL: &str = "sophisticatedstorage:moddedmc/parts/barrel/materials";

// Existing palette layers still work without companion substitution. Every
// generic fallback region has a distinct vanilla atlas sprite, letting the
// client substitute just those quads without allocating a block identity.
const FALLBACK_SPRITES: [&str; 7] = [
    "minecraft:block/andesite",
    "minecraft:block/diorite",
    "minecraft:block/granite",
    "minecraft:block/tuff",
    "minecraft:block/calcite",
    "minecraft:block/polished_andesite",
    "minecraft:block/polished_diorite",
];
type Materials = [Option<usize>; 7];

struct Overlay {
    state: u32,
    surfaces: Materials,
    display: i32,
}

static OVERLAYS: LazyLock<Mutex<HashMap<(usize, Pos), Overlay>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn is_barrel(state: u32) -> bool {
    blocks::storage(state).is_some_and(|block| block.family == Family::Barrel)
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !(is_barrel(event.state) || is_barrel(event.previous)) {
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
    let old = OVERLAYS
        .lock()
        .ok()
        .and_then(|mut all| all.remove(&(world.id(), position)));
    if let (Some(old), Ok(displays)) = (old, stacks::require_displays()) {
        displays.remove(world, old.display);
    }
}

fn material_stack(surfaces: Materials) -> Option<Vec<u8>> {
    let strings: Vec<_> = surfaces
        .into_iter()
        .map(|index| index.and_then(barrel_material::material_name).unwrap_or(""))
        .collect();
    let mut display_data = Compound::from([(
        "moddedmc:display_light_exterior".into(),
        fastnbt::Value::Byte(1),
    )]);
    let replacements: Compound = FALLBACK_SPRITES
        .into_iter()
        .zip(&strings)
        .filter(|(_, material)| {
            !material.is_empty() && !barrel_material::BAKED_MATERIALS.contains(material)
        })
        .map(|(from, to)| (from.to_owned(), fastnbt::Value::String((*to).into())))
        .collect();
    if !replacements.is_empty() {
        display_data.insert(
            "moddedmc:item_sprite_substitutions".into(),
            fastnbt::Value::Compound(replacements),
        );
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:item_model": MODEL,
            "minecraft:custom_model_data": { "strings": strings },
            "minecraft:custom_data": display_data
        }
    }))
    .ok()
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    let appearance = || {
        let saved = world.entity_snapshot(position)?;
        if !is_barrel(saved.state) || packing::is_packed_bytes(&saved.nbt) {
            return None;
        }
        let data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
        let decoded = barrel_material::inflate(filters::compound(&data, MATERIALS)?)?;
        let surfaces = decoded.map(|id| id.and_then(barrel_material::material_index));
        Some((saved.state, Direction::read(saved.state)?, surfaces))
    };
    let Some((state, facing, surfaces)) = appearance() else {
        remove(world, position);
        return;
    };
    let key = (world.id(), position);
    if OVERLAYS.lock().ok().is_some_and(|all| {
        all.get(&key)
            .is_some_and(|old| old.state == state && old.surfaces == surfaces)
    }) {
        return;
    }
    remove(world, position);
    let (Some(stack), Ok(items)) = (material_stack(surfaces), stacks::require_item_transforms())
    else {
        return;
    };
    let (center, rotation) = facing.display(position, 0.0, 0.0, 0.0);
    let Some(display) = items.spawn(
        world,
        &stack,
        &BlockDisplay {
            position: center,
            translation: [0.0; 3],
            rotation,
            scale: [1.0; 3],
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: -1,
        },
        0,
    ) else {
        return;
    };
    if let Ok(mut all) = OVERLAYS.lock() {
        all.insert(
            key,
            Overlay {
                state,
                surfaces,
                display,
            },
        );
    } else if let Ok(displays) = stacks::require_displays() {
        displays.remove(world, display);
    }
}
