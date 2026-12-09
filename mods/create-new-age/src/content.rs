//! Native New Age content from CNAItems and CNABlocks in 1.2.0+mc1.21.1.

use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_physics::{self, BlockPhysics},
    commands::{self, Argument, Commands, Node},
    content::{self, Block, BlockMaterial, Content, State},
    items::{self, Item, Items},
};

const ITEMS: [(&str, &str, &str, &str); 14] = [
    (
        "create_new_age:overcharged_gold",
        "Overcharged Gold",
        "minecraft:gold_ingot",
        "create_new_age:item/overcharged_gold",
    ),
    (
        "create_new_age:overcharged_iron",
        "Overcharged Iron",
        "minecraft:iron_ingot",
        "create_new_age:item/overcharged_iron",
    ),
    (
        "create_new_age:overcharged_diamond",
        "Overcharged Diamond",
        "minecraft:diamond",
        "create_new_age:item/overcharged_diamond",
    ),
    (
        "create_new_age:nuclear_fuel",
        "Nuclear Fuel",
        "minecraft:iron_ingot",
        "create_new_age:item/nuclear_fuel",
    ),
    (
        "create_new_age:thorium",
        "Thorium",
        "minecraft:iron_ingot",
        "create_new_age:item/thorium",
    ),
    (
        "create_new_age:radioactive_thorium",
        "Radioactive Thorium",
        "minecraft:iron_ingot",
        "create_new_age:item/radioactive_thorium",
    ),
    (
        "create_new_age:overcharged_iron_sheet",
        "Overcharged Iron Sheet",
        "minecraft:iron_ingot",
        "create_new_age:item/overcharged_iron_sheet",
    ),
    (
        "create_new_age:overcharged_golden_sheet",
        "Overcharged Golden Sheet",
        "minecraft:gold_ingot",
        "create_new_age:item/overcharged_golden_sheet",
    ),
    (
        "create_new_age:blank_circuit",
        "Blank Circuit",
        "minecraft:paper",
        "create_new_age:item/blank_circuit",
    ),
    (
        "create_new_age:copper_circuit",
        "Copper Circuit",
        "minecraft:paper",
        "create_new_age:item/copper_circuit",
    ),
    (
        "create_new_age:incomplete_fuel",
        "Incomplete Nuclear Fuel",
        "minecraft:iron_ingot",
        "create_new_age:item/incomplete_fuel",
    ),
    (
        "create_new_age:incomplete_reactor_casing",
        "Incomplete Reactor Casing",
        "minecraft:iron_ingot",
        "create_new_age:item/incomplete_reactor_casing",
    ),
    (
        "create_new_age:incomplete_wire",
        "Incomplete Wire",
        "minecraft:string",
        "create_new_age:item/incomplete_wire",
    ),
    (
        "create_new_age:incomplete_enchanted_golden_apple",
        "Incomplete Enchanted Golden Apple",
        "minecraft:golden_apple",
        "create_new_age:item/incomplete_enchanted_golden_apple",
    ),
];

const MAGNETS: [(&str, &str, f32, &str, &str); 5] = [
    (
        "create_new_age:magnetite_block",
        "Magnetite Block",
        1.0,
        "create_new_age:block/magnetite_block",
        "create_new_age:item/magnetite_block",
    ),
    (
        "create_new_age:redstone_magnet",
        "Redstone Magnet",
        2.0,
        "create_new_age:block/redstone_magnet",
        "create_new_age:item/redstone_magnet",
    ),
    (
        "create_new_age:layered_magnet",
        "Layered Magnet",
        4.0,
        "create_new_age:block/layered_magnet",
        "create_new_age:item/layered_magnet",
    ),
    (
        "create_new_age:fluxuated_magnetite",
        "Fluxuated Magnetite",
        8.0,
        "create_new_age:block/fluxuated_magnetite",
        "create_new_age:item/fluxuated_magnetite",
    ),
    (
        "create_new_age:netherite_magnet",
        "Netherite Magnet",
        24.0,
        "create_new_age:block/netherite_magnet",
        "create_new_age:item/netherite_magnet",
    ),
];

static COMMANDS: OnceLock<Commands> = OnceLock::new();
static KINETICS: OnceLock<moddedmc_api::services::create_kinetics::Kinetics> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();

static ITEMS_API: OnceLock<Items> = OnceLock::new();

pub struct CreateNewAge;

impl Mod for CreateNewAge {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        crate::config::load();
        let _ = ITEMS_API.set(items::require()?);
        let _ = CONTENT.set(content::require()?);
        let _ = PHYSICS.set(block_physics::require()?);
        let _ = COMMANDS.set(commands::require()?);
        let _ = KINETICS.set(moddedmc_api::services::create_kinetics::require()?);
        crate::wiring::require()?;
        crate::machines::require()?;
        crate::motors::require()?;
        crate::value_settings::require()?;
        crate::goggles::require()?;
        crate::thermal::require()?;
        crate::energising::require()?;
        crate::radiation::require()?;
        crate::stationary::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        crate::radiation::register(registry)?;
        let items = ITEMS_API
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, display_name, carrier, model) in &ITEMS {
            // Plain and intermediate assembly items use vanilla stack carriers.
            // Assembly progress is managed by Create's sequenced-assembly processing.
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
        let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, display_name, _, model, item_model) in &MAGNETS {
            content.add_block(
                registry,
                &Block {
                    id,
                    display_name,
                    entity: "",
                    item_model,
                    states: &[State {
                        properties: "",
                        physical: "minecraft:iron_block",
                        model,
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
            // Released ImplementedMagnetBlock constructor overrides strength to 5/7.
            physics.set(registry, id, 5.0, 7.0, true, "minecraft:stone")?;
        }
        for (name, display_name, physical, hardness) in [
            (
                "reactor_casing",
                "Reactor Casing",
                "minecraft:iron_block",
                6.0,
            ),
            ("reactor_glass", "Reactor Glass", "minecraft:glass", 6.0),
            ("thorium_ore", "Thorium Ore", "minecraft:iron_ore", 3.5),
        ] {
            let id = format!("create_new_age:{name}");
            let model = format!("create_new_age:block/{name}");
            let item_model = format!("create_new_age:item/{name}");
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name,
                    entity: "",
                    item_model: &item_model,
                    states: &[State {
                        properties: "",
                        physical,
                        model: &model,
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    }],
                },
                None,
            )?;
            content.set_block_material(
                registry,
                &id,
                &BlockMaterial {
                    template: physical,
                    hardness: None,
                    map_color: None,
                },
            )?;
            // The released ReactorBlock and thorium registration use strength(f32),
            // which assigns both hardness and blast resistance.
            let sound = if name == "reactor_glass" {
                "minecraft:glass"
            } else {
                "minecraft:stone"
            };
            physics.set(registry, &id, hardness, hardness, true, sound)?;
        }
        crate::wiring::register(*items, *content, registry)?;
        crate::value_settings::register(registry)?;
        crate::goggles::register(registry)?;
        crate::stationary::register()?;
        // CNABlocks copies the respective vanilla properties, then overrides
        // sounds. The connector starts from Registrate's default properties
        // and uses strength(0.4) without requiring a correct tool.
        for (id, hardness, resistance, tool, sound) in [
            ("electrical_connector", 0.4, 0.4, false, "minecraft:stone"),
            ("street_light", 0.3, 0.3, true, "minecraft:lantern"),
            ("lamp_post", 3.0, 6.0, true, "minecraft:netherite_block"),
            (
                "copper_wire_block",
                3.0,
                6.0,
                true,
                "minecraft:copper_block",
            ),
            (
                "overcharged_iron_wire_block",
                5.0,
                6.0,
                true,
                "minecraft:copper_block",
            ),
            (
                "overcharged_golden_wire_block",
                3.0,
                6.0,
                true,
                "minecraft:copper_block",
            ),
            (
                "overcharged_diamond_wire_block",
                5.0,
                6.0,
                true,
                "minecraft:copper_block",
            ),
        ] {
            physics.set(
                registry,
                &format!("create_new_age:{id}"),
                hardness,
                resistance,
                tool,
                sound,
            )?;
        }
        // Released GeneratorCoilBlock/CarbonBrushesBlock constructors set both
        // strength arguments; CNABlocks and ReactorBlock use strength(value).
        // The iron carrier's resistance is not the released block resistance.
        for (id, hardness, resistance) in [
            ("generator_coil", 2.0, 1.0),
            ("carbon_brushes", 2.5, 1.0),
            ("basic_motor", 3.0, 3.0),
            ("advanced_motor", 3.5, 3.5),
            ("reinforced_motor", 4.0, 4.0),
            ("basic_motor_extension", 4.0, 4.0),
            ("advanced_motor_extension", 4.0, 4.0),
            ("heat_pipe", 1.6, 1.6),
            ("heat_pump", 1.6, 1.6),
            ("heater", 2.0, 2.0),
            ("stirling_engine", 2.0, 2.0),
            ("reactor_rod", 6.0, 6.0),
            ("reactor_heat_vent", 6.0, 6.0),
            ("reactor_fuel_acceptor", 6.0, 6.0),
            ("basic_solar_heating_plate", 4.0, 4.0),
            ("advanced_solar_heating_plate", 4.0, 4.0),
        ] {
            physics.set(
                registry,
                &format!("create_new_age:{id}"),
                hardness,
                resistance,
                true,
                "minecraft:iron_block",
            )?;
        }
        COMMANDS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "new_age_state",
                "Inspect the real New Age block state and kinetic reading",
                2,
                &[
                    Node {
                        parent: None,
                        name: "x",
                        argument: Argument::Integer {
                            min: -30000000,
                            max: 30000000,
                        },
                        tag: None,
                    },
                    Node {
                        parent: Some(0),
                        name: "y",
                        argument: Argument::Integer {
                            min: -2048,
                            max: 2047,
                        },
                        tag: None,
                    },
                    Node {
                        parent: Some(1),
                        name: "z",
                        argument: Argument::Integer {
                            min: -30000000,
                            max: 30000000,
                        },
                        tag: Some(0),
                    },
                ],
            )
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let (Some(commands), Some(content), Some(kinetics)) =
            (COMMANDS.get(), CONTENT.get(), KINETICS.get())
        else {
            return 0;
        };
        let (Some(x), Some(y), Some(z), Some(world)) = (
            commands.integer(&command, "x"),
            commands.integer(&command, "y"),
            commands.integer(&command, "z"),
            content.command_world(&command),
        ) else {
            return 0;
        };
        let pos = Pos { x, y, z };
        let mut states = [content::UNLOADED_STATE];
        if !world.read(&[pos], &mut states) {
            return 0;
        }
        let Some(state) = content.describe_state(states[0]) else {
            return 0;
        };
        command.reply(&format!("new_age_state {x} {y} {z} {state}"));
        if let Some(resistance) = world.blast_resistance(pos) {
            command.reply(&format!("new_age_resistance {x} {y} {z} {resistance}"));
        }
        if let Some(service) = crate::stationary::service() {
            let access = service.access(world, pos, 0);
            if access != 0 {
                let receive = service.transfer(world, pos, 0, i64::MAX, true, true);
                let extract = service.transfer(world, pos, 0, i64::MAX, false, true);
                command.reply(&format!(
                    "new_age_fe {x} {y} {z} access={access} receive={receive} extract={extract}"
                ));
            }
        }
        if let Some(r) = kinetics.read(world, pos) {
            command.reply(&format!("new_age_kinetics {x} {y} {z} rpm={} theoretical={} stress={} capacity={} overstressed={} faces={}", r.rpm, r.theoretical_rpm, r.stress, r.capacity, r.overstressed, kinetics.shaft_faces(world,pos)));
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_ponder_language_resolves_every_scene_caption() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/assets/create_new_age");
        let lang: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("lang/en_us.json")).unwrap())
                .unwrap();
        let mut scenes = 0;
        let mut keys = std::collections::HashSet::new();
        for entry in std::fs::read_dir(root.join("ponder")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let board: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            scenes += 1;
            for key in std::iter::once(&board["title"]).chain(
                board["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|step| step.get("key")),
            ) {
                let key = key.as_str().unwrap();
                assert!(
                    lang[key].as_str().is_some_and(|text| !text.is_empty()),
                    "missing shipped translation for {key} in {}",
                    path.display()
                );
                keys.insert(key.to_owned());
            }
        }
        assert_eq!(scenes, 8);
        assert_eq!(keys.len(), 51);
    }

    #[test]
    fn registered_plain_items_have_distinct_source_names() {
        let mut names = std::collections::HashSet::new();
        for &(id, _, carrier, model) in &ITEMS {
            assert!(names.insert(id));
            assert!(id.starts_with("create_new_age:"));
            assert!(model.starts_with("create_new_age:item/"));
            assert!(matches!(
                carrier,
                "minecraft:gold_ingot"
                    | "minecraft:iron_ingot"
                    | "minecraft:diamond"
                    | "minecraft:paper"
                    | "minecraft:string"
                    | "minecraft:golden_apple"
            ));
        }
        assert_eq!(names.len(), 14);
    }

    #[test]
    fn original_implemented_magnet_strengths_and_ids() {
        let observed: Vec<_> = MAGNETS
            .iter()
            .map(|(id, _, strength, _, _)| (*id, *strength))
            .collect();
        assert_eq!(
            observed,
            [
                ("create_new_age:magnetite_block", 1.0),
                ("create_new_age:redstone_magnet", 2.0),
                ("create_new_age:layered_magnet", 4.0),
                ("create_new_age:fluxuated_magnetite", 8.0),
                ("create_new_age:netherite_magnet", 24.0),
            ]
        );
        let mut around_coil = [0.0; 12];
        around_coil[..5].copy_from_slice(&[1.0, 2.0, 4.0, 8.0, 24.0]);
        assert_eq!(
            crate::generator_coil::stress_with_magnets(6.0, around_coil),
            45.0
        );
    }
}
