//! Separate native DLL exercising the public Create kinetics ABI.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{self, Block, Content, ContentEvent, State, World},
    services::create_kinetics::{self, Drive, Kinetics},
};

static CONTENT: OnceLock<Content> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, Drive>> = OnceLock::new();

const GENERATOR: &str = "kinetic_fixture:generator";
const CONSUMER: &str = "kinetic_fixture:consumer";
// Vanilla-known properties make these states addressable by setblock.
// Their values choose fixture inputs, not the simulated shaft geometry.
const GENERATORS: [(&str, f32); 3] = [("axis=x", -32.5), ("axis=y", 32.5), ("axis=z", 0.0)];
const CONSUMERS: [(&str, f32); 2] = [("powered=false", 4.0), ("powered=true", 9.0)];

fn states() -> &'static HashMap<u32, Drive> {
    STATES.get_or_init(|| {
        let api = CONTENT.get().unwrap();
        GENERATORS
            .iter()
            .map(|(mode, rpm)| {
                (
                    api.state(&format!("{GENERATOR}[{mode}]")).unwrap(),
                    Drive::generator(0, 1 << 5, *rpm, 8.0),
                )
            })
            .chain(CONSUMERS.iter().map(|(mode, impact)| {
                (
                    api.state(&format!("{CONSUMER}[{mode}]")).unwrap(),
                    Drive::consumer(0, 1 << 4, *impact),
                )
            }))
            .collect()
    })
}

fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    let kinetics = *KINETICS.get().unwrap();
    for event in events {
        let (before, after) = (states().get(&event.previous), states().get(&event.state));
        let pos = event.position;
        match event.reason {
            content::UNLOADED => {
                kinetics.unload(world, pos);
            }
            content::LOADED => {
                if let Some(drive) = after {
                    assert!(kinetics.register(world, pos, *drive, true));
                }
            }
            content::STATE_CHANGED | content::MOVED_STATE_CHANGED => {
                if before.is_some() && after.is_none() {
                    kinetics.remove(world, pos);
                } else if let Some(drive) = after {
                    if before.is_some_and(|before| before.generator != drive.generator) {
                        kinetics.remove(world, pos);
                    }
                    // Avoid processing an already superseded queued event.
                    let mut actual = [content::UNLOADED_STATE];
                    if !world.read(&[pos], &mut actual) || actual[0] != event.state {
                        continue;
                    }
                    if before.is_none() {
                        let nbt = fastnbt::to_bytes(&HashMap::from([(
                            "FixtureMarker".to_owned(),
                            Value::Int(13579),
                        )]))
                        .unwrap();
                        assert!(world.set_entity(pos, &nbt));
                    }
                    assert!(kinetics.register(world, pos, *drive, false));
                }
            }
            _ => {}
        }
    }
}

fn register_block(
    registry: &mut Registry<'_>,
    id: &'static str,
    modes: impl Iterator<Item = &'static str>,
) -> Result<(), RegistrationError> {
    let props: Vec<_> = modes.collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:iron_block",
            model: "minecraft:block/iron_block",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        })
        .collect();
    CONTENT.get().unwrap().add_block(
        registry,
        &Block {
            id,
            display_name: id,
            entity: id,
            item_model: "minecraft:block/iron_block",
            states: &states,
        },
        None,
    )
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = CONTENT.set(content::require()?);
        let _ = COMMANDS.set(commands::require()?);
        let _ = KINETICS.set(create_kinetics::require()?);
        moddedmc_api::info("kinetic_fixture resolved create:kinetics v1");
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        register_block(
            registry,
            GENERATOR,
            GENERATORS.iter().map(|(mode, _)| *mode),
        )?;
        register_block(registry, CONSUMER, CONSUMERS.iter().map(|(mode, _)| *mode))?;
        CONTENT.get().unwrap().on_tick(registry, tick)?;
        COMMANDS.get().unwrap().add(
            registry,
            "kinetic_fixture",
            "Inspect the published Create kinetics service",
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
        let commands = COMMANDS.get().unwrap();
        let (Some(x), Some(y), Some(z), Some(world)) = (
            commands.integer(&command, "x"),
            commands.integer(&command, "y"),
            commands.integer(&command, "z"),
            CONTENT.get().unwrap().command_world(&command),
        ) else {
            return 0;
        };
        let pos = Pos { x, y, z };
        let Some(reading) = KINETICS.get().unwrap().read(world, pos) else {
            command.reply("fixture: unregistered");
            return 1;
        };
        let data: Option<HashMap<String, Value>> = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok());
        let marker = data.as_ref().and_then(|data| data.get("FixtureMarker"));
        let saved = data
            .as_ref()
            .is_some_and(|data| data.contains_key("CreateKinetics"));
        command.reply(&format!(
            "fixture {x} {y} {z} rpm={} theoretical={} stress={} capacity={} overstressed={} marker={} saved={saved} faces={}",
            reading.rpm, reading.theoretical_rpm, reading.stress, reading.capacity,
            reading.overstressed, marker == Some(&Value::Int(13579)),
            KINETICS.get().unwrap().shaft_faces(world, pos),
        ));
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "kinetic_fixture");
