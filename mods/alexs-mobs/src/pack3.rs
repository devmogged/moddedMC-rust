//! Source attributes and standalone items for the third species pack.
use moddedmc_api::{RegistrationError, Registry, items::{self, Item}, mobs::{self, Mob}};
use fastnbt::Value;
use std::collections::HashMap;

pub const SPECIES: &[(&str, &str, &str, &[( &str, f64)])] = &[
    ("alexsmobs:elephant", "Elephant", "minecraft:cow", &[
        ("minecraft:max_health", 85.), ("minecraft:follow_range", 32.),
        ("minecraft:knockback_resistance", 0.9_f32 as f64), ("minecraft:attack_damage", 10.), ("minecraft:movement_speed", 0.35_f32 as f64)]),
    ("alexsmobs:gorilla", "Gorilla", "minecraft:polar_bear", &[
        ("minecraft:max_health", 30.), ("minecraft:follow_range", 32.),
        ("minecraft:armor", 0.), ("minecraft:attack_damage", 7.), ("minecraft:knockback_resistance", 0.5), ("minecraft:movement_speed", 0.25)]),
    ("alexsmobs:kangaroo", "Kangaroo", "minecraft:horse", &[
        ("minecraft:max_health", 22.), ("minecraft:follow_range", 32.),
        ("minecraft:movement_speed", 0.5), ("minecraft:attack_damage", 4.)]),
    ("alexsmobs:emu", "Emu", "minecraft:chicken", &[
        ("minecraft:max_health", 20.), ("minecraft:movement_speed", 0.35_f32 as f64), ("minecraft:attack_damage", 3.)]),
    ("alexsmobs:capuchin_monkey", "Capuchin Monkey", "minecraft:wolf", &[
        ("minecraft:max_health", 10.), ("minecraft:attack_damage", 2.), ("minecraft:movement_speed", 0.4_f32 as f64)]),
];

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn string(s: &str) -> Value { Value::String(s.to_owned()) }

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: carrier models and native goals are temporary; exact geometry,
    // movement, and selective native goal replacement need the shared host work.
    for &(id, _, carrier, attributes) in SPECIES {
        mobs.add_mob(reg, &Mob { id, carrier, attributes })?;
    }
    let defaults = items::require_defaults().map_err(missing)?;
    for (id, name, model, nutrition, modifier, max_stack, bowl) in [
        ("banana", "Banana", "apple", 4, 0.3_f32, 64, false),
        ("sopa_de_macaco", "Sopa de Macaco", "mushroom_stew", 5, 0.4, 1, true),
        ("boiled_emu_egg", "Boiled Emu Egg", "egg", 4, 1., 64, false),
        ("kangaroo_meat", "Raw Kangaroo Meat", "beef", 4, 0.6, 64, false),
        ("cooked_kangaroo_meat", "Cooked Kangaroo Meat", "cooked_beef", 8, 0.85, 64, false),
        ("kangaroo_burger", "Kangaroo Burger", "cooked_beef", 12, 1., 64, false),
    ] {
        let carrier = if bowl { "minecraft:mushroom_stew" } else { "minecraft:paper" };
        let mut components = HashMap::from([
            ("minecraft:max_stack_size".to_owned(), Value::Int(max_stack)),
            ("minecraft:food".to_owned(), compound([
                ("nutrition", Value::Int(nutrition)),
                ("saturation", Value::Float(nutrition as f32 * modifier * 2.)),
            ])),
            ("minecraft:consumable".to_owned(), compound([
                ("consume_seconds", Value::Float(1.6)),
                ("animation", string("eat")),
                ("has_consume_particles", Value::Byte(1)),
            ])),
        ]);
        if bowl {
            components.insert("minecraft:use_remainder".to_owned(), compound([("id", string("minecraft:bowl")), ("count", Value::Int(1))]));
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([("id", string(carrier)), ("components", Value::Compound(components))])).map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(reg, &Item { id: &format!("alexsmobs:{id}"), display_name: name, carrier, model: &format!("minecraft:item/{model}") }, &bytes)?;
    }
    for (id, name, model, count) in [
        ("ancient_dart", "Ancient Dart", "arrow", 1),
        ("emu_egg", "Emu Egg", "egg", 8),
        ("emu_feather", "Emu Feather", "feather", 64),
        ("kangaroo_hide", "Kangaroo Hide", "leather", 64),
    ] {
        let mut components = HashMap::from([("minecraft:max_stack_size".to_owned(), Value::Int(count))]);
        if id == "ancient_dart" { components.insert("minecraft:rarity".to_owned(), string("uncommon")); }
        let bytes = fastnbt::to_bytes(&HashMap::from([("id", string("minecraft:paper")), ("components", Value::Compound(components))])).map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(reg, &Item { id: &format!("alexsmobs:{id}"), display_name: name, carrier: "minecraft:paper", model: &format!("minecraft:item/{model}") }, &bytes)?;
    }
    Ok(())
}
