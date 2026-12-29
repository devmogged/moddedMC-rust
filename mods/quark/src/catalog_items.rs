//! Items with shipped art and startup components shared by the gameplay modules.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
    resources,
};

use crate::module_enabled;

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::release_item_catalog::register(
        reg,
        defaults,
        resources,
        module_enabled,
        |profile, components| {
            let fastnbt::Value::Compound(fields) = components else {
                return Err(RegistrationError::InvalidDefinition);
            };
            if profile != "ancient_tome_lore" {
                return Err(RegistrationError::InvalidDefinition);
            }
            fields.insert(
                "minecraft:lore".into(),
                crate::ancient_tomes::blank_tooltip(),
            );
            Ok(())
        },
    )?;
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
    for (path, name, enabled, damage, fireproof, enchantability_donor, enchantment_additions) in [
        (
            "pickarang",
            "Pickarang",
            pickarang,
            800,
            false,
            crate::release_tool_properties::PICKARANG_ENCHANTABILITY_DONOR,
            crate::release_tool_properties::PICKARANG_ENCHANTMENT_ADDITIONS,
        ),
        (
            "flamerang",
            "Flamarang",
            pickarang && flag("enableFlamerang", true),
            1040,
            true,
            crate::release_tool_properties::FLAMERANG_ENCHANTABILITY_DONOR,
            crate::release_tool_properties::FLAMERANG_ENCHANTMENT_ADDITIONS,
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
        let enchantments = moddedmc_api::enchantments::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let enchantability = enchantments
            .item_enchantability(enchantability_donor)
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut components = fastnbt::nbt!({"minecraft:max_stack_size": 1i32});
        if let fastnbt::Value::Compound(fields) = &mut components {
            if enchantability > 0 {
                fields.insert(
                    "minecraft:enchantable".to_owned(),
                    fastnbt::nbt!({"value": enchantability}),
                );
            }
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
        for addition in enchantment_additions {
            enchantments.add_enchantment_support(reg, addition, &id, true)?;
        }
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
    let color_runes = module_enabled("color-runes.json");
    if color_runes {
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
    for (recipe, enabled) in rune_duplication_recipes(color_runes, crate::corundum::enabled()) {
        if !enabled {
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

// The released recipes share the color-rune module flag and select the
// corundum or amethyst route using the corundum module flag, not its
// separate cave_corundum_runes option.
fn rune_duplication_recipes(color_runes: bool, corundum: bool) -> [(&'static str, bool); 2] {
    [
        ("rune_duplication", color_runes && corundum),
        ("rune_duplication_no_corundum", color_runes && !corundum),
    ]
}

#[cfg(test)]
mod rune_duplication_tests {
    use super::rune_duplication_recipes;
    use serde_json::{Value, json};

    #[test]
    fn only_the_enabled_release_route_is_retained() {
        for (runes, corundum, expected) in [
            (true, true, [true, false]),
            (true, false, [false, true]),
            (false, true, [false, false]),
            (false, false, [false, false]),
        ] {
            assert_eq!(
                rune_duplication_recipes(runes, corundum),
                [
                    ("rune_duplication", expected[0]),
                    ("rune_duplication_no_corundum", expected[1]),
                ]
            );
        }
    }

    #[test]
    fn duplication_resources_keep_paired_release_conditions_and_inputs() {
        let catalog = [
            (
                "rune_duplication",
                include_str!("../resources/data/quark/recipe/tools/crafting/rune_duplication.json"),
                include_str!(
                    "../resources/data/quark/advancement/recipes/tools/tools/crafting/rune_duplication.json"
                ),
                json!({"type": "zeta:flag", "flag": "corundum"}),
                json!({"tag": "quark:corundum"}),
            ),
            (
                "rune_duplication_no_corundum",
                include_str!(
                    "../resources/data/quark/recipe/tools/crafting/rune_duplication_no_corundum.json"
                ),
                include_str!(
                    "../resources/data/quark/advancement/recipes/tools/tools/crafting/rune_duplication_no_corundum.json"
                ),
                json!({"type": "neoforge:not", "value": {"type": "zeta:flag", "flag": "corundum"}}),
                json!({"item": "minecraft:amethyst_block"}),
            ),
        ];
        for (name, recipe, advancement, condition, input) in catalog {
            let recipe: Value = serde_json::from_str(recipe).unwrap();
            let advancement: Value = serde_json::from_str(advancement).unwrap();
            let id = format!("quark:tools/crafting/{name}");
            let conditions = json!([
                {"type": "zeta:flag", "flag": "color_runes"},
                condition
            ]);
            assert_eq!(recipe["neoforge:conditions"], conditions);
            assert_eq!(advancement["neoforge:conditions"], conditions);
            assert_eq!(recipe["type"], "minecraft:crafting_shaped");
            assert_eq!(recipe["category"], "equipment");
            assert_eq!(recipe["pattern"], json!(["#S#", "#C#", "###"]));
            assert_eq!(recipe["key"]["#"], input);
            assert_eq!(recipe["key"]["S"], json!({"tag": "c:cobblestones"}));
            assert_eq!(
                recipe["key"]["C"],
                json!({"item": "quark:smithing_template_rune"})
            );
            assert_eq!(
                recipe["result"],
                json!({"id": "quark:smithing_template_rune", "count": 2})
            );
            assert_eq!(advancement["parent"], "minecraft:recipes/root");
            assert_eq!(
                advancement["criteria"],
                json!({
                    "has_the_recipe": {
                        "conditions": {"recipe": id},
                        "trigger": "minecraft:recipe_unlocked"
                    },
                    "test": {"trigger": "minecraft:tick"}
                })
            );
            assert_eq!(
                advancement["requirements"],
                json!([["has_the_recipe", "test"]])
            );
            assert_eq!(advancement["rewards"], json!({"recipes": [id]}));
        }
    }
}
