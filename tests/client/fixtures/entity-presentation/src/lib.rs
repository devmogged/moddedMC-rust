//! Test-only carriers for the released rattlesnake and a dynamic layered model.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content,
    content::World,
    entities::Entity,
    entities::{self, EntitiesExtension},
    mob_ai,
    mobs::{self, Mob, MobPart},
};

const KIND: &str = "alexsmobs:rattlesnake";
const UUID: [u8; 16] = 1512_u128.to_be_bytes();
const COLONY: &str = "entity_presentation_probe:colony";
const COLONY_UUID: [u8; 16] = 1514_u128.to_be_bytes();
struct Probe;

fn publish_colony(world: World<'_>, entity: Entity<'_>, phase: u8) -> bool {
    let Ok(presentation) = mobs::require_presentation() else {
        return false;
    };
    let parts = [
        MobPart::new("head_one"),
        MobPart {
            visible: phase != 0,
            translation: match phase {
                1 => [-5.0, 0.0, 0.0],
                2 => [0.0, -4.0, 5.0],
                3 => [8.0, 0.0, 0.0],
                _ => [0.0; 3],
            },
            rotation: [0.0, phase as f32 * 0.5, 0.0],
            ..MobPart::new("head_two")
        },
        MobPart {
            scale: if phase == 0 { [0.75; 3] } else { [1.0; 3] },
            uv_scale: if phase == 0 { [0.75; 2] } else { [1.0; 2] },
            ..MobPart::new("gel")
        },
    ];
    presentation.set_parts(world, entity, &parts)
}

fn colony_tick(world: World<'_>, entity: Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        let phase = mobs
            .state(entity)
            .and_then(|state| state.first().copied())
            .unwrap_or(0);
        publish_colony(world, entity, phase);
    }
}

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        commands::require()?;
        entities::require()?.require_extension(EntitiesExtension::Movement)?;
        mobs::require()?;
        mobs::require_presentation()?.require_parts()?;
        mobs::require_lifecycle()?;
        mob_ai::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        mobs::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_mob(
                registry,
                &Mob {
                    id: KIND,
                    carrier: "minecraft:rabbit",
                    attributes: &[],
                },
            )?;
        mob_ai::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .replace_goals(registry, KIND)?;
        mobs::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_mob(
                registry,
                &Mob {
                    id: COLONY,
                    carrier: "minecraft:rabbit",
                    attributes: &[],
                },
            )?;
        mob_ai::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .replace_goals(registry, COLONY)?;
        mobs::require_lifecycle()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .configure(registry, COLONY, 0, Some(colony_tick), None)?;
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "presentation_probe",
                "Set the test carrier pose",
                2,
                &[
                    Node {
                        parent: None,
                        name: "idle",
                        argument: Argument::Literal,
                        tag: Some(0),
                    },
                    Node {
                        parent: None,
                        name: "bite",
                        argument: Argument::Literal,
                        tag: Some(1),
                    },
                    Node {
                        parent: None,
                        name: "single",
                        argument: Argument::Literal,
                        tag: Some(2),
                    },
                    Node {
                        parent: None,
                        name: "merge",
                        argument: Argument::Literal,
                        tag: Some(3),
                    },
                    Node {
                        parent: None,
                        name: "orbit",
                        argument: Argument::Literal,
                        tag: Some(4),
                    },
                    Node {
                        parent: None,
                        name: "separate",
                        argument: Argument::Literal,
                        tag: Some(5),
                    },
                ],
            )?;
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Ok(content), Ok(mobs), Ok(entities), Ok(presentation)) = (
            content::require(),
            mobs::require(),
            entities::require(),
            mobs::require_presentation(),
        ) else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let Some(id) = mobs.by_uuid(world, if tag >= 2 { &COLONY_UUID } else { &UUID }) else {
            return 0;
        };
        let pose = if tag == 1 { "bite" } else { "" };
        let ok = entities
            .with_entity(world, id, |entity| {
                if tag >= 2 {
                    let phase = (tag - 2) as u8;
                    mobs.kind(entity) == Some(COLONY)
                        && mobs.set_state(entity, &[phase])
                        && publish_colony(world, entity, phase)
                } else {
                    mobs.kind(entity) == Some(KIND) && presentation.set(world, entity, pose, "")
                }
            })
            .unwrap_or(false);
        if ok {
            command.reply("presentation probe updated");
        }
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Probe);
