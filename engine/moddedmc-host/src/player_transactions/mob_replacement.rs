//! Replacement of one checkpointed villager root and an optional staged debit.
use moddedmc_api::abi;
use pumpkin_data::entity::EntityPose;
use pumpkin_util::math::vector3::Vector3;

use super::{
    DropPlan, EntityBase, EntityRef, NbtCompound, PayloadKind, Str, Target, TransferEdit, Uuid,
    World, WorldRef, durable_actor_compare, hand_block_edit, menu_checkpoint, payload_tag,
    publication, saved_data, sync_give,
};

pub static TABLE: abi::MobReplacementV1 = abi::MobReplacementV1 {
    size: size_of::<abi::MobReplacementV1>(),
    replace,
};

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
unsafe extern "C" fn replace(
    world: WorldRef,
    source: EntityRef,
    snapshot: Str,
    spawn: *const abi::JournaledMobSpawn,
    release_job_site: bool,
    player: EntityRef,
    hand: abi::StackRef,
    expected_hand: Str,
    replacement_hand: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: all handles and descriptors are borrowed while this call runs.
    let (Some(world), Some(source), Some(spawn)) = (unsafe {
        (
            crate::content::world(world),
            crate::content::entity(source),
            spawn.as_ref(),
        )
    }) else {
        return false;
    };
    if snapshot.len == 0
        || snapshot.len > abi::MAX_STACK_BYTES
        || snapshot.ptr.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the snapshot was bounded above and is borrowed for the call.
    let Some(snapshot) = crate::content::read_nbt(unsafe { snapshot.bytes() }) else {
        return false;
    };
    let (Some(villager), Some(server)) = (source.get_mob(), world.server.upgrade()) else {
        return false;
    };
    let actor = source.get_entity();
    if crate::mobs::storage_kind(source) != Some("minecraft:villager")
        || !actor.is_alive()
        || actor.has_passengers()
        || actor.has_vehicle()
        || actor.pose.load() == EntityPose::Sleeping
        || actor.pos.load() != Vector3::new(spawn.position.0[0], spawn.position.0[1], spawn.position.0[2])
        || snapshot.get_uuid("UUID") != Some(actor.entity_uuid)
        || server.plugin_manager.has_handlers::<
            pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
        >()
    {
        return false;
    }
    let Some(output) = prepare_output(world, spawn) else {
        return false;
    };
    if output.target == Target::Publication(actor.entity_uuid) {
        return false;
    }
    let mut publications = vec![output];
    // SAFETY: presence and lifetime are provided by the enclosing synchronous ABI call.
    if let Some(archive) = unsafe { archive.as_ref() } {
        let Some(archive) = crate::block_output::archive_edit(archive) else {
            return false;
        };
        publications.push(archive);
    }
    let kind = PayloadKind::RemoveRoot(&snapshot);
    let committed = if player.is_null() {
        hand.is_null()
            && expected_hand.len == 0
            && replacement_hand.len == 0
            && durable_actor_compare(
                world,
                actor,
                kind,
                None,
                &[],
                None,
                Vec::new(),
                None,
                None,
                None,
                publications,
            )
            .is_some()
    } else {
        // SAFETY: a non-null player handle is borrowed for this ABI call.
        let Some(player) =
            (unsafe { crate::content::entity(player) }).and_then(EntityBase::get_player)
        else {
            return false;
        };
        let Some(staged) = crate::interaction::replacement_hand(player, world, hand) else {
            return false;
        };
        let Some(edit) = hand_block_edit(staged.slot, expected_hand, replacement_hand) else {
            return false;
        };
        let result = server
            .player_data_storage
            .with_transfer_save(player, |save| {
                if player.get_entity().is_removed()
                    || !std::ptr::eq(world, player.world().as_ref())
                    || !staged.matches(player, edit.slot, &edit.expected)
                {
                    return None;
                }
                durable_actor_compare(
                    world,
                    actor,
                    kind,
                    Some(player),
                    std::slice::from_ref(&edit),
                    None,
                    Vec::new(),
                    Some(save),
                    None,
                    None,
                    publications,
                )?;
                staged.mirror(edit.slot, &edit.replacement);
                Some(vec![edit])
            });
        sync_give(player, result)
    };
    if committed {
        actor.remove();
        crate::entities::release_villager_pois(villager, release_job_site);
    }
    committed
}

fn prepare_output(world: &World, spawn: &abi::JournaledMobSpawn) -> Option<TransferEdit> {
    let uuid = Uuid::from_bytes(spawn.uuid);
    if uuid.is_nil()
        || spawn.kind.len == 0
        || spawn.kind.len > 256
        || spawn.kind.ptr.is_null()
        || spawn.name.len > 64 * 1024
        || (spawn.name.len != 0 && spawn.name.ptr.is_null())
        || spawn.state.len == 0
        || !spawn.position.0.into_iter().all(f64::is_finite)
    {
        return None;
    }
    let [x, y, z] = spawn.position.0;
    let shared = crate::content::shared(world)?;
    let state = payload_tag(spawn.state)?;
    // SAFETY: the checked identifiers and name borrow the caller's buffers.
    let (kind, name) = unsafe { (spawn.kind.str(), spawn.name.bytes()) };
    let output = crate::mobs::create_with_uuid(kind, &shared, Vector3::new(x, y, z), uuid)?;
    if crate::mobs::registered_kind(output.as_ref()) != Some(kind) {
        return None;
    }
    output
        .get_mob()?
        .get_mob_entity()
        .set_persistence_required();
    let actor = output.get_entity();
    actor.set_custom_data("moddedmc", "state", state);
    if !name.is_empty() {
        actor.set_custom_name(serde_json::from_slice(name).ok()?);
    }
    let mut record = NbtCompound::new();
    output.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan {
        dimension: menu_checkpoint::dimension_key(world)?,
        record,
    })
}
