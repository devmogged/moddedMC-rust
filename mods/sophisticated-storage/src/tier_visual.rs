//! Permanent item-storage tier overlays. The saved setting is authoritative;
//! the block-state projection can be rebuilt after load or portable placement.
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
};

use crate::{
    API,
    blocks::{Family, Storage, storage},
    inventory::Compound,
    locking,
};

pub(crate) fn supports(storage: &Storage) -> bool {
    storage.family == Family::Chest
}

pub(crate) fn model(storage: &Storage, base: &str) -> String {
    let tier = match storage.slots {
        45 => "copper",
        54 => "iron",
        81 => "gold",
        108 => "diamond",
        132 => "netherite",
        _ => "wood",
    };
    let base = base
        .strip_prefix("sophisticatedstorage:block/")
        .unwrap_or(base);
    format!("sophisticatedstorage:block/tier/{tier}/{base}")
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if event.reason != content::UNLOADED && storage(event.state).is_some_and(supports) {
            refresh(world, event.position);
        }
    }
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    let next = || {
        let snapshot = world.entity_snapshot(position)?;
        if !supports(storage(snapshot.state)?) {
            return None;
        }
        let data: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        let visible = locking::shows_tier(&data);
        let content = API.get()?.content;
        let description = content.describe_state(snapshot.state)?;
        let (id, properties) = description.strip_suffix(']')?.split_once('[')?;
        let hidden = properties.split(',').any(|prop| prop == "show_tier=false");
        if hidden != visible {
            return None;
        }
        let selector = if visible {
            let properties = properties
                .split(',')
                .filter(|prop| *prop != "show_tier=false")
                .collect::<Vec<_>>()
                .join(",");
            format!("{id}[{properties}]")
        } else {
            format!("{id}[{properties},show_tier=false]")
        };
        Some((snapshot.state, content.state(&selector)?))
    };
    if let Some((expected, next)) = next()
        && expected != next
    {
        world.compare_state(position, expected, next);
    }
}
