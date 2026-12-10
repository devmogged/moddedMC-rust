use std::sync::Arc;

use moddedmc_api::abi::{EntityRef, MAX_ENTITY_DATA_BYTES, Str, WorldRef};
use pumpkin_core::{
    entity::{Entity, EntityBase},
    server::Server,
    world::World,
};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
use pumpkin_world::SavedEntityUuidLocation;
use tokio::sync::MutexGuard;
use uuid::Uuid;

use super::{DATA_KEY, DATA_NAMESPACE, seated_carrier};
use crate::{
    content,
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Transfer,
            block::wait,
            passenger::{DismountLayout, DismountStorage, DismountTarget},
        },
    },
    saved_data::{self, TransferOutcome},
};

pub(super) unsafe extern "C" fn dismount_persistent(
    world: WorldRef,
    raw: EntityRef,
    passenger_id: i32,
    expected: Str,
) -> bool {
    if !content::in_world_tick(world) || expected.len > MAX_ENTITY_DATA_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the active world, actor, and payload for this call.
    let (Some(world), Some(actor)) = (unsafe { content::world(world) }, unsafe {
        content::entity(raw)
    }) else {
        return false;
    };
    let Some(vehicle) = seated_carrier(actor) else {
        return false;
    };
    let Some(rider) = world.get_entity_by_id(passenger_id) else {
        return false;
    };
    // SAFETY: the caller keeps the payload valid for reads of expected.len bytes for this call.
    let expected = unsafe { expected.bytes() };
    checkpoint(world, vehicle, &rider, expected).is_some()
}

fn checkpoint(
    world: &World,
    vehicle: &dyn EntityBase,
    rider: &Arc<dyn EntityBase>,
    expected: &[u8],
) -> Option<()> {
    checkpoint_with(world, vehicle, rider, expected, || {})
}

fn checkpoint_with(
    world: &World,
    vehicle: &dyn EntityBase,
    rider: &Arc<dyn EntityBase>,
    expected: &[u8],
    before_saved_lookup: impl FnOnce(),
) -> Option<()> {
    let actor = vehicle.get_entity();
    let passenger = rider.get_entity();
    let prepared = actor.checkpoint_dismount_plan(rider)?;
    if !actor.approve_checkpoint_dismount(passenger, prepared) {
        return None;
    }

    let server = world.server.upgrade()?;
    let worlds = server.worlds.load_full();
    let root = &world.level.level_folder.root_folder;
    let peers: Vec<_> = worlds
        .iter()
        .filter(|world| world.level.level_folder.root_folder == *root)
        .collect();
    let gates: Vec<_> = peers
        .iter()
        .map(|peer| peer.try_entity_checkpoint())
        .collect::<Option<_>>()?;
    let own = peers
        .iter()
        .position(|peer| std::ptr::eq(world, peer.as_ref()))?;
    let gate = &gates[own];
    let _vehicle_mutation = actor.try_checkpoint_mutation()?;
    let _passenger_mutation = passenger.try_checkpoint_mutation()?;
    if !std::ptr::eq(world, actor.world.load().as_ref())
        || !std::ptr::eq(world.get_entity_by_id(actor.entity_id)?.get_entity(), actor)
        || !Arc::ptr_eq(&world.get_entity_by_id(passenger.entity_id)?, rider)
        || actor.checkpoint_dismount_plan(rider)? != prepared
    {
        return None;
    }
    let Some(NbtTag::ByteArray(payload)) = actor.get_custom_data(DATA_NAMESPACE, DATA_KEY) else {
        return None;
    };
    if !payload
        .iter()
        .map(|byte| byte.cast_unsigned())
        .eq(expected.iter().copied())
    {
        return None;
    }

    before_saved_lookup();
    let source = actor.chunk_pos.load();
    let destination = BlockPos::floored_v(prepared.position).chunk_position();
    let saved = saved_entity_locations(&server, &peers, &gates, own, [actor, passenger], source)?;
    let source = [source.x, source.y];
    let target = DismountTarget {
        layout: DismountLayout::Saved {
            prior: saved[1].filter(|&pos| pos != source),
        },
        dimension: dimension_key(world)?,
        source,
        destination: [destination.x, destination.y],
        vehicle: actor.entity_uuid,
        passenger: passenger.entity_uuid,
    };

    if actor.checkpoint_dismount_plan(rider)? != prepared || !vehicle.saves_with_chunk() {
        return None;
    }
    let mut mounted = NbtCompound::new();
    vehicle.write_nbt(&mut mounted);
    let publish = || actor.publish_checkpoint_dismount(rider, prepared);
    let mut storage = DismountStorage {
        server: &server,
        world,
        gate,
        publish: Some(&publish),
    };
    let cart_pos = actor.pos.load();
    let mounted_pos =
        pumpkin_util::math::vector3::Vector3::new(cart_pos.x, passenger.pos.load().y, cart_pos.z);
    let kind = format!("minecraft:{}", passenger.entity_type.resource_name);
    let edit = storage.plan(
        target,
        &mounted,
        prepared.position,
        saved,
        &kind,
        mounted_pos,
    )?;
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![edit],
    };
    match saved_data::commit_transfer(&saved_data::world_save_path(world), &transfer, &mut storage)
    {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("native passenger dismount requires recovery")
        }
        TransferOutcome::Applied => Some(()),
    }
}

fn saved_entity_locations(
    server: &Server,
    peers: &[&Arc<World>],
    gates: &[MutexGuard<'_, ()>],
    own: usize,
    entities: [&Entity; 2],
    source: Vector2<i32>,
) -> Option<[Option<[i32; 2]>; 2]> {
    let mut saved = [None; 2];
    for (index, (peer, peer_gate)) in peers.iter().zip(gates).enumerate() {
        wait(server, peer.level.drain_entity_checkpoint_writes(peer_gate)).ok()?;
        for (slot, entity) in entities.into_iter().enumerate() {
            let id = entity.entity_uuid;
            let (live, dormant) = peer.entity_uuid_locations(id)?;
            let disk = match peer.level.unique_saved_entity_uuid_location(peer_gate, id) {
                SavedEntityUuidLocation::Unproven => return None,
                SavedEntityUuidLocation::Absent => None,
                SavedEntityUuidLocation::Unique(pos) => Some(pos),
            };
            let active = peer
                .level
                .dirty_active_entity_uuid_locations(peer_gate, id)?;
            if index != own {
                if !(live.is_empty() && disk.is_none() && dormant.is_empty() && active.is_empty()) {
                    return None;
                }
                continue;
            }
            if live.as_slice() != [entity.chunk_pos.load()] {
                return None;
            }
            if slot == 0 && disk.is_some_and(|pos| pos != source) {
                return None;
            }
            if dormant.iter().any(|pos| {
                slot == 0
                    || Some(*pos) != disk
                    || peer
                        .level
                        .get_entity_chunk_sync(pos)
                        .is_some_and(|chunk| chunk.live.load(std::sync::atomic::Ordering::Acquire))
            }) || active
                .iter()
                .any(|&pos| pos != source && (slot == 0 || Some(pos) != disk))
            {
                return None;
            }
            saved[slot] = disk.map(|pos| [pos.x, pos.y]);
        }
    }
    Some(saved)
}
