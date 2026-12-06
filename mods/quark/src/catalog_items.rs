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
        let mut components = fastnbt::nbt!({"minecraft:max_stack_size": stack_limit});
        if let fastnbt::Value::Compound(fields) = &mut components
            && let Some(rarity) = rarity
        {
            fields.insert(
                "minecraft:rarity".to_owned(),
                fastnbt::Value::String(rarity.to_owned()),
            );
        }
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "components": components
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &id,
                display_name,
                carrier: "minecraft:paper",
                model: &format!("quark:item/{path}"),
            },
            &stack,
        )?;
    }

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

    if module_enabled("trowel.json") {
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
