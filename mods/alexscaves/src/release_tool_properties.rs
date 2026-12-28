// Generated from original registered item properties by scripts/port_factories.py --tools.

use moddedmc_api::items::ArmorDefaults;

pub(crate) const MAGIC_CONCH: u16 = 5;
pub(crate) const ORTHOLANCE: u16 = 340;
pub(crate) const PRIMITIVE_CLUB: u16 = 120;
pub(crate) const SEA_STAFF: u16 = 850;
pub(crate) const SUGAR_STAFF: u16 = 100;

/// Items whose original registered factory opts its own settings into fire resistance.
pub(crate) const FIRE_RESISTANT: &[&str] = &[
    "alexscaves:extinction_spear",
    "alexscaves:ominous_catalyst",
    "alexscaves:tectonic_shard",
];

pub(crate) const CANDY_CANE_HOOK_ENCHANTABILITY: i32 = 1;
pub(crate) const DREADBOW_ENCHANTABILITY: i32 = 1;
pub(crate) const EXTINCTION_SPEAR_ENCHANTABILITY: i32 = 1;
pub(crate) const GALENA_GAUNTLET_ENCHANTABILITY: i32 = 1;
pub(crate) const MAGIC_CONCH_ENCHANTABILITY: i32 = 1;
pub(crate) const PRIMITIVE_CLUB_ENCHANTABILITY: i32 = 1;
pub(crate) const RAYGUN_ENCHANTABILITY: i32 = 1;
pub(crate) const RESISTOR_SHIELD_ENCHANTABILITY: i32 = 1;
pub(crate) const SEA_STAFF_ENCHANTABILITY: i32 = 1;
pub(crate) const SUGAR_STAFF_ENCHANTABILITY: i32 = 1;
pub(crate) const TOTEM_OF_POSSESSION_ENCHANTABILITY: i32 = 1;

pub(crate) const DARKNESS_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [4, 5, 1, 1],
    durability: Some([195, 225, 240, 165]),
    enchantability: 40,
    toughness: 0.5,
    knockback: 0.0,
};

pub(crate) const DIVING_SUIT_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [2, 6, 5, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const GINGERBREAD_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [2, 4, 5, 2],
    durability: Some([130, 150, 160, 110]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const HAZMAT_SUIT_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [2, 4, 5, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.5,
    knockback: 0.0,
};

pub(crate) const PRIMORDIAL_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [3, 4, 3, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const RAINBOUNCE_PROFILE: ArmorDefaults = ArmorDefaults {
    defense: [2, 2, 1, 2],
    durability: Some([78, 90, 96, 66]),
    enchantability: 40,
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
        let modifier_id = format!("{logical_id}/{attribute}");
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
