//! Released roadrunner boots item defaults; terrain modifier needs a host hook.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};
use std::collections::HashMap;

const BOOTS: &str = "alexsmobs:roadrunner_boots";
const CARRIER: &str = "minecraft:iron_boots";

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn string(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn components() -> Value {
    // AMItemRegistry: durability factor 18, defense 3, enchantability 20,
    // turtle equip sound, zero toughness/knockback, feather repair ingredient.
    // AMArmorMaterial: boots have a durability multiplier of 13.
    compound([
        ("minecraft:max_damage", Value::Int(13 * 18)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(20))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("alexsmobs:roadrunner_feather"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![compound([
                ("type", string("minecraft:armor")),
                ("id", string("alexsmobs:roadrunner_boots/armor")),
                ("amount", Value::Double(3.)),
                ("operation", string("add_value")),
                ("slot", string("feet")),
            ])]),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("feet")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                // shortcut: original wearable model requires licensed assets and client support.
                ("asset_id", string("minecraft:iron")),
            ]),
        ),
    ])
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(CARRIER)),
        ("components", components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: BOOTS,
                display_name: "Roadrunner Boots",
                carrier: CARRIER,
                model: "minecraft:item/iron_boots",
            },
            &bytes,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_boots_have_slot_specific_defense_and_repair() {
        let Value::Compound(data) = components() else {
            panic!("expected components")
        };
        assert_eq!(data["minecraft:max_damage"], Value::Int(234));
        assert_eq!(
            data["minecraft:enchantable"],
            compound([("value", Value::Int(20))])
        );
        assert_eq!(
            data["minecraft:repairable"],
            compound([("items", string("alexsmobs:roadrunner_feather"))])
        );
        let Value::List(attributes) = &data["minecraft:attribute_modifiers"] else {
            panic!("expected modifiers")
        };
        let Value::Compound(armor) = &attributes[0] else {
            panic!("expected armor modifier")
        };
        assert_eq!(attributes.len(), 1);
        assert_eq!(armor["amount"], Value::Double(3.));
        assert_eq!(armor["slot"], string("feet"));
    }
}
