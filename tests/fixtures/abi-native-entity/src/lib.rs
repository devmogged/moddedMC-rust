use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    BlockDef, BlockEntityDef, Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::{MultipartRegion, Pos},
    content::{self, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mobs::{self, AttributeModifiers, AttributeOperation, MobsExtension, ProjectileContact},
    native_entity::{
        self, Actor, ActorKind, Actors, DamageEvent, Event, Model, Phase, SleepingVisual, Spawn,
    },
};
use serde::{Deserialize, Serialize};
mod actor_prediction;
mod item_interpolation;

static ACTORS: OnceLock<Actors> = OnceLock::new();
static MODIFIERS: OnceLock<AttributeModifiers> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
static TICK_REPORTED: AtomicBool = AtomicBool::new(false);
const TOKEN: &str = "abi_native_entity:token";
const COMBAT_DATA: &[u8] = b"combat";
const NEAR: [u8; 16] = *b"combat-fixture-1";
const FAR: [u8; 16] = *b"combat-fixture-2";

fn combat_damage(event: DamageEvent<'_>) -> bool {
    let (Some(actors), Some(source), Some(cause)) = (ACTORS.get(), event.source, event.cause)
    else {
        return false;
    };
    if actors.data(event.actor).as_deref() != Some(COMBAT_DATA)
        || event.amount != 7.0
        || source.id() == cause.id()
        || event.message_id != "thrown"
    {
        return false;
    }
    moddedmc_api::info("abi_actor_combat attributed damage");
    event.actor.discard()
}

fn combat_lifecycle(event: Event<'_>) -> bool {
    if event.phase == Phase::Loaded {
        let Ok(mobs) = mobs::require() else {
            return false;
        };
        let published = mobs.set_multipart_regions(
            event.actor.entity,
            &[
                MultipartRegion {
                    min: [1.0, 1.0, -0.4],
                    max: [1.5, 2.0, 0.4],
                    damage_multiplier: 1.0,
                },
                MultipartRegion {
                    min: [0.0, 1.0, -0.4],
                    max: [0.5, 2.0, 0.4],
                    damage_multiplier: 1.0,
                },
            ],
        );
        if published {
            moddedmc_api::info(if event.actor.uuid == NEAR {
                "abi_actor_combat near ready"
            } else {
                "abi_actor_combat far ready"
            });
        }
        return published;
    }
    if event.phase == Phase::Removed {
        moddedmc_api::info(if event.actor.uuid == NEAR {
            "abi_actor_combat near removed"
        } else {
            "abi_actor_combat far removed"
        });
    }
    true
}

fn combat_command(
    tag: u64,
    player: &moddedmc_api::Player<'_>,
    actors: Actors,
    kind: ActorKind,
) -> bool {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    player.with_entity_context(|world, owner| {
        if tag == 2 {
            return [(NEAR, 1029.5), (FAR, 1033.5)]
                .into_iter()
                .all(|(uuid, x)| {
                    actors.spawn(
                        &world,
                        kind,
                        &Spawn {
                            uuid,
                            position: [x, 300.0, 1025.5],
                            width: 0.8,
                            height: 0.6,
                            physics: false,
                            data: COMBAT_DATA,
                        },
                    )
                });
        }
        let velocity = [10.0, 0.0, 0.0];
        let Some(id) = mobs.spawn_controlled_projectile(
            world,
            "minecraft:snowball",
            owner.id(),
            [1025.5, 301.5, 1025.5],
            velocity,
        ) else {
            return false;
        };
        entities.with_entity(world, id, |projectile| {
            let contact =
                mobs.step_controlled_projectile_contact(projectile, velocity, true, |candidate| {
                    actors.data(candidate).as_deref() == Some(COMBAT_DATA)
                });
            let ok = match contact {
                Some(ProjectileContact::Entity {
                    target,
                    region: Some(1),
                    multiplier: 1.0,
                    ..
                }) if tag == 3 => {
                    entities.with_entity(world, target, |target| {
                        if mobs.uuid(target) != Some(NEAR) {
                            return false;
                        }
                        moddedmc_api::info("abi_actor_combat nearest region 1");
                        mobs.hurt_from(target, projectile, owner, "minecraft:thrown", 7.0)
                            == Some(true)
                    }) == Some(true)
                }
                Some(ProjectileContact::Block {
                    position,
                    block:
                        Some(Pos {
                            x: 1027,
                            y: 301,
                            z: 1025,
                        }),
                }) if tag == 4 => {
                    let dispatched =
                        world.mob_explosion_from(owner, position, 3.0, false) == Some(true);
                    if dispatched {
                        moddedmc_api::info("abi_actor_combat block explosion dispatched");
                    }
                    dispatched
                }
                _ => false,
            };
            projectile.discard();
            ok
        }) == Some(true)
    }) == Some(true)
}

#[derive(Serialize)]
struct SavedStack {
    id: &'static str,
    count: i32,
}

#[derive(Deserialize)]
struct HeldStack {
    id: String,
}

fn use_actor(event: &mut UseMob<'_>) -> UseResult {
    if let Some(result) = actor_prediction::use_actor(event, ACTORS.get().copied()) {
        return result;
    }
    let Some(held) = event
        .stack
        .read()
        .and_then(|data| fastnbt::from_bytes::<HeldStack>(&data).ok())
    else {
        return UseResult::Pass;
    };
    if held.id != "minecraft:red_dye" {
        return UseResult::Pass;
    }
    let (Some(actors), Some(actor)) = (ACTORS.get(), event.mob) else {
        return UseResult::Fail;
    };
    let Some(data) = actors.data(actor) else {
        return UseResult::Fail;
    };
    if data.first() != Some(&0) || !actors.set_data(actor, &data) {
        return UseResult::Fail;
    }
    moddedmc_api::info(&format!(
        "abi_native_entity dye main={} creative={} count={}",
        event.main_hand,
        event.creative,
        event.stack.count()
    ));
    if !event.creative {
        event.stack.shrink(1);
    }
    UseResult::Success
}

fn show(actor: Actor<'_>, data: &[u8], model: Model) -> bool {
    let helmet = fastnbt::to_bytes(&SavedStack {
        id: "minecraft:iron_helmet",
        count: 1,
    })
    .expect("encode the fixture equipment");
    let mut equipment = [None; 6];
    equipment[5] = Some(helmet.as_slice());
    actor.show_sleeping(&SleepingVisual {
        model,
        yaw: 0.0,
        offset: [f64::from(data[1]) * 2.0, 0.0, 0.0],
        profile: Some(&data[2..]),
        equipment,
    })
}

fn lifecycle(event: Event<'_>) -> bool {
    let Some(mut data) = event.actor.data() else {
        return false;
    };
    if let Some(result) = actor_prediction::lifecycle(&event, &data) {
        return result;
    }
    if data == COMBAT_DATA {
        return combat_lifecycle(event);
    }
    let [count, _, ..] = data.as_slice() else {
        return false;
    };
    let count = *count;
    match event.phase {
        Phase::Loaded => {
            moddedmc_api::info(&format!("abi_native_entity loaded {count}"));
            let model = if count < 2 {
                Model::Player
            } else {
                Model::Skeleton
            };
            return show(event.actor, &data, model);
        }
        Phase::Unloaded => moddedmc_api::info(&format!("abi_native_entity unloaded {count}")),
        Phase::Removed => moddedmc_api::info(&format!("abi_native_entity removed {count}")),
        Phase::Used => {
            let Some(player) = event
                .player
                .as_ref()
                .filter(|player| player.name() == "tester")
            else {
                return false;
            };
            let count = count.saturating_add(1);
            data[0] = count;
            if !event.actor.set_data(&data) {
                return false;
            }
            moddedmc_api::info(&format!("abi_native_entity used {count}"));
            if count == 1 {
                return player.give_block(TOKEN);
            }
            if count == 2 {
                return show(event.actor, &data, Model::Skeleton);
            }
            if count == 3 {
                let removed = event.actor.entity.discard();
                if removed {
                    moddedmc_api::info("abi_native_entity discard returned");
                }
                return removed;
            }
        }
        Phase::Tick => {
            if !TICK_REPORTED.swap(true, Ordering::Relaxed) {
                moddedmc_api::info("abi_native_entity tick");
            }
        }
    }
    true
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
        let _ = MODIFIERS.set(mobs::require_attribute_modifiers()?);
        let actors = native_entity::require()?;
        actors.require_visual()?;
        actors.require_combat()?;
        actors.require_empty_hand_prediction()?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::ControlledProjectiles)?;
        mobs.require_extension(MobsExtension::MultipartRegions)?;
        mobs.require_extension(MobsExtension::ControlledProjectileContact)?;
        content::require()?.require_extension(WorldExtension::MobExplosion)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::ActorUse)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        let _ = ACTORS.set(actors);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let actors = ACTORS.get().expect("actors required in start");
        let _ = KIND.set(actors.register(registry, lifecycle)?);
        actors.on_damage(registry, combat_damage)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_actor(registry, use_actor)?;
        registry.add_block_entity(BlockEntityDef {
            id: TOKEN.into(),
            state_version: 1,
            initial_state: Vec::new(),
            tick_interval: None,
        })?;
        registry.add_block(BlockDef {
            id: TOKEN.into(),
            display_name: "Actor Test Token".into(),
            stand_in: "minecraft:barrel".into(),
            block_entity: TOKEN.into(),
        })?;
        registry.add_command("abi_actor_spawn", "Spawn a saved test actor", 0)?;
        registry.add_command(
            "abi_actor_boundary",
            "Spawn a visual across a chunk edge",
            1,
        )?;
        registry.add_command("abi_attribute_add", "Apply named movement modifiers", 2)?;
        registry.add_command(
            "abi_attribute_remove",
            "Remove the named movement modifier",
            3,
        )?;
        registry.add_command("abi_attribute_read", "Read effective movement speed", 4)?;
        registry.add_command(
            "abi_actor_combat_spawn",
            "Spawn two multipart test actors",
            5,
        )?;
        registry.add_command(
            "abi_actor_combat_hit",
            "Hit the nearest exact actor region",
            6,
        )?;
        registry.add_command(
            "abi_actor_combat_block",
            "Resolve a terrain contact and blast",
            7,
        )?;
        registry.add_command(
            "abi_item_display_spawn",
            "Spawn a transient item display",
            8,
        )?;
        registry.add_command(
            "abi_item_display_update",
            "Update a transient item display",
            9,
        )?;
        registry.add_command("abi_item_display_remove", "Remove the test display", 10)?;
        registry.add_command(
            "abi_actor_prediction_spawn",
            "Spawn prediction controls",
            11,
        )?;
        registry.add_command(
            "abi_item_display_alternative",
            "Spawn an item display with an alternate pose",
            12,
        )?;
        moddedmc_api::info("abi_native_entity ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 11 {
            return i32::from(actor_prediction::spawn(
                command,
                ACTORS.get().copied(),
                KIND.get().copied(),
            ));
        }
        if (8..=10).contains(&tag) || tag == 12 {
            return item_interpolation::command(tag, command);
        }
        if (2..=4).contains(&tag) {
            let (Some(player), Some(&modifiers)) = (command.player, MODIFIERS.get()) else {
                return 0;
            };
            let result = player.with_entity_context(|_, entity| {
                let attribute = "minecraft:movement_speed";
                let id = "abi_native_entity:boots";
                let applied = match tag {
                    2 => {
                        modifiers.set(
                            entity,
                            attribute,
                            id,
                            0.1,
                            AttributeOperation::AddValue,
                            true,
                        ) && modifiers.set(
                            entity,
                            attribute,
                            id,
                            0.1,
                            AttributeOperation::AddValue,
                            true,
                        ) && modifiers.set(
                            entity,
                            attribute,
                            "abi_native_entity:transient",
                            0.05,
                            AttributeOperation::AddValue,
                            false,
                        ) && !modifiers.set(
                            entity,
                            attribute,
                            id,
                            f64::NAN,
                            AttributeOperation::AddValue,
                            true,
                        ) && modifiers.set(
                            entity,
                            "minecraft:attack_damage",
                            id,
                            2.0,
                            AttributeOperation::AddValue,
                            true,
                        )
                    }
                    3 => {
                        modifiers.remove(entity, attribute, id)
                            && modifiers.remove(entity, attribute, id)
                            && modifiers.remove(entity, "minecraft:attack_damage", id)
                    }
                    4 => true,
                    _ => false,
                };
                if let Some(speed) = entity.attribute_value(attribute).filter(|_| applied) {
                    moddedmc_api::info(&format!("abi_attribute stage={tag} speed={speed:.2}"));
                    true
                } else {
                    false
                }
            });
            return i32::from(result == Some(true));
        }
        let (Some(player), Some(&actors), Some(&kind)) = (command.player, ACTORS.get(), KIND.get())
        else {
            return 0;
        };
        if tag >= 2 {
            return i32::from(combat_command(tag - 3, &player, actors, kind));
        }
        let Some(profile) = actors.player_profile(&player) else {
            return 0;
        };
        let edge = tag == 1;
        let mut initial = vec![0, u8::from(edge)];
        initial.extend(profile);
        let spec = Spawn {
            uuid: if edge {
                *b"abcdfixture-0002"
            } else {
                *b"abcdfixture-0001"
            },
            position: [if edge { 1039.5 } else { 1025.5 }, 300.0, 1025.5],
            width: 1.4,
            height: 0.45,
            physics: false,
            data: &initial,
        };
        let spawned = player.with_entity_context(|world, _| actors.spawn(&world, kind, &spec));
        if spawned == Some(false) {
            moddedmc_api::info("abi_native_entity spawn rejected");
        }
        i32::from(spawned == Some(true))
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_native_entity");
