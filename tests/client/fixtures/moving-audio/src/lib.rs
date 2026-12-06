//! Test-only probe for ordinary moving audio. Load alongside the approved Saints Dragons asset-bearing MMC.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, client_presentation,
    commands::{self, Argument, Node},
    content,
    effects::{self, SOUND_NEUTRAL},
    entities::{self, EntitiesExtension},
};

const PIG_UUID: [u8; 16] = 2068_u128.to_be_bytes();
const SOUND: &str = "saintsdragons:raevyx_dive_impact";
const MISSING_PIG: &str = "moving_audio_probe: scenario pig missing in player world";

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        commands::require()?;
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::GlobalLookup)?;
        effects::require()?.require_entity_audio()?;
        client_presentation::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "moving_audio_probe",
                "Control the scenario pig's moving audio",
                2,
                &[
                    Node {
                        parent: None,
                        name: "start",
                        argument: Argument::Literal,
                        tag: Some(0),
                    },
                    Node {
                        parent: None,
                        name: "retune",
                        argument: Argument::Literal,
                        tag: Some(1),
                    },
                    Node {
                        parent: None,
                        name: "expire",
                        argument: Argument::Literal,
                        tag: Some(2),
                    },
                    Node {
                        parent: None,
                        name: "stop",
                        argument: Argument::Literal,
                        tag: Some(3),
                    },
                ],
            )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Ok(entities), Ok(effects), Ok(presentation)) = (
            entities::require(),
            effects::require(),
            client_presentation::require(),
        ) else {
            command.reply("moving_audio_probe: required interface unavailable");
            return 0;
        };

        let result = command
            .player
            .and_then(|player| {
                player.with_entity_context(|world, _| {
                    entities
                        .with_entity_uuid(world, PIG_UUID, |level, pig| {
                            if level.as_raw() != world.as_raw()
                                || !matches!(pig.type_id(), "pig" | "minecraft:pig")
                            {
                                return Err(MISSING_PIG);
                            }
                            let id = pig.id();
                            let (reply, accepted) = match tag {
                                0 => (
                                    "moving_audio_probe start ok",
                                    effects.start_entity_audio(
                                        level,
                                        id,
                                        SOUND,
                                        SOUND_NEUTRAL,
                                        0.20,
                                        0.80,
                                        240,
                                        true,
                                    ),
                                ),
                                1 => (
                                    "moving_audio_probe retune ok",
                                    presentation
                                        .update_moving_audio(level, id, SOUND, 0.35, 1.20, 120),
                                ),
                                2 => (
                                    "moving_audio_probe expire ok",
                                    presentation
                                        .update_moving_audio(level, id, SOUND, 0.35, 1.20, 80),
                                ),
                                3 => (
                                    "moving_audio_probe stop ok",
                                    effects.stop_entity_audio(level, id, SOUND),
                                ),
                                _ => return Err("moving_audio_probe: unknown action"),
                            };
                            if accepted {
                                Ok(reply)
                            } else {
                                Err("moving_audio_probe: host rejected audio operation")
                            }
                        })
                        .unwrap_or(Err(MISSING_PIG))
                })
            })
            .unwrap_or(Err(
                "moving_audio_probe: requires a player with a loaded world",
            ));

        match result {
            Ok(reply) => {
                command.reply(reply);
                1
            }
            Err(reply) => {
                command.reply(reply);
                0
            }
        }
    }
}

moddedmc_api::export_mod!(Probe);
