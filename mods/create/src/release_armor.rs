use serde::Deserialize;
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, Item, ItemDefaults},
};

static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();

struct Armor {
    path: &'static str,
    name: &'static str,
    slot: &'static str,
    durability: i32,
    material: Material,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Material {
    Cardboard,
    Copper,
    Netherite,
}

const ARMOR: [Armor; 8] = [
    Armor {
        path: "cardboard_helmet",
        name: "Cardboard Helmet",
        slot: "head",
        durability: 11 * 4,
        material: Material::Cardboard,
    },
    Armor {
        path: "cardboard_chestplate",
        name: "Cardboard Chestplate",
        slot: "chest",
        durability: 16 * 4,
        material: Material::Cardboard,
    },
    Armor {
        path: "cardboard_leggings",
        name: "Cardboard Leggings",
        slot: "legs",
        durability: 15 * 4,
        material: Material::Cardboard,
    },
    Armor {
        path: "cardboard_boots",
        name: "Cardboard Boots",
        slot: "feet",
        durability: 13 * 4,
        material: Material::Cardboard,
    },
    Armor {
        path: "copper_diving_helmet",
        name: "Copper Diving Helmet",
        slot: "head",
        durability: 11 * 7,
        material: Material::Copper,
    },
    Armor {
        path: "copper_diving_boots",
        name: "Copper Diving Boots",
        slot: "feet",
        durability: 13 * 7,
        material: Material::Copper,
    },
    Armor {
        path: "netherite_diving_helmet",
        name: "Netherite Diving Helmet",
        slot: "head",
        durability: 11 * 37,
        material: Material::Netherite,
    },
    Armor {
        path: "netherite_diving_boots",
        name: "Netherite Diving Boots",
        slot: "feet",
        durability: 13 * 37,
        material: Material::Netherite,
    },
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DEFAULTS.set(items::require_defaults()?);
    Ok(())
}

fn armor_base_components(
    armor: &Armor,
    id: &str,
    asset: &str,
    sound: &str,
    profile: Option<items::ArmorDefaults>,
) -> Result<HashMap<String, Value>, RegistrationError> {
    let slot = match armor.slot {
        "feet" => items::ArmorSlot::Feet,
        "legs" => items::ArmorSlot::Legs,
        "chest" => items::ArmorSlot::Chest,
        "head" => items::ArmorSlot::Head,
        _ => return Err(RegistrationError::InvalidDefinition),
    };
    let (defense, toughness, knockback, enchantable) =
        profile.map_or((3.0, 3.0, 0.1, 15), |facts| {
            let facts = facts.at(slot);
            (
                f64::from(facts.defense),
                f64::from(facts.toughness),
                f64::from(facts.knockback),
                facts.enchantability,
            )
        });
    Ok(crate::release_tool_properties::native_armor_components(
        [id, armor.slot, sound, asset],
        [defense, toughness, knockback],
        [armor.durability, enchantable],
        Vec::new(),
        |_, _, _| {},
    ))
}

fn armor_finish_components(
    mut components: HashMap<String, Value>,
    id: &str,
    repair: &str,
    netherite: bool,
    deferred: bool,
) -> HashMap<String, Value> {
    if !deferred {
        components.insert("minecraft:repairable".into(), nbt!({"items": repair}));
    }
    if netherite {
        components.insert(
            "minecraft:damage_resistant".into(),
            nbt!({"types": "#minecraft:is_fire"}),
        );
    }
    if let Some((key, value)) = crate::release_item_maps::item_fuel_component(id) {
        components.insert(key.into(), value);
    }
    components
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let anvil = moddedmc_api::anvil::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for armor in ARMOR {
        let id = format!("create:{}", armor.path);
        let netherite = armor.material == Material::Netherite;
        let (asset, sound, repair, profile) = match armor.material {
            Material::Cardboard => (
                "create:cardboard",
                "minecraft:item.armor.equip_leather",
                crate::release_repair::CARDBOARD,
                Some(crate::release_tool_properties::CARDBOARD_ARMOR_PROFILE),
            ),
            Material::Copper => (
                "create:copper_diving",
                "create:copper_armor_equip",
                crate::release_repair::COPPER,
                Some(crate::release_tool_properties::COPPER_ARMOR_PROFILE),
            ),
            Material::Netherite => (
                "create:netherite_diving",
                "minecraft:item.armor.equip_netherite",
                "minecraft:netherite_ingot",
                None, // The released netherite variants use the vanilla material.
            ),
        };
        let components = armor_base_components(&armor, &id, asset, sound, profile)?;
        let deferred = anvil.defer_mod_material(registry, &id, repair)?;
        let components = armor_finish_components(components, &id, repair, netherite, deferred);
        let carrier = "minecraft:paper";
        let stack = fastnbt::to_bytes(&nbt!({"id": carrier, "components": components}))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &id,
                display_name: armor.name,
                carrier,
                model: &format!("create:item/{}", armor.path),
            },
            &stack,
        )?;
    }
    Ok(())
}

/// A matching protective armor piece, not an arbitrary fire-resistant item in a slot.
pub(crate) fn protective_fire_armor(bytes: &[u8], expected_slot: &str) -> bool {
    #[derive(Deserialize)]
    struct Component<T> {
        value: T,
    }
    #[derive(Deserialize)]
    struct Equippable {
        slot: String,
    }
    #[derive(Deserialize)]
    struct Attribute {
        #[serde(rename = "type")]
        kind: String,
    }
    if !fire_resistant(bytes) {
        return false;
    }
    let Some(stacks) = crate::STACKS.get() else {
        return false;
    };
    let matches_slot = stacks
        .component(bytes, "minecraft:equippable")
        .and_then(|raw| fastnbt::from_bytes::<Component<Equippable>>(&raw).ok())
        .is_some_and(|item| item.value.slot == expected_slot);
    matches_slot
        && stacks
            .component(bytes, "minecraft:attribute_modifiers")
            .and_then(|raw| fastnbt::from_bytes::<Component<Vec<Attribute>>>(&raw).ok())
            .is_some_and(|item| item.value.iter().any(|attr| attr.kind == "minecraft:armor"))
}

/// Native fire-resistant component shared by armor, air sources and fan processing.
pub(crate) fn fire_resistant(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Resistance {
        value: DamageTypes,
    }
    #[derive(Deserialize)]
    struct DamageTypes {
        types: Value,
    }
    let Some(types) = crate::STACKS
        .get()
        .and_then(|stacks| stacks.component(bytes, "minecraft:damage_resistant"))
        .and_then(|bytes| fastnbt::from_bytes::<Resistance>(&bytes).ok())
        .map(|resistance| resistance.value.types)
    else {
        return false;
    };
    let Some(tags) = crate::TAGS.get() else {
        return false;
    };
    let is_fire = |id: &str| tags.contains("damage_type", "minecraft:is_fire", id);
    match types {
        Value::String(tag) if tag == "#minecraft:is_fire" => true,
        Value::String(tag) if tag.starts_with('#') => tags
            .values("damage_type", &tag)
            .is_some_and(|ids| ids.iter().any(|id| is_fire(id))),
        Value::String(id) => is_fire(&id),
        Value::List(ids) => ids
            .iter()
            .any(|id| matches!(id, Value::String(id) if is_fire(id))),
        _ => false,
    }
}

#[cfg(test)]
mod native_armor_tests {
    use super::*;

    fn previous_base(
        armor: &Armor,
        id: &str,
        asset: &str,
        sound: &str,
        profile: Option<items::ArmorDefaults>,
    ) -> Result<HashMap<String, Value>, RegistrationError> {
        let modifier = |attribute: &str, amount: f64| {
            nbt!({
                "id": &id,
                "type": attribute,
                "amount": amount,
                "operation": "add_value",
                "slot": armor.slot,
            })
        };
        let slot = match armor.slot {
            "feet" => items::ArmorSlot::Feet,
            "legs" => items::ArmorSlot::Legs,
            "chest" => items::ArmorSlot::Chest,
            "head" => items::ArmorSlot::Head,
            _ => return Err(RegistrationError::InvalidDefinition),
        };
        let (defense, toughness, knockback, enchantable) =
            profile.map_or((3.0, 3.0, 0.1, 15), |facts| {
                let facts = facts.at(slot);
                (
                    f64::from(facts.defense),
                    f64::from(facts.toughness),
                    f64::from(facts.knockback),
                    facts.enchantability,
                )
            });
        let mut attributes = vec![modifier("minecraft:armor", defense)];
        for (name, value) in [
            ("minecraft:armor_toughness", toughness),
            ("minecraft:knockback_resistance", knockback),
        ] {
            if value != 0.0 {
                attributes.push(modifier(name, value));
            }
        }
        let components = HashMap::from([
            ("minecraft:max_stack_size", Value::Int(1)),
            ("minecraft:max_damage", Value::Int(armor.durability)),
            ("minecraft:damage", Value::Int(0)),
            ("minecraft:enchantable", nbt!({"value": enchantable})),
            ("minecraft:attribute_modifiers", Value::List(attributes)),
            (
                "minecraft:equippable",
                nbt!({"slot": armor.slot, "equip_sound": sound, "asset_id": asset}),
            ),
        ]);
        Ok(components
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect())
    }

    #[test]
    fn generated_native_armor_components_preserve_create_registered_and_vanilla_defaults() {
        for armor in ARMOR {
            let id = format!("create:{}", armor.path);
            let (asset, sound, repair, profile) = match armor.material {
                Material::Cardboard => (
                    "create:cardboard",
                    "minecraft:item.armor.equip_leather",
                    crate::release_repair::CARDBOARD,
                    Some(crate::release_tool_properties::CARDBOARD_ARMOR_PROFILE),
                ),
                Material::Copper => (
                    "create:copper_diving",
                    "create:copper_armor_equip",
                    crate::release_repair::COPPER,
                    Some(crate::release_tool_properties::COPPER_ARMOR_PROFILE),
                ),
                Material::Netherite => (
                    "create:netherite_diving",
                    "minecraft:item.armor.equip_netherite",
                    "minecraft:netherite_ingot",
                    None, // The released netherite variants use the vanilla material.
                ),
            };
            let netherite = armor.material == Material::Netherite;
            for deferred in [false, true] {
                let actual = armor_base_components(&armor, &id, asset, sound, profile).unwrap();
                let actual = armor_finish_components(actual, &id, repair, netherite, deferred);
                let mut previous = previous_base(&armor, &id, asset, sound, profile).unwrap();
                if !deferred {
                    previous.insert("minecraft:repairable".into(), nbt!({"items": repair}));
                }
                if netherite {
                    previous.insert(
                        "minecraft:damage_resistant".into(),
                        nbt!({"types": "#minecraft:is_fire"}),
                    );
                }
                if let Some((key, value)) = crate::release_item_maps::item_fuel_component(&id) {
                    previous.insert(key.into(), value);
                }
                let actual =
                    fastnbt::to_bytes(&nbt!({"id": "minecraft:paper", "components": actual}))
                        .unwrap();
                let previous =
                    fastnbt::to_bytes(&nbt!({"id": "minecraft:paper", "components": previous}))
                        .unwrap();
                assert_eq!(
                    fastnbt::from_bytes::<Value>(&actual).unwrap(),
                    fastnbt::from_bytes::<Value>(&previous).unwrap(),
                    "{id}, deferred={deferred}",
                );
            }
        }
    }
}
