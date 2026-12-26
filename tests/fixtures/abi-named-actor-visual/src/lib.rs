//! A harmless named marker. Only its synthetic visual phase changes on use.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    named_actor_presentation::{self, ActorPresentation, Material, Orientation, Visual},
    native_entity::{self, Event, Phase},
    projectile_world::{self, NamedProjectileCommands, ProjectileFactory},
};

const MARKER: &str = "abi_named_actor_visual:marker";
const LEGACY: &str = "abi_named_actor_visual:legacy";
static VISUALS: OnceLock<ActorPresentation> = OnceLock::new();
static LEGACY_VISUALS: OnceLock<NamedProjectileCommands> = OnceLock::new();

struct Fixture;

impl ProjectileFactory for Fixture {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        match kind {
            MARKER => Some(vec![0, 0]),
            LEGACY => Some(vec![255, 0]),
            _ => None,
        }
    }
}

fn profile(stage: u8) -> Option<Visual<'static>> {
    let (pose, orientation, material, argb) = match stage {
        0 => (
            "spawn",
            Orientation::WorldUpright,
            Material::Cutout,
            0xffff_cc88,
        ),
        1 => (
            "active",
            Orientation::WorldUpright,
            Material::Translucent,
            0x80ff_8040,
        ),
        2 => (
            "active",
            Orientation::Motion,
            Material::Translucent,
            0x40ff_8040,
        ),
        3 => (
            "fade",
            Orientation::WorldUpright,
            Material::Translucent,
            0x20ff_8040,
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

fn event(event: Event<'_>) -> bool {
    let Some(data) = event.actor.data() else {
        return false;
    };
    let [stage, checked] = data.as_slice() else {
        return false;
    };
    if *stage == 255 {
        if event.phase == Phase::Tick
            && !LEGACY_VISUALS
                .get()
                .is_some_and(|api| api.set_presentation(event.actor.entity, "legacy", None))
        {
            moddedmc_api::info("abi actor visual legacy refused");
            return false;
        }
        return true;
    }
    if *checked > 1 {
        return false;
    }
    match event.phase {
        Phase::Tick => {
            let (Some(api), Some(mut visual)) = (VISUALS.get(), profile(*stage)) else {
                return false;
            };
            if !api.set(event.actor.entity, &visual) {
                moddedmc_api::info("abi actor visual valid profile refused");
                event.actor.set_data(&[*stage, 2]);
                return false;
            }
            if *checked == 0 {
                visual.pose = "";
                let empty_refused = !api.set(event.actor.entity, &visual);
                visual.pose = "invalid";
                visual.material = Material::Cutout;
                visual.argb = 0x00ff_ffff;
                let alpha_refused = !api.set(event.actor.entity, &visual);
                let accepted = empty_refused && alpha_refused;
                if !accepted {
                    moddedmc_api::info("abi actor visual invalid profile accepted");
                }
                return event
                    .actor
                    .set_data(&[*stage, if accepted { 1 } else { 2 }]);
            }
            true
        }
        Phase::Used if event.player.is_some() && *checked == 1 && *stage < 3 => {
            event.actor.set_data(&[*stage + 1, 1])
        }
        _ => true,
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        native_entity::require()?;
        projectile_world::require_named_commands()?;
        named_actor_presentation::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let missing = |_| RegistrationError::InvalidDefinition;
        let named = projectile_world::require_named_commands().map_err(missing)?;
        VISUALS
            .set(named_actor_presentation::require().map_err(missing)?)
            .map_err(|_| RegistrationError::DuplicateId)?;
        LEGACY_VISUALS
            .set(named)
            .map_err(|_| RegistrationError::DuplicateId)?;
        native_entity::require()
            .map_err(missing)?
            .register(registry, event)?;
        for kind in [MARKER, LEGACY] {
            named.register::<Self>(registry, kind, 0.6, 1.0)?;
        }
        moddedmc_api::info("abi named actor visual ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_named_actor_visual");
