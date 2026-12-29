//! Vehicle and passenger admission, stable seat queries and mounted relocation.

use std::{
    ffi::c_void,
    sync::{Arc, PoisonError, atomic::Ordering},
};

use moddedmc_api::abi;
use pumpkin_core::entity::{Entity, EntityBase};
use pumpkin_protocol::{java::client::play::CCustomPayload, ser::NetworkWriteExt};
use pumpkin_util::math::position::BlockPos;

use crate::content::entity;

use super::finite;

/// Hops `has_indirect_passenger` follows before giving up on a malformed ride chain.
const MAX_RIDE_DEPTH: usize = 64;

pub unsafe extern "C" fn seat_occupant(raw: abi::EntityRef, index: usize) -> i32 {
    // SAFETY: the entity is live for the callback.
    let Some(vehicle) = (unsafe { entity(raw) }).map(EntityBase::get_entity) else {
        return -1;
    };
    if vehicle.is_removed() {
        return -1;
    }
    // Match the engine's passenger-then-seat lock order.
    let passengers = vehicle
        .passengers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    passengers
        .iter()
        .map(|rider| rider.get_entity())
        .find(|rider| !rider.is_removed() && vehicle.passenger_seat(rider.entity_id) == Some(index))
        .map_or(-1, |rider| rider.entity_id)
}

pub unsafe extern "C" fn controlling_passenger(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    (unsafe { entity(raw) })
        .filter(|vehicle| !vehicle.get_entity().is_removed())
        .and_then(EntityBase::get_controlling_passenger)
        .map_or(-1, |rider| rider.get_entity().entity_id)
}

pub unsafe extern "C" fn teleport_with_passengers(
    raw: abi::EntityRef,
    position: abi::Vec3,
    portal_particles: u8,
    context: *mut c_void,
    after_vehicle: unsafe extern "C" fn(*mut c_void, bool),
) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let (Some(vehicle), Some(position)) = (unsafe { entity(raw) }, finite(position)) else {
        return false;
    };
    let base = vehicle.get_entity();
    let origin = base.pos.load();
    let world = base.world.load_full();
    pumpkin_core::entity::teleport_with_passengers(vehicle, position, || {
        let mut payload = Vec::with_capacity(70);
        if payload.write_var_int(&base.entity_id.into()).is_ok() {
            for coordinate in [
                origin.x, origin.y, origin.z, position.x, position.y, position.z,
            ] {
                payload.extend_from_slice(&coordinate.to_be_bytes());
            }
            let dimensions = base.entity_dimension.load();
            for value in [
                base.yaw.load(),
                base.pitch.load(),
                dimensions.width,
                dimensions.height,
            ] {
                payload.extend_from_slice(&value.to_be_bytes());
            }
            payload.push(portal_particles);
            world.send_to_tracking_players(
                base,
                &CCustomPayload::new("moddedmc:entity_teleport", &payload),
            );
        }
        // SAFETY: the caller supplied a live context for this synchronous callback.
        unsafe { after_vehicle(context, base.is_silent()) };
    })
}

/// Vanilla `Entity.startRiding(vehicle, force)`. Pumpkin handles mount admission, events and
/// detaching the previous vehicle.
pub unsafe extern "C" fn start_riding(raw: abi::EntityRef, vehicle: i32, force: bool) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    start_riding_in_seat(base, vehicle, force, None)
}

pub fn start_riding_in_seat(
    base: &dyn EntityBase,
    vehicle: i32,
    force: bool,
    seat: Option<usize>,
) -> bool {
    start_riding_resolved(base, vehicle, None, force, seat)
}

/// Mount using the exact borrowed vehicle identity, not just its numeric id.
pub fn start_riding_in_exact_seat(
    base: &dyn EntityBase,
    vehicle: &Entity,
    force: bool,
    seat: usize,
) -> bool {
    start_riding_resolved(base, vehicle.entity_id, Some(vehicle), force, Some(seat))
}

fn start_riding_resolved(
    base: &dyn EntityBase,
    vehicle: i32,
    expected_vehicle: Option<&Entity>,
    force: bool,
    seat: Option<usize>,
) -> bool {
    let rider = base.get_entity();
    let world = rider.world.load();
    let (Some(rider_arc), Some(vehicle)) = (
        world.get_entity_by_id(rider.entity_id),
        world.get_entity_by_id(vehicle),
    ) else {
        return false;
    };
    let target = vehicle.get_entity();
    // The world index can have replaced either id since the callback borrowed
    // its entity. Reject that incarnation instead of mounting the replacement.
    if !std::ptr::eq(rider, rider_arc.get_entity())
        || expected_vehicle.is_some_and(|expected| !std::ptr::eq(expected, target))
        || rider.is_removed()
        || target.is_removed()
        || !Arc::ptr_eq(&world, &rider.world.load())
        || !Arc::ptr_eq(&world, &target.world.load())
    {
        return false;
    }
    let rides_target = |entity: &Entity| {
        entity
            .get_vehicle()
            .is_some_and(|current| std::ptr::eq(current.get_entity(), target))
    };
    if target.entity_id == rider.entity_id || rides_target(rider) {
        return false;
    }
    // Vanilla refuses a vehicle that already rides this entity, directly or further down.
    let mut below = target.get_vehicle();
    for _ in 0..MAX_RIDE_DEPTH {
        let Some(next) = below else { break };
        if next.get_entity().entity_id == rider.entity_id {
            return false;
        }
        below = next.get_entity().get_vehicle();
    }
    // Let native admission enforce each vehicle's actual capacity (for example,
    // two seats in an ordinary boat and one in a chest boat).
    if !force && rider.sneaking.load(Ordering::Relaxed) {
        return false;
    }
    target.add_passenger_in_seat(vehicle.clone(), rider_arc, force, seat) && rides_target(rider)
}

pub unsafe extern "C" fn stop_riding(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let rider = base.get_entity();
    let Some(vehicle) = rider.get_vehicle() else {
        return false;
    };
    vehicle.get_entity().remove_passenger(rider.entity_id);
    true
}

pub unsafe extern "C" fn launch_from_vehicle(
    rider: abi::EntityRef,
    vehicle: abi::EntityRef,
    position: abi::Vec3,
    velocity: abi::Vec3,
    spin_ticks: u8,
) -> bool {
    // SAFETY: both references are borrowed for this synchronous call.
    let (Some(rider), Some(vehicle), Some(position), Some(velocity)) = (
        unsafe { entity(rider) },
        unsafe { entity(vehicle) },
        finite(position),
        finite(velocity),
    ) else {
        return false;
    };
    let base = rider.get_entity();
    let vehicle = vehicle.get_entity();
    if !base.is_alive()
        || base.is_removed()
        || velocity.length_squared() > 16.0 * 16.0
        || (position - vehicle.pos.load()).length_squared() > 8.0 * 8.0
        || !base
            .get_vehicle()
            .is_some_and(|current| std::ptr::eq(current.get_entity(), vehicle))
        || base
            .world
            .load()
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return false;
    }
    vehicle.remove_passenger_before_teleport(base.entity_id);
    if base.get_vehicle().is_some() || base.is_removed() {
        return false;
    }
    base.set_pos(position);
    if spin_ticks != 0
        && let Some(player) = rider.get_player()
    {
        player.start_auto_spin_attack(
            i32::from(spin_ticks),
            0.0,
            pumpkin_data::item_stack::ItemStack::EMPTY.clone(),
            None,
        );
    }
    let _mutation = base.checkpoint_mutation();
    base.velocity.store(velocity);
    base.velocity_dirty.store(true, Ordering::Relaxed);
    base.mark_hurt();
    true
}

pub unsafe extern "C" fn vehicle(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }
        .and_then(|base| base.get_entity().get_vehicle())
        .map_or(0, |vehicle| vehicle.get_entity().entity_id)
}

pub unsafe extern "C" fn has_indirect_passenger(raw: abi::EntityRef, other: i32) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let mut pending = vec![(riders(base.get_entity()), 0)];
    while let Some((passengers, depth)) = pending.pop() {
        for passenger in passengers {
            let passenger = passenger.get_entity();
            if passenger.entity_id == other {
                return true;
            }
            if depth < MAX_RIDE_DEPTH {
                pending.push((riders(passenger), depth + 1));
            }
        }
    }
    false
}

fn riders(entity: &Entity) -> Vec<Arc<dyn EntityBase>> {
    entity
        .passengers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}
