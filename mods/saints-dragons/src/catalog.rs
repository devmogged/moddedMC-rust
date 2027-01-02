use std::collections::HashMap;

use fastnbt::Value;

use moddedmc_api::{
    Command, Menu, MenuButton, Player, RegistrationError, Registry,
    items::{Item, ItemDefaults, Items},
};

use crate::{
    appearance::{GENDER_WAND, VARIANT_BRUSH},
    armor, blocks, consumables, crucible, discs, roster,
    taming::{BRUSH, CREATIVE_MEAL, GOLDEN_BRUSH, PLUCKER},
    venom_arrow, worldroot,
};

pub const OPEN: u64 = 3;
pub const MOOP_BUCKET: &str = "saintsdragons:bucket_of_moop";
const ITEM_ACTION: &str = "saintsdragons:item/";

// ModItems registers these for advancement displays, outside the creative tab.
const ICONS: &[(&str, &str, &str)] = &[
    ("dragon_encounter_icon", "Dragon Encounter", "dragon_head"),
    (
        "draconian_nucleus_particle_icon",
        "Draconian Nucleus",
        "ender_eye",
    ),
    ("dragon_binder_icon", "Dragon Binders", "echo_shard"),
    ("dragon_scale_icon", "Dragon Scales", "armadillo_scute"),
    ("water_splash_icon", "Water Splash", "water_bucket"),
    (
        "blood_tempest_armor_set_icon",
        "Blood Tempest Armor Set",
        "netherite_chestplate",
    ),
    (
        "dragonlord_armor_set_icon",
        "Dragonlord Armor Set",
        "netherite_helmet",
    ),
];

const GOODS: &[Item<'static>] = &[
    Item {
        id: "saintsdragons:dragon_armor_template",
        display_name: "Dragon Armor Template",
        carrier: "minecraft:paper",
        model: "minecraft:item/netherite_upgrade_smithing_template",
    },
    Item {
        id: "saintsdragons:hakuguma_scale",
        display_name: "Hakuguma Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:hakuguma_tuft",
        display_name: "Hakuguma Tuft",
        carrier: "minecraft:paper",
        model: "minecraft:item/white_wool",
    },
    Item {
        id: "saintsdragons:raevyx_armor_set",
        display_name: "Raevyx Armor Set",
        carrier: "minecraft:paper",
        model: "minecraft:item/iron_horse_armor",
    },
    Item {
        id: "saintsdragons:varasuchus_armor_set",
        display_name: "Varasuchus Armor Set",
        carrier: "minecraft:paper",
        model: "minecraft:item/iron_horse_armor",
    },
    Item {
        id: "saintsdragons:volitans_armor_set",
        display_name: "Volitans Armor Set",
        carrier: "minecraft:paper",
        model: "minecraft:item/iron_horse_armor",
    },
    Item {
        id: venom_arrow::ID,
        display_name: "Arrow of Venom",
        carrier: "minecraft:arrow",
        model: "minecraft:item/arrow",
    },
    Item {
        id: crate::barbed_pagif::BUCKET,
        display_name: "Bucket of Pagif",
        carrier: "minecraft:cod_bucket",
        model: "minecraft:item/cod_bucket",
    },
    Item {
        id: MOOP_BUCKET,
        display_name: "Bucket of Moop",
        carrier: "minecraft:cod_bucket",
        model: "minecraft:item/cod_bucket",
    },
    Item {
        id: crate::mossback::KIND,
        display_name: "Mossback",
        carrier: "minecraft:paper",
        model: "minecraft:item/pufferfish",
    },
    Item {
        id: BRUSH,
        display_name: "Dragon Brush",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/brush",
    },
    Item {
        id: GOLDEN_BRUSH,
        display_name: "Golden Dragon Brush",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/brush",
    },
    Item {
        id: PLUCKER,
        display_name: "Scale Plucker",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/shears",
    },
    Item {
        id: CREATIVE_MEAL,
        display_name: "Creative Dragon Taming Meal",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/golden_carrot",
    },
    Item {
        id: GENDER_WAND,
        display_name: "Creative Dragon Gender Wand",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/blaze_rod",
    },
    Item {
        id: VARIANT_BRUSH,
        display_name: "Creative Dragon Variant Brush",
        carrier: "minecraft:enchanted_book",
        model: "minecraft:item/brush",
    },
    Item {
        id: "saintsdragons:ignivorus_heart",
        display_name: "Ignivorus Heart",
        carrier: "minecraft:paper",
        model: "minecraft:item/magma_cream",
    },
    Item {
        id: "saintsdragons:ignivorus_tooth",
        display_name: "Ignivorus Tooth",
        carrier: "minecraft:paper",
        model: "minecraft:item/ghast_tear",
    },
    Item {
        id: "saintsdragons:ignivorus_wing_hide",
        display_name: "Ignivorus Wing Hide",
        carrier: "minecraft:paper",
        model: "minecraft:item/leather",
    },
    Item {
        id: "saintsdragons:raevyx_wing_hide",
        display_name: "Raevyx Wing Hide",
        carrier: "minecraft:paper",
        model: "minecraft:item/phantom_membrane",
    },
    Item {
        id: "saintsdragons:raevyx_wingtalon",
        display_name: "Raevyx Wingtalon",
        carrier: "minecraft:paper",
        model: "minecraft:item/flint",
    },
    Item {
        id: "saintsdragons:sylvestria_horn",
        display_name: "Sylvestria Horn",
        carrier: "minecraft:paper",
        model: "minecraft:item/goat_horn",
    },
    Item {
        id: "saintsdragons:sylvestria_moss",
        display_name: "Sylvestria Moss",
        carrier: "minecraft:paper",
        model: "minecraft:item/moss_carpet",
    },
    Item {
        id: "saintsdragons:raevyx_scale",
        display_name: "Raevyx Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:cindervane_scale",
        display_name: "Cindervane Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:stegonaut_scale",
        display_name: "Stegonaut Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:varasuchus_scale",
        display_name: "Varasuchus Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:ignivorus_scale",
        display_name: "Ignivorus Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:volitans_scale",
        display_name: "Volitans Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:volitans_spine",
        display_name: "Volitans Spine",
        carrier: "minecraft:paper",
        model: "minecraft:item/bone",
    },
    Item {
        id: "saintsdragons:atroxiia_scale",
        display_name: "Atroxiia Scale",
        carrier: "minecraft:paper",
        model: "minecraft:item/armadillo_scute",
    },
    Item {
        id: "saintsdragons:draconian_flesh",
        display_name: "Draconian Flesh",
        carrier: "minecraft:paper",
        model: "minecraft:item/rotten_flesh",
    },
    Item {
        id: "saintsdragons:searing_coal",
        display_name: "Searing Coal",
        carrier: "minecraft:paper",
        model: "minecraft:item/charcoal",
    },
    Item {
        id: "saintsdragons:ancient_dragonite_fragment",
        display_name: "Ancient Dragonite Fragment",
        carrier: "minecraft:paper",
        model: "minecraft:item/amethyst_shard",
    },
    Item {
        id: crate::dragonbloom::SEED,
        display_name: "Dragonbloom Seed",
        carrier: "minecraft:paper",
        model: "minecraft:item/wheat_seeds",
    },
    Item {
        id: "saintsdragons:raw_dragonbloom",
        display_name: "Raw Dragonbloom",
        carrier: "minecraft:paper",
        model: "minecraft:item/glow_berries",
    },
    Item {
        id: "saintsdragons:dragonbloom",
        display_name: "Dragonbloom",
        carrier: "minecraft:paper",
        model: "minecraft:item/chorus_fruit",
    },
    Item {
        id: "saintsdragons:dragon_seal_stone",
        display_name: "Dragon Seal Stone",
        carrier: "minecraft:paper",
        model: "minecraft:item/prismarine_shard",
    },
    Item {
        id: "saintsdragons:dragon_binder_core",
        display_name: "Dragon Binder Core",
        carrier: "minecraft:paper",
        model: "minecraft:item/echo_shard",
    },
    Item {
        id: "saintsdragons:raw_worldroot",
        display_name: "Raw Worldroot",
        carrier: "minecraft:paper",
        model: "minecraft:item/raw_copper",
    },
    Item {
        id: "saintsdragons:worldroot_ingot",
        display_name: "Worldroot Ingot",
        carrier: "minecraft:paper",
        model: "minecraft:item/copper_ingot",
    },
    Item {
        id: "saintsdragons:dragonheart_chunk",
        display_name: "Dragonheart Chunk",
        carrier: "minecraft:paper",
        model: "minecraft:item/quartz",
    },
    Item {
        id: "saintsdragons:dragonheart_alloy",
        display_name: "Dragonheart Alloy",
        carrier: "minecraft:paper",
        model: "minecraft:item/netherite_ingot",
    },
];

pub fn register(
    items: Items,
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for item in GOODS {
        let original_model;
        let model = if cfg!(feature = "original-assets") {
            let name = item.id.trim_start_matches("saintsdragons:");
            original_model = format!("saintsdragons:item/{name}");
            &original_model
        } else {
            item.model
        };
        let item = Item { model, ..*item };
        let max_damage = match item.id {
            BRUSH | GOLDEN_BRUSH => Some(256),
            PLUCKER => Some(64),
            _ => None,
        };
        let mut components = HashMap::new();
        if let Some(max_damage) = max_damage {
            components.insert("minecraft:max_damage".to_owned(), Value::Int(max_damage));
            components.insert("minecraft:damage".to_owned(), Value::Int(0));
            components.insert("minecraft:max_stack_size".to_owned(), Value::Int(1));
        } else if matches!(item.id, CREATIVE_MEAL | GENDER_WAND | VARIANT_BRUSH) {
            components.insert("minecraft:max_stack_size".to_owned(), Value::Int(1));
            let description = match item.id {
                CREATIVE_MEAL => "Right-click an untamed dragon to tame it instantly.",
                GENDER_WAND => "Right-click a dragon to switch its gender.",
                _ => "Right-click a dragon to cycle through its variants.",
            };
            components.insert(
                "minecraft:lore".to_owned(),
                Value::List(vec![
                    Value::String("Creative Mode only".into()),
                    Value::String(description.into()),
                ]),
            );
        } else if matches!(item.id, MOOP_BUCKET | crate::barbed_pagif::BUCKET) {
            // ModItems supplies only stacksTo(1). The current 26.3 cod bucket
            // carrier independently has a FOOD default; don't transfer that
            // metadata to the original non-food mob container.
            components.insert(
                "!minecraft:food".to_owned(),
                Value::Compound(HashMap::new()),
            );
        } else if matches!(
            item.id,
            "saintsdragons:raevyx_armor_set"
                | "saintsdragons:varasuchus_armor_set"
                | "saintsdragons:volitans_armor_set"
        ) {
            components.insert("minecraft:max_stack_size".to_owned(), Value::Int(1));
        } else if matches!(
            item.id,
            "saintsdragons:raw_dragonbloom" | "saintsdragons:dragonbloom"
        ) {
            components.insert("minecraft:rarity".to_owned(), Value::String("rare".into()));
            let description = if item.id == "saintsdragons:raw_dragonbloom" {
                "Feed this to an adult Stegonaut."
            } else {
                "Right-click your dragon to reroll a trait. Requires a Draconic Codex."
            };
            components.insert(
                "minecraft:lore".to_owned(),
                Value::List(vec![Value::String(description.into())]),
            );
        } else if item.id == crate::mossback::KIND {
            components.insert("minecraft:max_stack_size".to_owned(), Value::Int(16));
        }
        if !components.is_empty() {
            let stack = fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(item.carrier.to_owned())),
                ("components", Value::Compound(components)),
            ]))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
            if item.id == crate::dragonbloom::BLOOM {
                crate::dragonbloom::register(registry, &item, &stack)?;
            } else if matches!(item.id, MOOP_BUCKET | crate::barbed_pagif::BUCKET) {
                moddedmc_api::items::require_defaults_with_removals()
                    .map_err(|_| RegistrationError::InvalidDefinition)?
                    .add_item(registry, &item, &stack)?;
            } else {
                defaults.add_item(registry, &item, &stack)?;
            }
        } else {
            items.add_item(registry, &item)?;
        }
    }
    for &(name, display_name, fallback) in ICONS {
        let model = if cfg!(feature = "original-assets") {
            format!("saintsdragons:item/{name}")
        } else {
            format!("minecraft:item/{fallback}")
        };
        items.add_item(
            registry,
            &Item {
                id: &format!("saintsdragons:{name}"),
                display_name,
                carrier: "minecraft:paper",
                model: &model,
            },
        )?;
    }
    for (name, display) in roster::egg_names() {
        // The release pack applies ModItems' two tints to the 1.20.1 client layers.
        let model = if cfg!(feature = "original-assets") {
            "saintsdragons:item/moddedmc/legacy_spawn_egg".to_owned()
        } else {
            "minecraft:item/chicken_spawn_egg".to_owned()
        };
        let carrier = roster::native_egg(name).map_or_else(
            || "minecraft:paper".to_owned(),
            |(_, carrier)| format!("minecraft:{carrier}_spawn_egg"),
        );
        items.add_item(
            registry,
            &Item {
                id: &format!("saintsdragons:{name}_spawn_egg"),
                display_name: &format!("{display} Spawn Egg"),
                carrier: &carrier,
                model: &model,
            },
        )?;
    }
    Ok(())
}

fn button(path: &str, label: String) -> MenuButton {
    MenuButton {
        label,
        action: format!("{ITEM_ACTION}{path}"),
        tooltip: format!("/give @s saintsdragons:{path}"),
    }
}

pub fn open(command: Command<'_>) -> i32 {
    let Some(player) = command.player.as_ref() else {
        command.reply("Run /saintsdragons items in game to open the item menu.");
        return 0;
    };
    let buttons = GOODS
        .iter()
        .filter_map(|item| {
            Some(button(
                item.id.strip_prefix("saintsdragons:")?,
                item.display_name.to_owned(),
            ))
        })
        .chain(crate::binders::names().map(|(name, display)| button(name, display)))
        .chain(roster::egg_names().map(|(name, display)| {
            button(&format!("{name}_spawn_egg"), format!("{display} Spawn Egg"))
        }))
        .chain(
            blocks::names()
                .chain([
                    ("draconic_crucible", crucible::NAME),
                    ("draconian_nucleus", crate::nucleus::BLOCK_NAME),
                    ("draconian_controller", crate::nucleus::CONTROLLER_NAME),
                    ("draconic_codex", crate::codex::NAME),
                    ("ivy_octopus_plushie", crate::ivy::PLUSHIE_NAME),
                ])
                .chain(worldroot::names())
                .chain(armor::names())
                .chain(consumables::names())
                .chain(discs::names())
                .chain(crate::eggs::names())
                .map(|(name, display)| button(name, display.to_owned())),
        )
        .collect();
    player.show_menu(&Menu {
        title: "Saint's Dragons Items".to_owned(),
        body: "Select an item to see its /give command.".to_owned(),
        buttons,
    });
    1
}

pub fn click(player: &Player<'_>, action: &str) {
    let Some(path) = action.strip_prefix(ITEM_ACTION) else {
        return;
    };
    let registered = GOODS
        .iter()
        .any(|item| item.id.strip_prefix("saintsdragons:") == Some(path))
        || matches!(
            path,
            "draconic_crucible"
                | "draconian_nucleus"
                | "draconian_controller"
                | "draconic_codex"
                | "ivy_octopus_plushie"
        )
        || crate::binders::names().any(|(name, _)| name == path)
        || blocks::names()
            .chain(worldroot::names())
            .chain(armor::names())
            .chain(consumables::names())
            .chain(discs::names())
            .chain(crate::eggs::names())
            .any(|(name, _)| name == path)
        || path
            .strip_suffix("_spawn_egg")
            .is_some_and(|egg| roster::egg_names().any(|(name, _)| name == egg));
    if registered {
        player.send_message(&format!("/give @s saintsdragons:{path}"));
    }
}
