use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{RegistrationError, Registry, items};

use crate::static_materials::register_item;

struct Set {
    asset: &'static str,
    pieces: [Option<(&'static str, &'static str)>; 4],
    profile: items::ArmorDefaults,
    sound: &'static str,
    repair: Option<&'static str>,
}

const SETS: [Set; 6] = [
    Set {
        asset: "primordial",
        pieces: [
            None,
            Some(("primordial_pants", "Primordial Pants")),
            Some(("primordial_tunic", "Primordial Tunic")),
            Some(("primordial_helmet", "Primordial Helmet")),
        ],
        profile: crate::release_tool_properties::PRIMORDIAL_PROFILE,
        sound: "minecraft:item.armor.equip_leather",
        repair: Some("#alexscaves:repair_primordial"),
    },
    Set {
        asset: "hazmat_suit",
        pieces: [
            Some(("hazmat_boots", "Hazmat Boots")),
            Some(("hazmat_leggings", "Hazmat Leggings")),
            Some(("hazmat_chestplate", "Hazmat Chestplate")),
            Some(("hazmat_mask", "Hazmat Mask")),
        ],
        profile: crate::release_tool_properties::HAZMAT_SUIT_PROFILE,
        sound: "minecraft:item.armor.equip_iron",
        repair: Some("#alexscaves:repair_hazmat"),
    },
    Set {
        asset: "diving_suit",
        pieces: [
            Some(("diving_boots", "Diving Boots")),
            Some(("diving_leggings", "Diving Leggings")),
            Some(("diving_chestplate", "Diving Chestplate")),
            Some(("diving_helmet", "Diving Helmet")),
        ],
        profile: crate::release_tool_properties::DIVING_SUIT_PROFILE,
        sound: "minecraft:item.armor.equip_iron",
        repair: Some("minecraft:copper_ingot"),
    },
    Set {
        asset: "darkness",
        pieces: [
            None,
            None,
            Some(("cloak_of_darkness", "Cloak of Darkness")),
            Some(("hood_of_darkness", "Hood of Darkness")),
        ],
        profile: crate::release_tool_properties::DARKNESS_PROFILE,
        sound: "minecraft:item.armor.equip_leather",
        repair: Some("#alexscaves:repair_darkness"),
    },
    Set {
        asset: "gingerbread",
        pieces: [
            Some(("gingerbread_boots", "Gingerbread Boots")),
            Some(("gingerbread_leggings", "Gingerbread Leggings")),
            Some(("gingerbread_chestplate", "Gingerbread Chestplate")),
            Some(("gingerbread_helmet", "Gingerbread Helmet")),
        ],
        profile: crate::release_tool_properties::GINGERBREAD_PROFILE,
        sound: "minecraft:item.armor.equip_leather",
        repair: Some("#alexscaves:repair_gingerbread"),
    },
    Set {
        asset: "rainbounce",
        pieces: [
            Some(("rainbounce_boots", "Rainbounce Boots")),
            None,
            None,
            None,
        ],
        profile: crate::release_tool_properties::RAINBOUNCE_PROFILE,
        sound: "minecraft:item.armor.equip_generic",
        repair: None,
    },
];

fn armor_components(
    set: &Set,
    index: usize,
    path: &str,
    name: &str,
    asset: &str,
) -> Result<HashMap<String, Value>, RegistrationError> {
    let profile = set.profile.at(items::ArmorSlot::ALL[index]);
    let slot = profile.slot.name();
    let durability = i32::from(
        profile
            .durability
            .ok_or(RegistrationError::InvalidDefinition)?,
    );
    let additional_attributes = if set.asset == "gingerbread" {
        vec![nbt!({
            "id": format!("alexscaves:{path}/movement_speed"),
            "type": "minecraft:movement_speed",
            "amount": 0.1f64,
            "operation": "add_multiplied_base",
            "slot": slot,
        })]
    } else {
        Vec::new()
    };
    let mut components = crate::release_tool_properties::native_armor_components(
        [&format!("alexscaves:{path}"), slot, set.sound, asset],
        [
            f64::from(profile.defense),
            f64::from(profile.toughness),
            f64::from(profile.knockback),
        ],
        [durability, profile.enchantability],
        additional_attributes,
        |_, _, _| {},
    );
    if let Some(repair) = set.repair {
        components.insert("minecraft:repairable".to_owned(), nbt!({"items": repair}));
    }
    if set.asset == "darkness" {
        components.insert(
            "minecraft:custom_name".to_owned(),
            nbt!({"text": name, "italic": 0i8, "color": "dark_red"}),
        );
    }
    Ok(components)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for set in SETS {
        let asset = format!("alexscaves:{}", set.asset);
        for (index, piece) in set.pieces.into_iter().enumerate() {
            let Some((path, name)) = piece else {
                continue;
            };
            let components = armor_components(&set, index, path, name, &asset)?;
            register_item(defaults, registry, path, name, Value::Compound(components))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod native_armor_tests {
    use super::*;

    fn previous_components(
        set: &Set,
        index: usize,
        path: &str,
        name: &str,
        asset: &str,
    ) -> Result<HashMap<String, Value>, RegistrationError> {
        let profile = set.profile.at(items::ArmorSlot::ALL[index]);
        let slot = profile.slot.name();
        let durability = i32::from(
            profile
                .durability
                .ok_or(RegistrationError::InvalidDefinition)?,
        );
        let modifier = |attribute: &str, amount: f64, operation: &str| {
            nbt!({
                "id": format!("alexscaves:{path}/{attribute}"),
                "type": format!("minecraft:{attribute}"),
                "amount": amount,
                "operation": operation,
                "slot": slot,
            })
        };
        let mut attributes = vec![modifier("armor", f64::from(profile.defense), "add_value")];
        for (name, value) in [
            ("armor_toughness", profile.toughness),
            ("knockback_resistance", profile.knockback),
        ] {
            if value != 0.0 {
                attributes.push(modifier(name, f64::from(value), "add_value"));
            }
        }
        if set.asset == "gingerbread" {
            attributes.push(modifier("movement_speed", 0.1, "add_multiplied_base"));
        }
        let mut components = HashMap::from([
            ("minecraft:max_stack_size".to_owned(), Value::Int(1)),
            ("minecraft:max_damage".to_owned(), Value::Int(durability)),
            ("minecraft:damage".to_owned(), Value::Int(0)),
            (
                "minecraft:enchantable".to_owned(),
                nbt!({"value": profile.enchantability}),
            ),
            (
                "minecraft:attribute_modifiers".to_owned(),
                Value::List(attributes),
            ),
            (
                "minecraft:equippable".to_owned(),
                nbt!({
                    "slot": slot,
                    "equip_sound": set.sound,
                    "asset_id": &asset,
                }),
            ),
        ]);
        if let Some(repair) = set.repair {
            components.insert("minecraft:repairable".to_owned(), nbt!({"items": repair}));
        }
        if set.asset == "darkness" {
            components.insert(
                "minecraft:custom_name".to_owned(),
                nbt!({"text": name, "italic": 0i8, "color": "dark_red"}),
            );
        }
        Ok(components)
    }

    #[test]
    fn generated_native_armor_components_preserve_caves_legacy_profiles_and_extras() {
        for set in SETS {
            let asset = format!("alexscaves:{}", set.asset);
            for (index, piece) in set.pieces.into_iter().enumerate() {
                let Some((path, name)) = piece else { continue };
                let actual = armor_components(&set, index, path, name, &asset).unwrap();
                let previous = previous_components(&set, index, path, name, &asset).unwrap();
                let actual =
                    fastnbt::to_bytes(&nbt!({"id": "minecraft:paper", "components": actual}))
                        .unwrap();
                let previous =
                    fastnbt::to_bytes(&nbt!({"id": "minecraft:paper", "components": previous}))
                        .unwrap();
                assert_eq!(
                    fastnbt::from_bytes::<Value>(&actual).unwrap(),
                    fastnbt::from_bytes::<Value>(&previous).unwrap(),
                    "{path}",
                );
            }
        }
    }
}
