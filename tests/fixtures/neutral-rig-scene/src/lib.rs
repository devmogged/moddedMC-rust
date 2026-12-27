//! Neutral opt-in client fixture. Only named visual state changes; no damage or movement hooks.
use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, Mob, MobPart},
    named_actor_presentation::{self, ActorPresentation, Material, Orientation, Visual},
    native_entity::{self, Event, Phase},
    projectile_world::{self, NamedProjectileCommands, ProjectileFactory},
};

const RIGGED: &str = "neutral_rig_scene:rigged";
const PLAIN: &str = "neutral_rig_scene:plain";
const MARKER: &str = "neutral_rig_scene:marker";
const LEGACY: &str = "neutral_rig_scene:legacy";
const LIVING: [(u128, &str); 3] = [(27091, RIGGED), (27092, RIGGED), (27093, PLAIN)];

static VISUALS: OnceLock<ActorPresentation> = OnceLock::new();
static LEGACY_VISUALS: OnceLock<NamedProjectileCommands> = OnceLock::new();

struct Scene;

// No AI, targeting, flight or combat logic: the named Interaction carrier is a display marker.
impl ProjectileFactory for Scene {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        match kind {
            MARKER => Some(vec![0]),
            LEGACY => Some(vec![255]),
            _ => None,
        }
    }
}

fn publish_living(world: World<'_>, entity: Entity<'_>) -> bool {
    let Ok(presentation) = mobs::require_presentation() else {
        return false;
    };
    let parts = [
        MobPart {
            scale: [1.0, 0.5, 1.0],
            ..MobPart::new("scale_bone")
        },
        MobPart {
            rotation: [0.0, 0.125, 0.0],
            ..MobPart::new("idle_constant")
        },
    ];
    presentation.set(world, entity, "hold", "") && presentation.set_parts(world, entity, &parts)
}

fn profile(stage: u8) -> Option<Visual<'static>> {
    let (pose, orientation, material, argb) = match stage {
        0 => (
            "display",
            Orientation::Motion,
            Material::Cutout,
            0xffff_cc88,
        ),
        1 => (
            "display",
            Orientation::WorldUpright,
            Material::Cutout,
            0xffff_cc88,
        ),
        2 => (
            "turned",
            Orientation::WorldUpright,
            Material::Cutout,
            0xffff_cc88,
        ),
        3 => (
            "turned",
            Orientation::WorldUpright,
            Material::Translucent,
            0x80ff_cc88,
        ),
        4 => (
            "turned",
            Orientation::WorldUpright,
            Material::Translucent,
            0x20ff_cc88,
        ),
        _ => return None,
    };
    Some(Visual {
        pose,
        variant: "neutral",
        fallback: None,
        orientation,
        material,
        argb,
    })
}

fn actor_event(event: Event<'_>) -> bool {
    let Some(data) = event.actor.data() else {
        return false;
    };
    let [stage] = data.as_slice() else {
        return false;
    };
    if *stage == 255 {
        return event.phase != Phase::Tick
            || LEGACY_VISUALS
                .get()
                .is_some_and(|api| api.set_presentation(event.actor.entity, "legacy", None));
    }
    if *stage > 4 {
        return false;
    }
    match event.phase {
        Phase::Tick => {
            let (Some(api), Some(visual)) = (VISUALS.get(), profile(*stage)) else {
                return false;
            };
            api.set(event.actor.entity, &visual)
        }
        Phase::Used if event.player.is_some() && *stage < 4 => event.actor.set_data(&[*stage + 1]),
        _ => true,
    }
}

impl Mod for Scene {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Movement)?;
        mobs::require()?;
        mobs::require_presentation()?.require_parts()?;
        native_entity::require()?;
        projectile_world::require_named_commands()?;
        named_actor_presentation::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let missing = |_| RegistrationError::InvalidDefinition;
        let mobs = mobs::require().map_err(missing)?;
        for kind in [RIGGED, PLAIN] {
            mobs.add_mob(
                registry,
                &Mob {
                    id: kind,
                    carrier: "minecraft:pig",
                    attributes: &[],
                },
            )?;
        }
        let named = projectile_world::require_named_commands().map_err(missing)?;
        VISUALS
            .set(named_actor_presentation::require().map_err(missing)?)
            .map_err(|_| RegistrationError::DuplicateId)?;
        LEGACY_VISUALS
            .set(named)
            .map_err(|_| RegistrationError::DuplicateId)?;
        native_entity::require()
            .map_err(missing)?
            .register(registry, actor_event)?;
        for kind in [MARKER, LEGACY] {
            named.register::<Self>(registry, kind, 0.6, 1.0)?;
        }
        registry.add_command(
            "neutral_rig_scene_hold",
            "Reapply the synthetic living poses",
            0,
        )?;
        moddedmc_api::info("neutral rig scene registered");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != 0 {
            return 0;
        }
        let (Ok(content), Ok(mobs), Ok(entities)) =
            (content::require(), mobs::require(), entities::require())
        else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let ready = LIVING.into_iter().all(|(uuid, kind)| {
            mobs.by_uuid(world, &uuid.to_be_bytes())
                .and_then(|id| {
                    entities.with_entity(world, id, |entity| {
                        mobs.kind(entity) == Some(kind) && publish_living(world, entity)
                    })
                })
                .unwrap_or(false)
        });
        if ready {
            command.reply("neutral living rig poses ready");
        }
        i32::from(ready)
    }
}

moddedmc_api::export_mod!(Scene, id = "neutral_rig_scene");
