//! Release TinyPotatoBlockItem state normalization and inventory updates.
use super::{ANGRY, Compound, ID, Stack, component_text};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{self, Entities, EntitiesExtension},
    lifecycle::{self, Lifecycle},
    player_transactions::{SlotEdit, Transactions},
    stacks::{self, GroundEntities, GroundItemTick, ItemStacks},
};
use std::sync::OnceLock;

const LEGACY: &str = "angery";
const TICKS: &str = "quark:ticks";
const ANGRY_NAME: &str = "block.quark.tiny_potato.angry";
const DEFAULT_NAME: &str = "block.quark.tiny_potato";
const TYPOS: &[&str] = &[
    "vaskii", "vazki", "voskii", "vazkkii", "vazkki", "vazzki", "vaskki", "vozkii", "vazkil",
    "vaskil", "vazkill", "vaskill", "vaski",
];

struct Host {
    entities: Entities,
    transactions: Transactions,
    chat: Lifecycle,
    stacks: ItemStacks,
    ground: GroundEntities,
}
static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn require(transactions: Transactions) -> Result<(), InterfaceUnavailable> {
    transactions.require_equipment()?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Players,
        EntitiesExtension::Player,
        EntitiesExtension::PlayerInventory,
    ] {
        entities.require_extension(extension)?;
    }
    let _ = HOST.set(Host {
        entities,
        transactions,
        chat: lifecycle::require()?.require_components()?,
        stacks: stacks::require()?,
        ground: stacks::require_ground_entities()?.require_item_tick()?,
    });
    Ok(())
}

pub(super) fn register_ground_tick(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    host.ground
        .on_item_tick(reg, ID, f64::INFINITY, tick_ground)
}

fn tick_ground(event: GroundItemTick<'_>) {
    let Some(host) = HOST.get() else { return };
    let Some(before) = host.stacks.entity_stack(event.item) else {
        return;
    };
    let Some(mut stack) = Stack::read(&before) else {
        return;
    };
    if stack.id() != ID {
        return;
    }
    let original = stack.clone();
    normalize(&mut stack);
    if stack != original
        && let Some(after) = stack.bytes()
    {
        host.stacks.set_entity_stack(event.item, &after);
    }
}

pub(super) fn child_message(player: moddedmc_api::Player<'_>, relation: &str) {
    if let Some(host) = HOST.get() {
        let component = serde_json::json!({"translate": format!("quark.misc.my_{relation}")});
        host.chat
            .send_component(player, &component.to_string(), true);
    }
}

fn compound(value: &Value) -> Option<&Compound> {
    if let Value::Compound(value) = value {
        Some(value)
    } else {
        None
    }
}

fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Byte(v) => Some(*v != 0),
        Value::Short(v) => Some(*v != 0),
        Value::Int(v) => Some(*v != 0),
        Value::Long(v) => Some(*v != 0),
        _ => None,
    }
}

pub(super) fn is_angry(stack: &Stack) -> bool {
    let Some(components) = stack.components() else {
        return false;
    };
    components
        .get("minecraft:block_entity_data")
        .and_then(compound)
        .and_then(|data| data.get(LEGACY))
        .and_then(boolean)
        .or_else(|| {
            components
                .get("minecraft:custom_data")
                .and_then(compound)
                .and_then(|data| data.get(ANGRY))
                .and_then(boolean)
        })
        .unwrap_or(false)
}

fn translation(key: &str) -> Value {
    Value::Compound(
        [("translate".into(), Value::String(key.into()))]
            .into_iter()
            .collect(),
    )
}

fn is_translation(value: &Value, key: &str) -> bool {
    compound(value).is_some_and(|fields| {
        fields.get("translate") == Some(&Value::String(key.into()))
            && fields
                .keys()
                .all(|field| field == "translate" || field == "type")
    })
}

/// Migrate the old block-entity marker without dropping any unrelated data.
/// False custom markers are absent in the release's canonical item state.
pub(super) fn normalize(stack: &mut Stack) {
    if stack.id() != ID {
        return;
    }
    let angry = is_angry(stack);
    let Some(Value::Compound(components)) = stack.0.get_mut("components") else {
        return;
    };
    if components
        .get("minecraft:custom_data")
        .is_some_and(|data| compound(data).is_none())
    {
        return;
    }
    if let Some(Value::Compound(data)) = components.get_mut("minecraft:block_entity_data")
        && data.get(LEGACY).and_then(boolean).is_some()
    {
        data.remove(LEGACY);
    }
    if angry {
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()));
        if let Value::Compound(data) = custom {
            data.insert(ANGRY.into(), Value::Byte(1));
        }
        let current = components.get("minecraft:item_name");
        if current.is_none() || current.is_some_and(|value| is_translation(value, DEFAULT_NAME)) {
            components.insert("minecraft:item_name".into(), translation(ANGRY_NAME));
        }
    } else {
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data")
            && data.get(ANGRY).and_then(boolean).is_some()
        {
            data.remove(ANGRY);
            if data.is_empty() {
                components.remove("minecraft:custom_data");
            }
        }
        if components
            .get("minecraft:item_name")
            .is_some_and(|value| is_translation(value, ANGRY_NAME))
        {
            components.remove("minecraft:item_name");
        }
    }
    if components.is_empty() {
        stack.0.remove("components");
    }
}

/// Advance the per-stack easter egg only on the release's 30-tick boundary.
fn advance_message(stack: &mut Stack) -> Option<i32> {
    let Value::Compound(components) = stack.0.get_mut("components")? else {
        return None;
    };
    let name = component_text(components.get("minecraft:custom_name")?);
    if !TYPOS.contains(&name.as_str()) {
        return None;
    }
    let custom = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()));
    let Value::Compound(data) = custom else {
        return None;
    };
    let ticks = match data.get(TICKS) {
        Some(Value::Int(ticks)) => *ticks,
        None => 0,
        _ => return None,
    };
    if !(0..17).contains(&ticks) {
        return None;
    }
    data.insert(TICKS.into(), Value::Int(ticks + 1));
    Some(ticks)
}

pub(super) fn tick_players(world: World<'_>) {
    let Some(host) = HOST.get() else {
        return;
    };
    for id in host.entities.players(world) {
        let _ = host.entities.with_entity(world, id, |entity| {
            let Some(age) = entity.age() else {
                return;
            };
            if age % 10 != 0 {
                return;
            }
            let message_tick = age % 30 == 0;
            for slot in 0..=40 {
                if entity.player_inventory_item(slot).as_deref() != Some(ID) { continue; }
                let Some(before) = entity.player_inventory_stack(slot) else { continue; };
                let Some(mut stack) = Stack::read(&before) else { continue; };
                if stack.id() != ID { continue; }
                let original = stack.clone();
                normalize(&mut stack);
                let message = if message_tick { advance_message(&mut stack) } else { None };
                if stack == original { continue; }
                let Some(after) = stack.bytes() else { continue; };
                let edit = SlotEdit { slot, expected: &before, replacement: &after };
                if host.transactions.compare_equipped(world, entity, &[edit], None)
                    && let Some(index) = message
                    && let Some(player) = entity.as_player() {
                    let component = serde_json::json!({
                        "translate": format!("quark.misc.you_came_to_the_wrong_neighborhood.{index}"),
                        "color": "red"
                    });
                    host.chat.send_component(player, &component.to_string(), false);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_nbt(value: Value) -> Stack {
        Stack::read(&fastnbt::to_bytes(&value).unwrap()).unwrap()
    }

    #[test]
    fn legacy_marker_migrates_and_preserves_name_count_and_other_data() {
        let mut stack = from_nbt(fastnbt::nbt!({"id": ID, "count": 3i32,
            "components": {"minecraft:block_entity_data": {"id": ID, "angery": 1i8, "keep": 4i32},
                "minecraft:custom_data": {"marker": 8i32}, "minecraft:custom_name": "Bob"}}));
        normalize(&mut stack);
        assert!(is_angry(&stack));
        assert_eq!(stack.count(), 3);
        let components = stack.components().unwrap();
        let legacy = compound(&components["minecraft:block_entity_data"]).unwrap();
        let data = compound(&components["minecraft:custom_data"]).unwrap();
        assert!(!legacy.contains_key(LEGACY));
        assert_eq!(legacy["keep"], Value::Int(4));
        assert_eq!(data[ANGRY], Value::Byte(1));
        assert_eq!(data["marker"], Value::Int(8));
        assert_eq!(
            components["minecraft:custom_name"],
            Value::String("Bob".into())
        );
        assert_eq!(components["minecraft:item_name"], translation(ANGRY_NAME));
        let once = stack.clone();
        normalize(&mut stack);
        assert_eq!(stack, once);
    }

    #[test]
    fn false_markers_and_only_our_angry_name_are_removed() {
        let mut stack = from_nbt(fastnbt::nbt!({"id": ID, "count": 1i32,
            "components": {"minecraft:block_entity_data": {"id": ID, "angery": 0i8},
                "minecraft:custom_data": {"quark:is_angry": 1i8, "keep": 5i32},
                "minecraft:item_name": {"translate": ANGRY_NAME}}}));
        normalize(&mut stack);
        assert!(!is_angry(&stack));
        let components = stack.components().unwrap();
        assert!(!components.contains_key("minecraft:item_name"));
        assert_eq!(
            compound(&components["minecraft:custom_data"]).unwrap(),
            &[("keep".into(), Value::Int(5))].into_iter().collect()
        );
    }

    #[test]
    fn typo_messages_have_exactly_seventeen_persisted_steps() {
        let mut stack = from_nbt(fastnbt::nbt!({"id": ID, "count": 1i32,
            "components": {"minecraft:custom_name": "vaskii"}}));
        for index in 0..17 {
            assert_eq!(advance_message(&mut stack), Some(index));
            stack = Stack::read(&stack.bytes().unwrap()).unwrap();
        }
        assert_eq!(advance_message(&mut stack), None);
        let mut ordinary = from_nbt(fastnbt::nbt!({"id": ID, "count": 1i32,
            "components": {"minecraft:custom_name": "Vaskii"}}));
        assert_eq!(advance_message(&mut ordinary), None);
    }
}
