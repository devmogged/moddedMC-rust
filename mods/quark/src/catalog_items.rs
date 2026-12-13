//! Items with shipped art and startup components shared by the gameplay modules.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
    resources,
};

use crate::module_enabled;

const INGREDIENTS: &[(&str, &str, &str, i32, Option<&str>)] = &[
    (
        "dragon_scale",
        "Dragon Scale",
        "dragon-scales.json",
        64,
        None,
    ),
    (
        "diamond_heart",
        "Heart of Diamond",
        "stonelings.json",
        64,
        Some("uncommon"),
    ),
    (
        "ancient_tome",
        "Ancient Tome",
        "ancient-tomes.json",
        1,
        Some("uncommon"),
    ),
    ("seed_pouch", "Seed Pouch", "seed-pouch.json", 1, None),
    ("crab_bucket", "Bucket of Crab", "crabs.json", 1, None),
    (
        "slime_in_a_bucket",
        "Bucket of Slime",
        "slime-in-a-bucket.json",
        1,
        None,
    ),
    ("soul_bead", "Soul Bead", "wraiths.json", 64, None),
    ("torch_arrow", "Torch Arrow", "torch-arrows.json", 64, None),
    (
        "glass_item_frame",
        "Glass Item Frame",
        "glass-item-frame.json",
        64,
        None,
    ),
    (
        "glowing_glass_item_frame",
        "Glow Glass Item Frame",
        "glass-item-frame.json",
        64,
        None,
    ),
    (
        "pathfinders_quill",
        "Pathfinder's Quill",
        "pathfinder-maps.json",
        1,
        None,
    ),
    (
        "bottled_cloud",
        "Cloud in a Bottle",
        "bottled-cloud.json",
        64,
        None,
    ),
    (
        "egg_parrot_blue",
        "Blue Parrot Egg",
        "parrot-eggs.json",
        16,
        None,
    ),
    (
        "egg_parrot_gray",
        "Gray Parrot Egg",
        "parrot-eggs.json",
        16,
        None,
    ),
    (
        "egg_parrot_green",
        "Green Parrot Egg",
        "parrot-eggs.json",
        16,
        None,
    ),
    (
        "egg_parrot_red_blue",
        "Red Parrot Egg",
        "parrot-eggs.json",
        16,
        None,
    ),
    (
        "egg_parrot_yellow_blue",
        "Cyan Parrot Egg",
        "parrot-eggs.json",
        16,
        None,
    ),
];

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(path, display_name, module, stack_limit, rarity) in INGREDIENTS {
        let id = format!("quark:{path}");
        if !module_enabled(module) {
            resources.disable_pack_item(reg, &id)?;
            continue;
        }
        // The stock client checks for arrow ammunition before starting a draw.
        let carrier = match path {
            "torch_arrow" => "minecraft:arrow",
            _ => "minecraft:paper",
        };
        let mut components = fastnbt::nbt!({"minecraft:max_stack_size": stack_limit});
        if let fastnbt::Value::Compound(fields) = &mut components
            && let Some(rarity) = rarity
        {
            fields.insert(
                "minecraft:rarity".to_owned(),
                fastnbt::Value::String(rarity.to_owned()),
            );
        }
        if matches!(path, "diamond_heart" | "ancient_tome")
            && let fastnbt::Value::Compound(fields) = &mut components
        {
            fields.insert(
                "minecraft:enchantment_glint_override".into(),
                fastnbt::Value::Byte(1),
            );
            if path == "ancient_tome" {
                fields.insert(
                    "minecraft:lore".into(),
                    crate::ancient_tomes::blank_tooltip(),
                );
            }
        }
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": carrier,
            "components": components
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &id,
                display_name,
                carrier,
                model: &format!("quark:item/{path}"),
            },
            &stack,
        )?;
    }
    tools_and_boats(reg, resources)?;

    if module_enabled("ancient-wood.json") {
        let item = Item {
            id: "quark:ancient_fruit",
            display_name: "Enchanted Fruit",
            carrier: "minecraft:apple",
            model: "quark:item/ancient_fruit",
        };
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": item.carrier,
            "components": { "minecraft:food": {
                "nutrition": 4,
                "saturation": 2.4f32,
                "can_always_eat": true
            }}
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(reg, &item, &stack)?;
        items::require_compostability()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(reg, item.id, 0.65)?;
    } else {
        resources.disable_pack_item(reg, "quark:ancient_fruit")?;
    }

    if crate::trowel::enabled() {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        items.add_item(
            reg,
            &Item {
                id: "quark:trowel",
                display_name: "Trowel",
                carrier: "minecraft:paper",
                model: "quark:item/trowel",
            },
        )?;
        items.item_durability(reg, "quark:trowel", 255)?;
    } else {
        resources.disable_pack_item(reg, "quark:trowel")?;
    }
    Ok(())
}

fn tools_and_boats(
    reg: &mut Registry<'_>,
    resources: resources::Resources,
) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let pickarang = module_enabled("pickarang.json");
    let settings = std::fs::read_to_string(moddedmc_api::data_dir().join("pickarang.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let flag = |key: &str, default| {
        settings
            .as_ref()
            .and_then(|config| config.get(key)?.as_bool())
            .unwrap_or(default)
    };
    for (path, name, enabled, damage, fireproof) in [
        ("pickarang", "Pickarang", pickarang, 800, false),
        (
            "flamerang",
            "Flamarang",
            pickarang && flag("enableFlamerang", true),
            1040,
            true,
        ),
    ] {
        let id = format!("quark:{path}");
        if !enabled {
            resources.disable_pack_item(reg, &id)?;
            continue;
        }
        let durability = settings
            .as_ref()
            .and_then(|config| config.get(path)?.get("durability")?.as_i64())
            .and_then(|value| i32::try_from(value).ok())
            .filter(|&value| value >= 0)
            .unwrap_or(damage);
        let mut components = fastnbt::nbt!({"minecraft:max_stack_size": 1i32});
        if let fastnbt::Value::Compound(fields) = &mut components {
            if fireproof {
                fields.insert(
                    "minecraft:damage_resistant".to_owned(),
                    fastnbt::nbt!({"types":"#minecraft:is_fire"}),
                );
            }
            if durability > 0 {
                fields.insert(
                    "minecraft:max_damage".to_owned(),
                    fastnbt::Value::Int(durability),
                );
                fields.insert("minecraft:damage".to_owned(), fastnbt::Value::Int(0));
            }
        }
        let stack = fastnbt::to_bytes(
            &fastnbt::nbt!({ "id": "minecraft:paper", "components": components }),
        )
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &id,
                display_name: name,
                carrier: "minecraft:paper",
                model: &format!("quark:item/{path}"),
            },
            &stack,
        )?;
    }
    let heart_recipe = module_enabled("stonelings.json") && !flag("neverUseHeartOfDiamond", false);
    for (recipe, enabled) in [
        ("pickarang_heart", heart_recipe),
        ("pickarang_no_heart", !heart_recipe),
    ] {
        if !pickarang || !enabled {
            resources.disable_pack_resource(
                reg,
                &format!("quark:recipe/tools/crafting/{recipe}.json"),
            )?;
            resources.disable_pack_resource(
                reg,
                &format!("quark:advancement/recipes/tools/tools/crafting/{recipe}.json"),
            )?;
        }
    }
    if module_enabled("forgotten.json") {
        let bonus = |attribute: &str, amount: f64| {
            fastnbt::nbt!({
                "id": format!("quark:forgotten_hat_{attribute}"),
                "type": format!("minecraft:{attribute}"),
                "operation": "add_value",
                "slot": "head",
                "amount": amount
            })
        };
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:leather_helmet",
            "components": {
                "minecraft:max_damage": 1i32, "minecraft:rarity": "uncommon",
                "minecraft:unbreakable": {}, "!minecraft:enchantable": {},
                "minecraft:attribute_modifiers": [
                    bonus("luck", 1.0), bonus("entity_interaction_range", 2.0),
                    bonus("block_interaction_range", 2.0)
                ]
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        items::require_defaults_with_removals()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: "quark:forgotten_hat",
                    display_name: "Forgotten Hat",
                    carrier: "minecraft:leather_helmet",
                    model: "quark:item/forgotten_hat",
                },
                &stack,
            )?;
    } else {
        resources.disable_pack_item(reg, "quark:forgotten_hat")?;
    }
    if module_enabled("color-runes.json") {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "components": {"minecraft:enchantment_glint_override": true}
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: "quark:smithing_template_rune",
                display_name: "Smithing Template",
                carrier: "minecraft:paper",
                model: "quark:item/smithing_template_rune",
            },
            &stack,
        )?;
    } else {
        resources.disable_pack_item(reg, "quark:smithing_template_rune")?;
    }
    if module_enabled("slime-in-a-bucket.json") {
        items.crafting_remainder(reg, "quark:slime_in_a_bucket", "minecraft:bucket")?;
    }

    for (wood, name, module) in [
        ("ancient", "Ashen", "ancient-wood.json"),
        ("azalea", "Azalea", "azalea-wood.json"),
        ("blossom", "Trumpet", "blossom-trees.json"),
    ] {
        for (suffix, label, carrier) in [
            ("boat", "Boat", "minecraft:oak_boat"),
            ("chest_boat", "Boat with Chest", "minecraft:oak_chest_boat"),
        ] {
            let path = format!("{wood}_{suffix}");
            let id = format!("quark:{path}");
            if module_enabled(module) {
                items.add_item(
                    reg,
                    &Item {
                        id: &id,
                        display_name: &format!("{name} {label}"),
                        carrier,
                        model: &format!("quark:item/{path}"),
                    },
                )?;
            } else {
                resources.disable_pack_item(reg, &id)?;
            }
        }
    }
    Ok(())
}
