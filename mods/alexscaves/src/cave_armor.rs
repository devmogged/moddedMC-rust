use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{RegistrationError, Registry, items};

use crate::static_materials::register_item;

struct Set {
    asset: &'static str,
    pieces: [Option<(&'static str, &'static str)>; 4],
    durability: i32,
    defense: [f64; 4],
    enchantability: i32,
    toughness: f64,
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
        durability: 20,
        defense: [3.0, 4.0, 3.0, 2.0],
        enchantability: 25,
        toughness: 0.0,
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
        durability: 20,
        defense: [2.0, 4.0, 5.0, 2.0],
        enchantability: 25,
        toughness: 0.5,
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
        durability: 20,
        defense: [2.0, 6.0, 5.0, 2.0],
        enchantability: 25,
        toughness: 0.0,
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
        durability: 15,
        defense: [4.0, 5.0, 1.0, 1.0],
        enchantability: 40,
        toughness: 0.5,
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
        durability: 10,
        defense: [2.0, 4.0, 5.0, 2.0],
        enchantability: 25,
        toughness: 0.0,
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
        durability: 6,
        defense: [2.0, 2.0, 1.0, 2.0],
        enchantability: 40,
        toughness: 0.0,
        sound: "minecraft:item.armor.equip_generic",
        repair: None,
    },
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for set in SETS {
        let asset = format!("alexscaves:{}", set.asset);
        for (index, piece) in set.pieces.into_iter().enumerate() {
            let Some((path, name)) = piece else {
                continue;
            };
            let slot = ["feet", "legs", "chest", "head"][index];
            let durability = [13, 15, 16, 11][index] * set.durability;
            let modifier = |attribute: &str, amount: f64, operation: &str| {
                nbt!({
                    "id": format!("alexscaves:{path}/{attribute}"),
                    "type": format!("minecraft:{attribute}"),
                    "amount": amount,
                    "operation": operation,
                    "slot": slot,
                })
            };
            let mut attributes = vec![modifier("armor", set.defense[index], "add_value")];
            if set.toughness != 0.0 {
                attributes.push(modifier("armor_toughness", set.toughness, "add_value"));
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
                    nbt!({"value": set.enchantability}),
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
            register_item(defaults, registry, path, name, Value::Compound(components))?;
        }
    }
    Ok(())
}
