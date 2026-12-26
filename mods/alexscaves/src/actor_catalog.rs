//! Native identities and collision dimensions for nonliving entities in 2.0.2.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, native_entity,
    projectile_world::{self, ProjectileFactory, Summon},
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
        Some(if kind == crate::mine_guardian::ANCHOR {
            crate::mine_guardian::anchor_payload(None)
        } else {
            kind.as_bytes().to_vec()
        })
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        if kind == crate::mine_guardian::ANCHOR {
            Some(crate::mine_guardian::anchor_payload(
                summon.uuid("GuardianUUID"),
            ))
        } else {
            Self::default_payload(kind, summon.position())
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?;
    projectile_world::require_named()?;
    projectile_world::require_named_actors()?;
    crate::spears::require()?;
    crate::extinction_spear::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let actors = native_entity::require().map_err(missing)?;
    let types = projectile_world::require_named().map_err(missing)?;
    let physical = projectile_world::require_named_actors().map_err(missing)?;
    let catalog: Vec<Definition> = serde_json::from_str(include_str!("actor_catalog_2_0_2.json"))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let tephra_supported = crate::tephra::enable_support();
    let kind = actors.register(registry, |event| {
        if crate::submarine::actor_event(&event) {
            return true;
        }
        if crate::quarry::actor_event(&event) {
            return true;
        }
        if crate::nucleeper::blast::actor_event(&event) {
            return false;
        }
        if crate::nuclear_bomb::actor_event(&event) {
            return false;
        }
        if crate::melted_caramel::actor_event(&event) {
            return false;
        }
        if crate::brainiac::barrel_projectile::actor_event(&event) {
            return false;
        }
        if crate::gumbeeper::actor_event(&event) {
            return false;
        }
        if crate::gum_worm::actor_event(&event) {
            return false;
        }
        if crate::candy_cane_hook::actor_event(&event) {
            return false;
        }
        if crate::sugar_staff::actor_event(&event) {
            return false;
        }
        if crate::desolate_dagger::actor_event(&event) {
            return false;
        }
        if crate::galena_gauntlet::actor_event(&event) {
            return false;
        }
        if crate::dreadbow::actor_event(&event) {
            return false;
        }
        if crate::spears::actor_event(&event) {
            return false;
        }
        if crate::extinction_spear::actor_event(&event) || crate::tephra::actor_event(&event) {
            return false;
        }
        if crate::relicheirus::actor_event(&event) || crate::atlatitan::stomp::actor_event(&event) {
            return false;
        }
        crate::mine_guardian::actor_event(&event);
        crate::abyssal_waves::actor_event(&event);
        crate::abyssal_water_bolt::actor_event(&event)
    })?;
    crate::submarine::register_kind(kind)?;
    crate::relicheirus::register_kind(kind)?;
    crate::atlatitan::stomp::register_kind(kind)?;
    crate::spears::register_kind(kind)?;
    crate::galena_gauntlet::register_kind(kind)?;
    crate::quarry::register(registry, kind)?;
    for definition in catalog {
        if definition.id == crate::desolate_dagger::ID {
            projectile_world::require_named()
                .map_err(missing)?
                .register::<crate::desolate_dagger::Factory>(
                    registry,
                    &definition.id,
                    definition.width,
                    definition.height,
                )?;
            continue;
        }
        if definition.id == crate::dreadbow::PROJECTILE {
            projectile_world::require_named_commands()
                .map_err(missing)?
                .register::<crate::dreadbow::Factory>(
                    registry,
                    &definition.id,
                    definition.width,
                    definition.height,
                )?;
            continue;
        }
        if tephra_supported && definition.id == crate::tephra::ID {
            projectile_world::require_named_commands()
                .map_err(missing)?
                .register::<crate::tephra::Factory>(
                    registry,
                    &definition.id,
                    definition.width,
                    definition.height,
                )?;
            continue;
        }
        if definition.id == crate::extinction_spear::SPIRIT {
            projectile_world::require_named_commands()
                .map_err(missing)?
                .register::<crate::extinction_spear::Factory>(
                    registry,
                    &definition.id,
                    definition.width,
                    definition.height,
                )?;
            continue;
        }
        if crate::spears::Kind::of(&definition.id).is_some() {
            projectile_world::require_named_commands()
                .map_err(missing)?
                .register::<crate::spears::Factory>(
                    registry,
                    &definition.id,
                    definition.width,
                    definition.height,
                )?;
            continue;
        }
        if definition.id == crate::relicheirus::FALLING_TREE {
            types.register::<crate::relicheirus::TreeFactory>(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
            continue;
        }
        if definition.id == crate::atlatitan::stomp::ID {
            types.register::<crate::atlatitan::stomp::Factory>(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
            continue;
        }
        if definition.id == crate::mine_guardian::ANCHOR {
            physical.register_physical::<Spawn>(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
            continue;
        }
        if definition.id == crate::nucleeper::blast::ID {
            crate::nucleeper::blast::register(registry, definition.width, definition.height)?;
            continue;
        }
        if definition.id == crate::nuclear_bomb::ID {
            crate::nuclear_bomb::register(registry, definition.width, definition.height)?;
            continue;
        }
        if definition.id == crate::submarine::ID {
            continue;
        }
        if definition.id == crate::quarry::SMASHER {
            continue;
        }
        if definition.id == crate::abyssal_waves::ID {
            crate::abyssal_waves::register(registry, definition.width, definition.height)?;
            continue;
        }
        if definition.id == crate::brainiac::barrel_projectile::ID
            && crate::brainiac::barrel_projectile::configure(
                registry,
                definition.width,
                definition.height,
            )?
        {
            continue;
        }
        if definition.id == crate::gumbeeper::BALL {
            crate::gumbeeper::register_actor(registry, definition.width, definition.height)?;
            continue;
        }
        if definition.id == crate::gum_worm::SEGMENT {
            physical.register_physical::<crate::gum_worm::SegmentFactory>(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
            continue;
        }
        if definition.id == crate::candy_cane_hook::ID {
            types.register::<crate::candy_cane_hook::Factory>(
                registry,
                &definition.id,
                definition.width,
                definition.height,
            )?;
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
