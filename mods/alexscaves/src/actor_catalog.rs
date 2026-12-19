//! Native identities and collision dimensions for nonliving entities in 2.0.2.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, native_entity,
    projectile_world::{self, ProjectileFactory},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Definition {
    id: String,
    width: f32,
    height: f32,
}

struct Spawn;

impl ProjectileFactory for Spawn {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        Some(kind.as_bytes().to_vec())
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?;
    projectile_world::require_named()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let actors = native_entity::require().map_err(missing)?;
    let types = projectile_world::require_named().map_err(missing)?;
    let catalog: Vec<Definition> = serde_json::from_str(include_str!("actor_catalog_2_0_2.json"))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let kind = actors.register(registry, |event| {
        if crate::submarine::actor_event(&event) {
            return true;
        }
        if crate::melted_caramel::actor_event(&event) {
            return false;
        }
        if crate::sugar_staff::actor_event(&event) {
            return false;
        }
        crate::abyssal_waves::actor_event(&event);
        crate::abyssal_water_bolt::actor_event(&event)
    })?;
    crate::submarine::register_kind(kind)?;
    for definition in catalog {
        if definition.id == crate::submarine::ID {
            continue;
        }
        if definition.id == crate::abyssal_waves::ID {
            crate::abyssal_waves::register(registry, definition.width, definition.height)?;
            continue;
        }
        if definition.id == crate::melted_caramel::ID {
            crate::melted_caramel::register(registry, definition.width, definition.height)?;
            continue;
        }
        if matches!(
            definition.id.as_str(),
            crate::sugar_staff::HEX | crate::sugar_staff::PEPPERMINT
        ) {
            crate::sugar_staff::register_actor(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
            continue;
        }
        types.register::<Spawn>(
            registry,
            &definition.id,
            definition.width,
            definition.height,
        )?;
    }
    Ok(())
}
