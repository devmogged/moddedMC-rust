//! Content from CAItems and CABlocks in Create Crafts & Additions 1.7.2.

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, Content, State},
    items::{self, Item, ItemDefaults, Items},
};

const ITEMS: [(&str, &str, &str, &str); 16] = [
    (
        "createaddition:electrum_ingot",
        "Electrum Ingot",
        "minecraft:gold_ingot",
        "createaddition:item/electrum_ingot",
    ),
    (
        "createaddition:electrum_nugget",
        "Electrum Nugget",
        "minecraft:gold_nugget",
        "createaddition:item/electrum_nugget",
    ),
    (
        "createaddition:electrum_sheet",
        "Electrum Sheet",
        "minecraft:iron_ingot",
        "createaddition:item/electrum_sheet",
    ),
    (
        "createaddition:zinc_sheet",
        "Zinc Sheet",
        "minecraft:iron_ingot",
        "createaddition:item/zinc_sheet",
    ),
    // All of these are plain Item::new in CAItems.
    (
        "createaddition:diamond_grit",
        "Diamond Grit",
        "minecraft:gunpowder",
        "createaddition:item/diamond_grit",
    ),
    (
        "createaddition:copper_wire",
        "Copper Wire",
        "minecraft:iron_ingot",
        "createaddition:item/copper_wire",
    ),
    (
        "createaddition:iron_wire",
        "Iron Wire",
        "minecraft:iron_ingot",
        "createaddition:item/iron_wire",
    ),
    (
        "createaddition:gold_wire",
        "Gold Wire",
        "minecraft:iron_ingot",
        "createaddition:item/gold_wire",
    ),
    (
        "createaddition:electrum_wire",
        "Electrum Wire",
        "minecraft:iron_ingot",
        "createaddition:item/electrum_wire",
    ),
    (
        "createaddition:copper_rod",
        "Copper Rod",
        "minecraft:stick",
        "createaddition:item/copper_rod",
    ),
    (
        "createaddition:iron_rod",
        "Iron Rod",
        "minecraft:stick",
        "createaddition:item/iron_rod",
    ),
    (
        "createaddition:gold_rod",
        "Gold Rod",
        "minecraft:stick",
        "createaddition:item/gold_rod",
    ),
    (
        "createaddition:electrum_rod",
        "Electrum Rod",
        "minecraft:stick",
        "createaddition:item/electrum_rod",
    ),
    (
        "createaddition:brass_rod",
        "Brass Rod",
        "minecraft:stick",
        "createaddition:item/brass_rod",
    ),
    (
        "createaddition:cake_base",
        "Cake Base",
        "minecraft:paper",
        "createaddition:item/cake_base",
    ),
    (
        "createaddition:cake_base_baked",
        "Baked Cake Base",
        "minecraft:paper",
        "createaddition:item/cake_base_baked",
    ),
];

static CONTENT: OnceLock<Content> = OnceLock::new();
static ITEM_API: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static POLISHING: OnceLock<&'static moddedmc_api::services::create_polishing::Table> =
    OnceLock::new();
static INTERACTION: OnceLock<moddedmc_api::interaction::Interaction> = OnceLock::new();

fn item_use(
    context: &mut moddedmc_api::interaction::ItemUse<'_>,
) -> moddedmc_api::interaction::ItemUseResult {
    use moddedmc_api::interaction::ItemUseResult;
    if context.item != "createaddition:diamond_grit_sandpaper" {
        return ItemUseResult::Pass;
    }
    let Some(service) = POLISHING.get() else {
        return ItemUseResult::Pass;
    };
    // SAFETY: the versioned service uses the existing host timed-use ABI.
    unsafe { context.forward(service.item_use) }
}

// BiomassPelletItem#getBurnTime returns 6400 ticks in the released mod.
// Use the native cooking-fuel component, not a fuel-like carrier with a
// different duration. The block item burns nine times as long.
const BIOMASS_PELLET: &str = "createaddition:biomass_pellet";
const BIOMASS_PELLET_BURN_TICKS: i32 = 6400;

fn pellet_defaults() -> Result<Vec<u8>, RegistrationError> {
    fuel_defaults(BIOMASS_PELLET_BURN_TICKS)
}

fn fuel_defaults(burn_time: i32) -> Result<Vec<u8>, RegistrationError> {
    use fastnbt::Value;
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:cooking_fuel".into(),
                Value::Compound(HashMap::from([("burn_time".into(), Value::Int(burn_time))])),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub struct CreateAddition;

impl Mod for CreateAddition {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        crate::config::load();
        let content = content::require()?;
        content.require_block_material()?;
        crate::machines::require(content)?;
        crate::amulet::require()?;
        crate::shocking::require()?;
        crate::capacitor::require()?;
        crate::display_sources::require(content)?;
        crate::threshold_observables::require()?;
        crate::goggles::start()?;
        let _ = CONTENT.set(content);
        let item_api = items::require()?;
        item_api.require_item_gauge()?;
        let _ = ITEM_API.set(item_api);
        let _ = DEFAULTS.set(items::require_defaults()?);
        items::require_block_defaults()?;
        moddedmc_api::fluid_world::require_registration()?;
        moddedmc_api::fluid_world::require_native()?;
        let _ = POLISHING.set(moddedmc_api::services::create_polishing::require()?);
        let interaction = moddedmc_api::interaction::require()?;
        interaction.require_extension(moddedmc_api::interaction::InteractionExtension::ItemUse)?;
        let _ = INTERACTION.set(interaction);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        crate::shocking::register(registry)?;
        crate::capacitor::publish(registry)?;
        let items = ITEM_API.get().ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, display_name, carrier, model) in &ITEMS {
            // All source entries are plain Item::new with 64-stack defaults.
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name,
                    carrier,
                    model,
                },
            )?;
        }
        // Seed oil uses the native world-fluid registration. Bioethanol keeps its
        // existing identity until the remaining 16 world-fluid states fit the budget.
        let fluids = moddedmc_api::fluid_world::require_registration()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let native_fluids = moddedmc_api::fluid_world::require_native()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let bucket_defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", fastnbt::Value::String("minecraft:paper".into())),
            (
                "components",
                fastnbt::Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    fastnbt::Value::Int(1),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        for (source, flowing, bucket, name, model) in [
            (
                "createaddition:seed_oil",
                "createaddition:flowing_seed_oil",
                "createaddition:seed_oil_bucket",
                "Bucket of Seed Oil",
                "createaddition:item/seed_oil_bucket",
            ),
            (
                "createaddition:bioethanol",
                "createaddition:flowing_bioethanol",
                "createaddition:bioethanol_bucket",
                "Bucket of Biofuel",
                "createaddition:item/bioethanol_bucket",
            ),
        ] {
            DEFAULTS
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .add_item(
                    registry,
                    &Item {
                        id: bucket,
                        display_name: name,
                        carrier: "minecraft:paper",
                        model,
                    },
                    &bucket_defaults,
                )?;
            if source == "createaddition:seed_oil" {
                native_fluids.register(
                    registry,
                    moddedmc_api::fluid_world::NativeFluidDefinition {
                        source,
                        flowing,
                        block: source,
                        bucket,
                        still_texture: "createaddition:fluid/seed_oil_still",
                        flow_texture: "createaddition:fluid/seed_oil_flow",
                        properties: moddedmc_api::fluid_world::NativeFluidProperties {
                            viscosity: 2000,
                            density: 1400,
                            blast_resistance: 100.0,
                            tint_rgb: 0xffffff,
                            tick_delay: 15,
                            level_decrease: 2,
                            slope_find_distance: 6,
                            source_conversion: false,
                        },
                    },
                )?;
            } else {
                fluids.register_pair(registry, source, flowing, bucket)?;
            }
        }
        let sandpaper_defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", fastnbt::Value::String("minecraft:paper".into())),
            (
                "components",
                fastnbt::Value::Compound(HashMap::from([
                    ("minecraft:max_stack_size".into(), fastnbt::Value::Int(1)),
                    (
                        "minecraft:max_damage".into(),
                        fastnbt::Value::Int(crate::config::get().sandpaper_uses),
                    ),
                    ("minecraft:damage".into(), fastnbt::Value::Int(0)),
                ])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        DEFAULTS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: "createaddition:diamond_grit_sandpaper",
                    display_name: "Diamond Grit Sandpaper",
                    carrier: "minecraft:paper",
                    model: "createaddition:item/diamond_grit_sandpaper",
                },
                &sandpaper_defaults,
            )?;
        let interaction = INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        interaction.item_use_animation(registry, "createaddition:diamond_grit_sandpaper", 32)?;
        interaction.on_item_use(registry, item_use)?;
        // CAItems gives these otherwise ordinary materials a 16-item stack limit.
        let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
        use fastnbt::Value;
        let data = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:paper".into())),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(16),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, name, model) in [
            (
                crate::capacitor::ID,
                "Capacitor",
                "createaddition:item/capacitor",
            ),
            ("createaddition:straw", "Straw", "createaddition:item/straw"),
            (
                "createaddition:biomass",
                "Biomass",
                "createaddition:item/biomass",
            ),
        ] {
            defaults.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    carrier: "minecraft:paper",
                    model,
                },
                &data,
            )?;
        }
        items.item_gauge(
            registry,
            crate::capacitor::ID,
            &items::ItemGauge {
                data_key: "energy",
                capacity: crate::config::get().capacitor_capacity,
                bar_color: 0x00bfff,
                text_color: 0x55ffff,
                unit: "⚡",
            },
        )?;
        defaults.add_item(
            registry,
            &Item {
                id: BIOMASS_PELLET,
                display_name: "Biomass Pellet",
                carrier: "minecraft:paper",
                model: "createaddition:item/biomass_pellet",
            },
            &pellet_defaults()?,
        )?;
        let amulet_defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:paper".into())),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(1),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: crate::amulet::ID,
                display_name: "Electrum Amulet",
                carrier: "minecraft:paper",
                model: "createaddition:item/electrum_amulet",
            },
            &amulet_defaults,
        )?;

        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_block(
                registry,
                &Block {
                    id: "createaddition:electrum_block",
                    display_name: "Electrum Block",
                    entity: "",
                    item_model: "createaddition:item/electrum_block",
                    states: &[State {
                        properties: "",
                        // CABlocks.ELECTRUM_BLOCK uses Blocks.GOLD_BLOCK.
                        physical: "minecraft:gold_block",
                        model: "createaddition:block/electrum_block/block",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_block(
                registry,
                &Block {
                    id: "createaddition:biomass_pellet_block",
                    display_name: "Biomass Pellet Block",
                    entity: "",
                    item_model: "createaddition:item/biomass_pellet_block",
                    states: &[State {
                        properties: "",
                        physical: "minecraft:dried_kelp_block",
                        model: "createaddition:block/biomass_pellet_block/block",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        for (id, template, color) in [
            (
                "createaddition:electrum_block",
                "minecraft:gold_block",
                "terracotta_yellow",
            ),
            (
                "createaddition:biomass_pellet_block",
                "minecraft:dried_kelp_block",
                "color_green",
            ),
        ] {
            CONTENT
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .set_block_material(
                    registry,
                    id,
                    &content::BlockMaterial {
                        template,
                        hardness: None,
                        map_color: Some(color),
                    },
                )?;
        }
        items::require_block_defaults()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set(
                registry,
                "createaddition:biomass_pellet_block",
                &fuel_defaults(BIOMASS_PELLET_BURN_TICKS * 9)?,
            )?;
        // The released adapter has no state properties or autonomous tick.
        // Its sixteen text lines are transient, initially empty, and are
        // populated by the optional ComputerCraft peripheral.
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_block(
                registry,
                &Block {
                    id: "createaddition:digital_adapter",
                    display_name: "Digital Adapter",
                    entity: "createaddition:digital_adapter",
                    item_model: "createaddition:item/digital_adapter",
                    states: &[State {
                        properties: "",
                        physical: "minecraft:gold_block",
                        model: "createaddition:block/digital_adapter/block",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        crate::machines::register(registry)?;
        crate::display_sources::register(registry)?;
        crate::goggles::register(registry)?;
        crate::threshold_observables::register(registry)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        crate::machines::command(tag, command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biomass_pellet_uses_exact_furnace_fuel_duration() {
        use fastnbt::Value;
        let stack: HashMap<String, Value> =
            fastnbt::from_bytes(&pellet_defaults().unwrap()).unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("missing item components");
        };
        let Value::Compound(fuel) = &components["minecraft:cooking_fuel"] else {
            panic!("missing fuel component");
        };
        assert_eq!(fuel["burn_time"], Value::Int(6400));
        assert!(!components.contains_key("minecraft:max_stack_size"));
        let block: HashMap<String, Value> =
            fastnbt::from_bytes(&fuel_defaults(BIOMASS_PELLET_BURN_TICKS * 9).unwrap()).unwrap();
        let Value::Compound(components) = &block["components"] else {
            panic!("missing block components")
        };
        let Value::Compound(fuel) = &components["minecraft:cooking_fuel"] else {
            panic!("missing block fuel")
        };
        assert_eq!(fuel["burn_time"], Value::Int(57600));
    }

    #[test]
    fn source_plain_items_have_unique_identifiers() {
        let mut names = std::collections::HashSet::new();
        for &(id, _, carrier, model) in &ITEMS {
            assert!(names.insert(id), "duplicate registry id: {id}");
            assert!(id.starts_with("createaddition:"));
            assert!(model.starts_with("createaddition:item/"));
            assert!(matches!(
                carrier,
                "minecraft:gold_ingot"
                    | "minecraft:gold_nugget"
                    | "minecraft:iron_ingot"
                    | "minecraft:gunpowder"
                    | "minecraft:stick"
                    | "minecraft:paper"
            ));
        }
        assert_eq!(names.len(), 16);
    }
}
