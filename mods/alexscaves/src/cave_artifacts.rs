use fastnbt::nbt;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

use crate::static_materials::register_item;

const DISPLAY_ITEMS: &[(&str, &str)] = &[
    ("cave_map_inventory", "Cave Biome Map"),
    ("cave_map_loading", "Cave Map"),
    ("cave_map_filled", "Cave Map"),
    ("primitive_club_inventory", "Primitive Club"),
    ("limestone_spear_inventory", "Limestone Spear"),
    ("extinction_spear_inventory", "Extinction Spear"),
    ("ortholance_inventory", "Ortholance"),
    ("sea_staff_inventory", "Sea Staff"),
    ("dreadbow_inventory", "Dreadbow"),
    ("dreadbow_pulling_0_inventory", "Dreadbow"),
    ("dreadbow_pulling_1_inventory", "Dreadbow"),
    ("dreadbow_pulling_2_inventory", "Dreadbow"),
    ("sugar_staff_inventory", "Sugar Staff"),
    ("frostmint_spear_inventory", "Frostmint Spear"),
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(path, label) in DISPLAY_ITEMS.iter().chain(
        [
            ("cave_tablet", "Cave Tablet"),
            ("radiant_essence", "Radiant Essence"),
            ("licowitch_radiant_essence", "Radiant Essence"),
        ]
        .iter(),
    ) {
        items.add_item(
            registry,
            &Item {
                id: &format!("alexscaves:{path}"),
                display_name: label,
                carrier: "minecraft:paper",
                model: &format!("alexscaves:item/{path}"),
            },
        )?;
    }
    let single = nbt!({"minecraft:max_stack_size": 1i32, "minecraft:rarity": "uncommon"});
    register_item(
        defaults,
        registry,
        "advancement_tab_icon",
        "Alex's Caves Icon",
        single.clone(),
    )?;
    register_item(defaults, registry, "cave_book", "Cave Compendium", single)?;
    register_item(
        defaults,
        registry,
        "biome_treat",
        "Biome Treat",
        nbt!({
            "minecraft:max_stack_size": 1i32,
            "minecraft:food": {"nutrition": 20i32, "saturation": 4.0f32},
            "minecraft:consumable": {"animation": "drink", "consume_seconds": 1.6f32, "has_consume_particles": 1i8},
        }),
    )
}
