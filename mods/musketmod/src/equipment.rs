//! MIT Musket Mod 1.5.4 firearm data components.
//!
//! The source defines a 14-point enchantability on every gun, one-shot
//! durability from its item registry, and vanilla base-attribute overrides on
//! the bayonet model. Use custom defaults so the stock-client attribute HUD,
//! survival melee and save/load all agree with source behavior.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults},
};

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn modifier(attribute: &str, amount: f64) -> Value {
    compound([
        ("type", Value::String(format!("minecraft:{attribute}"))),
        ("id", Value::String(format!("minecraft:base_{attribute}"))),
        ("amount", Value::Double(amount)),
        ("operation", Value::String("add_value".into())),
        ("slot", Value::String("mainhand".into())),
    ])
}

fn gun_components(durability: u16, bayonet: bool, scoped: bool) -> Value {
    // GunItem.hurtEnemy and mineBlock both charge hitDurabilityDamage:
    // one for ordinary guns, two for the scoped musket. All five are
    // ordinary items for mining speed, including the bayonet.
    let hit_wear = if scoped { 2 } else { 1 };
    let config = crate::config::get();
    let mut components = HashMap::from([
        (
            "minecraft:custom_data".to_string(),
            compound([
                (
                    "musketmod:loading_stages",
                    Value::Int(i32::from(config.loading_stages)),
                ),
                (
                    "musketmod:loading_stage_duration",
                    Value::Float(config.loading_stage_duration),
                ),
                (
                    "musketmod:quick_charge_reduction",
                    Value::Float(config.reduction_per_quick_charge_level),
                ),
                (
                    "musketmod:scope_zoom",
                    Value::Float(config.scope_zoom as f32),
                ),
            ]),
        ),
        (
            "minecraft:max_damage".to_string(),
            Value::Int(i32::from(durability)),
        ),
        (
            "minecraft:enchantable".to_string(),
            compound([("value", Value::Int(14))]),
        ),
        (
            "minecraft:weapon".to_string(),
            compound([("item_damage_per_attack", Value::Int(hit_wear))]),
        ),
        (
            "minecraft:tool".to_string(),
            compound([
                ("rules", Value::List(vec![])),
                ("default_mining_speed", Value::Float(1.0)),
                ("damage_per_block", Value::Int(hit_wear)),
                ("can_destroy_blocks_in_creative", Value::Byte(1)),
            ]),
        ),
    ]);
    if bayonet {
        // Source Items.java registers the bayonet with durability and attributes
        // only; do not inherit the iron sword carrier's material repairs.
        components.insert(
            "minecraft:repairable".into(),
            compound([("items", Value::List(vec![]))]),
        );
        // Java's ItemAttributeModifiers uses total damage 5 and speed 2.
        // Minecraft's base player damage/speed are 1 and 4, respectively.
        components.insert(
            "minecraft:attribute_modifiers".into(),
            Value::List(vec![
                modifier("attack_damage", f64::from(config.bayonet_damage) - 1.0),
                modifier("attack_speed", config.bayonet_speed - 4.0),
            ]),
        );
    }
    Value::Compound(components)
}

pub(crate) fn register_gun(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    id: &str,
    name: &str,
    durability: u16,
    bayonet: bool,
) -> Result<(), RegistrationError> {
    let (carrier, model) = if bayonet {
        ("minecraft:iron_sword", "minecraft:item/iron_sword")
    } else {
        ("minecraft:crossbow", "minecraft:item/crossbow")
    };
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(carrier.into())),
        (
            "components",
            gun_components(durability, bayonet, id == "musketmod:musket_with_scope"),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id,
            display_name: name,
            carrier,
            model,
        },
        &bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_firearms_have_real_durability_and_source_enchantability() {
        for durability in [150, 200, 250] {
            let Value::Compound(value) = gun_components(durability, false, false) else {
                panic!("components")
            };
            assert_eq!(
                value["minecraft:max_damage"],
                Value::Int(i32::from(durability))
            );
            assert_eq!(
                value["minecraft:enchantable"],
                compound([("value", Value::Int(14))])
            );
            assert!(!value.contains_key("minecraft:attribute_modifiers"));
        }
    }

    #[test]
    fn bayonet_has_source_damage_and_recovery_speed() {
        let Value::Compound(value) = gun_components(250, true, false) else {
            panic!("components")
        };
        assert_eq!(
            value["minecraft:attribute_modifiers"],
            Value::List(vec![
                modifier("attack_damage", 4.0),
                modifier("attack_speed", -2.0),
            ])
        );
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:iron_sword".into())),
            ("components", Value::Compound(value)),
        ]))
        .expect("valid stack NBT");
        let saved: Value = fastnbt::from_bytes(&bytes).expect("roundtrip");
        assert!(matches!(saved, Value::Compound(_)));
    }

    #[test]
    fn bayonet_does_not_inherit_iron_sword_material_repairs() {
        let Value::Compound(value) = gun_components(250, true, false) else {
            panic!("components")
        };
        assert_eq!(
            value["minecraft:repairable"],
            compound([("items", Value::List(vec![]))])
        );
        let Value::Compound(ordinary) = gun_components(250, false, false) else {
            panic!("components")
        };
        assert!(!ordinary.contains_key("minecraft:repairable"));
    }

    #[test]
    fn source_melee_and_mining_wear_including_scoped_exception() {
        for (bayonet, scoped, wear) in [(false, false, 1), (true, false, 1), (false, true, 2)] {
            let Value::Compound(value) = gun_components(250, bayonet, scoped) else {
                panic!("components")
            };
            assert_eq!(
                value["minecraft:weapon"],
                compound([("item_damage_per_attack", Value::Int(wear))])
            );
            assert_eq!(
                value["minecraft:tool"],
                compound([
                    ("rules", Value::List(vec![])),
                    ("default_mining_speed", Value::Float(1.0)),
                    ("damage_per_block", Value::Int(wear)),
                    ("can_destroy_blocks_in_creative", Value::Byte(1)),
                ])
            );
        }
    }
}
