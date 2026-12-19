use fastnbt::Value;
use moddedmc_api::{interaction::BlockItemPlaced, stacks::MAX_STACK_BYTES, text_localization};

use crate::{blocks::storage, inventory::Compound};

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
pub(crate) fn restore_item_name(item: &Compound, saved: &mut Compound) {
    if let Some(name) = item_name(item) {
        saved.insert(STORAGE_NAME.into(), name.clone());
    }
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    if storage(event.state).is_none() {
        return;
    }
    let name = || {
        let item: Compound = fastnbt::from_bytes(event.original).ok()?;
        item_name(&item).cloned()
    };
    let (Some(name), Some(snapshot)) = (name(), event.world.entity_snapshot(event.position)) else {
        return;
    };
    if snapshot.state != event.state {
        return;
    }
    let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return;
    };
    if saved.get(STORAGE_NAME) == Some(&name) {
        return;
    }
    saved.insert(STORAGE_NAME.into(), name);
    if let Ok(next) = fastnbt::to_bytes(&saved) {
        event.world.compare_entity(event.position, &snapshot, &next);
    }
}

pub(crate) fn menu_name(saved: &[u8]) -> Option<String> {
    let saved: Compound = fastnbt::from_bytes(saved).ok()?;
    let json = serde_json::to_string(saved.get(STORAGE_NAME)?).ok()?;
    text_localization::require().ok()?.resolve(&json)
}

pub(crate) fn decorate_item(item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    let mut saved: Compound = fastnbt::from_bytes(saved).ok()?;
    let name = saved.remove(STORAGE_NAME)?;
    let mut item: Compound = fastnbt::from_bytes(item).ok()?;
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    components.insert(ITEM_NAME.into(), name);
    let item = fastnbt::to_bytes(&item).ok()?;
    (item.len() <= MAX_STACK_BYTES).then_some(item)
}
