//! Synthetic living-model fixture for the opt-in look/hand attachment scene.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, client_presentation,
    commands::{self, Argument, Node},
    content, entities, mob_ai,
    mobs::{self, Mob},
};

const RIGGED: &str = "living_look_rig:rigged";
const PLAIN: &str = "living_look_rig:plain";
const LIVING: [(u128, &str); 2] = [(24891, RIGGED), (24892, PLAIN)];

struct Scene;

impl Mod for Scene {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        commands::require()?;
        entities::require()?;
        mobs::require()?;
        mobs::require_presentation()?;
        mob_ai::require()?;
        client_presentation::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let missing = |_| RegistrationError::InvalidDefinition;
        let mobs = mobs::require().map_err(missing)?;
        let ai = mob_ai::require().map_err(missing)?;
        for kind in [RIGGED, PLAIN] {
            mobs.add_mob(
                registry,
                &Mob {
                    id: kind,
                    carrier: "minecraft:pig",
                    attributes: &[],
                },
            )?;
            ai.replace_goals(registry, kind)?;
        }
        commands::require().map_err(missing)?.add(
            registry,
            "living_look_probe",
            "Set the isolated test rig's visual pose or stationary look",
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
                    name: "walk",
                    argument: Argument::Literal,
                    tag: Some(1),
                },
                Node {
                    parent: None,
                    name: "finite",
                    argument: Argument::Literal,
                    tag: Some(2),
                },
                Node {
                    parent: None,
                    name: "still",
                    argument: Argument::Literal,
                    tag: Some(3),
                },
                Node {
                    parent: None,
                    name: "positive",
                    argument: Argument::Literal,
                    tag: Some(4),
                },
                Node {
                    parent: None,
                    name: "negative",
                    argument: Argument::Literal,
                    tag: Some(5),
                },
                Node {
                    parent: None,
                    name: "mark_on",
                    argument: Argument::Literal,
                    tag: Some(6),
                },
                Node {
                    parent: None,
                    name: "mark_off",
                    argument: Argument::Literal,
                    tag: Some(7),
                },
            ],
        )?;
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag > 7 {
            return 0;
        }
        let (Ok(content), Ok(mobs), Ok(entities), Ok(ai), Ok(presentation), Ok(overlay)) = (
            content::require(),
            mobs::require(),
            entities::require(),
            mob_ai::require(),
            mobs::require_presentation(),
            client_presentation::require(),
        ) else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let ready = LIVING.into_iter().all(|(uuid, kind)| {
            mobs.by_uuid(world, &uuid.to_be_bytes())
                .and_then(|id| {
                    entities.with_entity(world, id, |entity| {
                        if mobs.kind(entity) != Some(kind) {
                            return false;
                        }
                        match tag {
                            0..=3 => presentation.set(
                                world,
                                entity,
                                ["idle", "walk", "finite", "still"][tag as usize],
                                "",
                            ),
                            4 | 5 => {
                                let Some(view) = entity.view() else {
                                    return false;
                                };
                                let [x, y, z] = view.position;
                                // Fixed neutral directions relative to the isolated stationary rig,
                                // away from any other actor. The native look controller owns the angles.
                                let point = if tag == 4 {
                                    [x - 2., y - 2., z + 2.]
                                } else {
                                    [x + 2., y + 4., z + 2.]
                                };
                                ai.look_at(entity, point)
                            }
                            6 | 7 => overlay.set_mob_overlay(
                                world,
                                entity,
                                if tag == 6 { "mark" } else { "" },
                            ),
                            _ => false,
                        }
                    })
                })
                .unwrap_or(false)
        });
        if ready {
            command.reply("living look probe ready");
        }
        i32::from(ready)
    }
}

moddedmc_api::export_mod!(Scene, id = "living_look_rig");
