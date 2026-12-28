// Generated from original registered item properties by scripts/port_factories.py --tools.

use moddedmc_api::items::ArmorDefaults;

pub(crate) const RED_SAND_PAPER: u16 = 8;
pub(crate) const SAND_PAPER: u16 = 8;
pub(crate) const SUPER_GLUE: u16 = 99;

pub(crate) const CARDBOARD_ARMOR_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [1, 1, 1, 1],
    durability: None,
    enchantability: 4,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const COPPER_ARMOR_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [2, 4, 3, 1],
    durability: None,
    enchantability: 7,
    toughness: 0.0,
    knockback: 0.0,
};

/// Native armor component construction; the caller retains dynamic stats, repair and extras.
#[rustfmt::skip]
pub(crate) fn native_armor_components(
    equipped: [&str; 4],
    amounts: [f64; 3],
    counts: [i32; 2],
    additional_attributes: Vec<fastnbt::Value>,
    mut decorate: impl FnMut(&str, f64, &mut std::collections::HashMap<String, fastnbt::Value>),
) -> std::collections::HashMap<String, fastnbt::Value> {
    use fastnbt::{Value, nbt};
    use std::collections::HashMap;
    let [logical_id, slot, sound, asset] = equipped;
    let [durability, enchantability] = counts;
    let mut attributes = Vec::new();
    for (attribute, amount) in ["armor", "armor_toughness", "knockback_resistance"].into_iter().zip(amounts) {
        if amount == 0.0 && attribute != "armor" {
            continue;
        }
        let modifier_id = logical_id.to_owned();
        let mut modifier = HashMap::from([
            ("id".into(), Value::String(modifier_id)),
            ("type".into(), Value::String(format!("minecraft:{attribute}"))),
            ("amount".into(), Value::Double(amount)),
            ("operation".into(), Value::String("add_value".into())),
            ("slot".into(), Value::String(slot.into())),
        ]);
        decorate(attribute, amount, &mut modifier);
        attributes.push(Value::Compound(modifier));
    }
    attributes.extend(additional_attributes);
    let mut components = HashMap::from([
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:max_damage".into(), Value::Int(durability)),
        ("minecraft:enchantable".into(), nbt!({"value": enchantability})),
        ("minecraft:equippable".into(), nbt!({"slot": slot, "equip_sound": sound, "asset_id": asset})),
    ]);
    components.insert("minecraft:damage".into(), Value::Int(0));
    components.insert("minecraft:attribute_modifiers".into(), Value::List(attributes));
    components
}
