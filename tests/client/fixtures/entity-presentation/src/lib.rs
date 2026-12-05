//! Test-only carrier for the released rattlesnake model. No port AI is simulated.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content,
    entities::{self, EntitiesExtension},
    mob_ai,
    mobs::{self, Mob},
};

const KIND: &str = "alexsmobs:rattlesnake";
const UUID: [u8; 16] = 1512_u128.to_be_bytes();
struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        commands::require()?;
        entities::require()?.require_extension(EntitiesExtension::Movement)?;
        mobs::require()?;
        mobs::require_presentation()?;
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
        let Some(id) = mobs.by_uuid(world, &UUID) else {
            return 0;
        };
        let pose = if tag == 1 { "bite" } else { "" };
        let ok = entities
            .with_entity(world, id, |entity| {
                mobs.kind(entity) == Some(KIND) && presentation.set(world, entity, pose, "")
            })
            .unwrap_or(false);
        if ok {
            command.reply("presentation probe updated");
        }
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Probe);
