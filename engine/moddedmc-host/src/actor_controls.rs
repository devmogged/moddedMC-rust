use std::sync::{Arc, atomic::Ordering};

use moddedmc_api::abi::{self, EntityRef};
use pumpkin_core::entity::{EntityBase, interaction::InteractionEntity};

pub static CONTROLS: abi::ActorControlsV1 = abi::ActorControlsV1 {
    size: size_of::<abi::ActorControlsV1>(),
    submit,
    input,
};

fn valid_rider(carrier: &InteractionEntity, rider: &dyn EntityBase) -> bool {
    let entity = rider.get_entity();
    !entity.is_removed()
        && (rider.get_player().is_some() || rider.get_living_entity().is_some())
        && Arc::ptr_eq(&entity.world.load(), &carrier.entity.world.load())
        && entity
            .get_vehicle()
            .is_some_and(|vehicle| vehicle.get_entity().entity_id == carrier.entity.entity_id)
}

unsafe extern "C" fn submit(actor: EntityRef, rider: EntityRef, keys: i32) -> bool {
    const VALID: i32 = abi::PLAYER_INPUT_FORWARD
        | abi::PLAYER_INPUT_BACKWARD
        | abi::PLAYER_INPUT_LEFT
        | abi::PLAYER_INPUT_RIGHT
        | abi::PLAYER_INPUT_JUMP
        | abi::PLAYER_INPUT_SNEAK
        | abi::PLAYER_INPUT_SPRINT;
    // SAFETY: both entities are borrowed for the call.
    let (Some(carrier), Some(rider)) = (
        unsafe { crate::content::entity(actor) }.and_then(crate::actor_leashes::actor),
        unsafe { crate::content::entity(rider) },
    ) else {
        return false;
    };
    if keys & !VALID != 0 || rider.get_player().is_some() || !valid_rider(carrier, rider) {
        return false;
    }
    carrier.set_rider_input(rider.get_entity().entity_id, keys);
    true
}

unsafe extern "C" fn input(actor: EntityRef, rider: EntityRef) -> i32 {
    // SAFETY: both entities are borrowed for the call.
    let (Some(carrier), Some(rider)) = (
        unsafe { crate::content::entity(actor) }.and_then(crate::actor_leashes::actor),
        unsafe { crate::content::entity(rider) },
    ) else {
        return -1;
    };
    if !valid_rider(carrier, rider) {
        return -1;
    }
    if let Some(player) = rider.get_player() {
        return i32::from(player.last_input.load(Ordering::Relaxed).cast_unsigned());
    }
    carrier
        .rider_input(rider.get_entity().entity_id)
        .unwrap_or(-1)
}
