//! Content from CAItems and CABlocks in Create Crafts & Additions 1.7.2.

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, Content, State},
    items::{self, Item, ItemDefaults, Items},
};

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

const BIOMASS_PELLET: &str = "createaddition:biomass_pellet";

fn pellet_defaults() -> Result<Vec<u8>, RegistrationError> {
    crate::release_item_maps::item_fuel_defaults(BIOMASS_PELLET, "minecraft:paper")?
        .ok_or(RegistrationError::InvalidDefinition)
}

pub struct CreateAddition;

impl Mod for CreateAddition {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        crate::config::load();
        let content = content::require()?;
        content.require_block_material()?;
        content.require_block_entityless()?;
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
        crate::release_item_maps::start()?;
        moddedmc_api::fluid_world::require_registration()?;
        moddedmc_api::fluid_world::require_native()?;
        crate::release_fluids::start_bucket_items()?;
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
        crate::release_item_catalog::register(registry, *items)?;
        // Both release fluids have native world levels and distinct bucket identities.
        let native_fluids = moddedmc_api::fluid_world::require_native()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        crate::release_fluids::register_bucket_items(registry)?;
        for fluid in crate::release_fluids::RELEASE_FLUIDS {
            native_fluids.register(registry, fluid)?;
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
        let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        for &id in crate::release_simple_terrain::ENTITYLESS {
            content.set_block_entityless(registry, id)?;
        }
        crate::release_item_maps::register(registry)?;
        // The released adapter has no state properties or autonomous tick.
        // Its sixteen text lines are transient, initially empty, and are
        // populated by the optional ComputerCraft peripheral.
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_block(
                registry,
                &Block {
                    id: crate::release_machine_owners::DIGITAL_ADAPTER[0],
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
        moddedmc_api::block_physics::MaterialProfile::register(
            crate::release_materials::MATERIALS,
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::display_sources::register(registry)?;
        crate::goggles::register(registry)?;
        crate::threshold_observables::register(registry)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        crate::machines::command(tag, command)
    }
}

#[cfg(test)]
mod fuel_default_tests {
    use super::*;
    use crate::release_item_maps::{item_fuel, item_fuel_component, item_fuel_defaults};
    use fastnbt::{Value, nbt};

    #[test]
    fn generated_fuel_defaults_preserve_required_pellet_registration() -> Result<(), &'static str> {
        assert_eq!(item_fuel(BIOMASS_PELLET), Some(6400));
        assert_eq!(
            item_fuel_component(BIOMASS_PELLET),
            Some(("minecraft:cooking_fuel", nbt!({"burn_time": 6400_i32}))),
        );
        let bytes = pellet_defaults().map_err(|_| "pellet encode")?;
        let actual: Value = fastnbt::from_bytes(&bytes).map_err(|_| "pellet decode")?;
        let expected = nbt!({"id": "minecraft:paper", "components": {
            "minecraft:cooking_fuel": {"burn_time": 6400_i32}
        }});
        assert_eq!(actual, expected);
        assert_eq!(
            item_fuel_component("createaddition:biomass_pellet_block"),
            None
        );
        assert!(
            item_fuel_defaults("createaddition:biomass_pellet_block", "minecraft:paper")
                .map_err(|_| "nonitem encode")?
                .is_none()
        );
        Ok(())
    }
}
