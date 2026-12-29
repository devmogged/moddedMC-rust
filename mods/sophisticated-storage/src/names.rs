use fastnbt::Value;
use moddedmc_api::{interaction::BlockItemPlaced, stacks::MAX_STACK_BYTES, text_localization};

use crate::{blocks::storage, inventory::Compound, release_block_components::PLAN};

const ITEM_NAME: &str = "minecraft:custom_name";
const STORAGE_NAME: &str = "displayName";

fn item_name(item: &Compound) -> Option<&Value> {
    let Value::Compound(components) = item.get("components")? else {
        return None;
    };
    components.get(ITEM_NAME)
}

pub(crate) fn player_item_name(item: &Compound) -> Option<String> {
    // Native mod items may use "paper" as a carrier. Only explicit item data
    // can override the registered logical name in upgrade feedback.
    let json = serde_json::to_string(item_name(item)?).ok()?;
    text_localization::require().ok()?.resolve(&json)
}

/// A packed item's current custom name overrides its previously saved name.
pub(crate) fn restore_item_name(id: &str, item: &Compound, saved: &mut Compound) -> bool {
    PLAN.place(id, item, saved)
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    let Some(storage) = storage(event.state) else {
        return;
    };
    let Ok(item) = fastnbt::from_bytes::<Compound>(event.original) else {
        return;
    };
    if !PLAN.has_item_data(storage.id, &item) {
        return;
    }
    let Some(snapshot) = event
        .world
        .entity_snapshot(event.position)
        .filter(|s| s.state == event.state)
    else {
        return;
    };
    let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return;
    };
    if restore_item_name(storage.id, &item, &mut saved)
        && let Ok(bytes) = fastnbt::to_bytes(&saved)
    {
        event
            .world
            .compare_entity(event.position, &snapshot, &bytes);
    }
}

/// Resolve the current physical item's explicit hover name. Only owners
/// with a separately known static default may supply it; the wood/material
/// variants are not interchangeable with a bare registered block title.
pub(crate) fn linked_item_name(carrier: &Compound, default: Option<&str>) -> Option<String> {
    match carrier.get("components") {
        Some(Value::Compound(parts)) => {
            if parts.contains_key(ITEM_NAME) {
                return crate::linker_presentation::carrier_custom_name(carrier);
            }
            if let Some(name) = parts.get("minecraft:item_name") {
                return crate::linker_presentation::resolve_name(name);
            }
        }
        Some(_) => return None,
        None => {}
    }
    default
        .filter(|name| crate::linker_presentation::valid_name(name))
        .map(str::to_owned)
}

/// Resolve the actual placed primary's explicit name. Unknown or invalid
/// presentation never inherits a clicked secondary's title.
pub(crate) fn linked_display_name(saved: &Compound, default: Option<&str>) -> Option<String> {
    match saved.get(STORAGE_NAME) {
        Some(name) => crate::linker_presentation::resolve_name(name),
        None => default
            .filter(|name| crate::linker_presentation::valid_name(name))
            .map(str::to_owned),
    }
}

pub(crate) fn menu_name(saved: &[u8]) -> Option<String> {
    let saved: Compound = fastnbt::from_bytes(saved).ok()?;
    let json = serde_json::to_string(saved.get(STORAGE_NAME)?).ok()?;
    text_localization::require().ok()?.resolve(&json)
}

pub(crate) fn decorate_item(id: &str, item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    PLAN.rolled(id, item, saved, MAX_STACK_BYTES)
}

/// Columns have no ordinary rolled item in the original. Their *paid packed group*
/// collects the name through its own validated packing path, not a block loot rule.
pub(crate) fn packed<'a>(block: &'a [&'a str; 1]) -> moddedmc_block_components::Projection<'a> {
    if crate::tanks::is_id(block[0]) {
        moddedmc_block_components::Projection {
            blocks: block,
            fields: PLAN.fields,
        }
    } else {
        PLAN
    }
}
