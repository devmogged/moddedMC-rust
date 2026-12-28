use std::{
    hash::{BuildHasher, Hasher, RandomState},
    sync::OnceLock,
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
};

use crate::{
    annihilation_bottle, dune_bomb, flame_drifter, fractured_apostle::dagger, hovering_hurricane,
    overgrown_colossus, shulker_mimic, terrain_attacks,
};

static ACTORS: OnceLock<Actors> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ACTORS.set(native_entity::require()?);
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actors = ACTORS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(actors.register(registry, dispatch)?);
    Ok(())
}

pub fn spawn(world: World<'_>, settings: &Spawn<'_>) -> bool {
    let (Some(actors), Some(kind)) = (ACTORS.get(), KIND.get()) else {
        return false;
    };
    actors.spawn(&world, *kind, settings)
}

pub fn uuid() -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<8>().0 {
        chunk.copy_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    bytes
}

fn dispatch(event: Event<'_>) -> bool {
    if let Some(data) = event.actor.data() {
        if data.starts_with(annihilation_bottle::PAYLOAD) {
            return annihilation_bottle::event(event, data);
        }
        if data.starts_with(overgrown_colossus::waves::PAYLOAD) {
            return overgrown_colossus::waves::tick(event, &data);
        }
        if data.starts_with(flame_drifter::orbs::PAYLOAD) {
            return flame_drifter::orbs::tick(event, &data);
        }
        if data.starts_with(dagger::PAYLOAD) {
            return dagger::tick(event, &data);
        }
        if data.starts_with(dune_bomb::PAYLOAD) {
            return dune_bomb::tick(event, &data);
        }
        if data.starts_with(terrain_attacks::PAYLOAD) {
            return terrain_attacks::tick(event, &data);
        }
        if data.starts_with(shulker_mimic::bullets::PAYLOAD) {
            return shulker_mimic::bullets::tick(event, &data);
        }
        if data.starts_with(hovering_hurricane::PAYLOAD) {
            return hovering_hurricane::tick_tornado(event, &data);
        }
    }
    if event.phase == Phase::Tick {
        event.actor.entity.discard();
    }
    false
}
