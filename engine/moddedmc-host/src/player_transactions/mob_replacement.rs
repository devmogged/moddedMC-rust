//! Replacement of one checkpointed native mob root and an optional staged debit.
use moddedmc_api::abi;
use pumpkin_data::entity::EntityPose;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::math::vector3::Vector3;

use super::{
    DropPlan, EntityBase, EntityRef, NbtCompound, PayloadKind, Str, Target, TransferEdit, Uuid,
    World, WorldRef, durable_actor_compare, hand_block_edit, menu_checkpoint, payload_tag,
    publication, saved_data, sync_give,
};

pub static TABLE: abi::MobReplacementV1 = abi::MobReplacementV1 {
    size: size_of::<abi::MobReplacementV1>(),
    replace,
    restore,
    purchase,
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
    additional_debit: u32,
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
    let (Some(mob), Some(server)) = (source.get_mob(), world.server.upgrade()) else {
        return false;
    };
    let actor = source.get_entity();
    if !crate::mobs::replacement_root(source)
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
            && additional_debit == 0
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
                let slot = edit.slot;
                let image = super::Image::from_nbt(player.gameprofile.id, &save.nbt)?;
                let edits = super::extend_hand_debit(&image, edit, additional_debit)?;
                durable_actor_compare(
                    world,
                    actor,
                    kind,
                    Some(player),
                    &edits,
                    None,
                    Vec::new(),
                    Some(save),
                    None,
                    None,
                    publications,
                )?;
                staged.mirror(slot, &edits.first()?.replacement);
                Some(edits)
            });
        sync_give(player, result)
    };
    if committed {
        actor.remove();
        if crate::mobs::storage_kind(source) == Some("minecraft:villager") {
            crate::entities::release_villager_pois(mob, release_job_site);
        }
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

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn restore(
    world: WorldRef,
    source: EntityRef,
    expected: Str,
    saved: Str,
    drops: *const Str,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: all handles are borrowed during the ABI call.
    let (Some(world), Some(source)) =
        (unsafe { (crate::content::world(world), crate::content::entity(source)) })
    else {
        return false;
    };
    if saved.len == 0
        || saved.len > abi::MAX_STACK_BYTES
        || saved.ptr.is_null()
        || expected.len == 0
        || expected.len > abi::MAX_STACK_BYTES
        || expected.ptr.is_null()
        || count > abi::MAX_BLOCK_BREAK_DROPS
        || (count != 0 && drops.is_null())
        || saved_data::external_checkpoint().is_some()
        || crate::mobs::registered_kind(source).is_none()
    {
        return false;
    }
    // SAFETY: the nonempty saved descriptor is borrowed through the call.
    let Some(mut saved) = crate::content::read_nbt(unsafe { saved.bytes() }) else {
        return false;
    };
    // SAFETY: validated nonempty descriptors with lifetimes bounded by this call.
    let expected = unsafe { expected.bytes() };
    let drops = if count == 0 {
        &[]
    } else {
        // SAFETY: a nonzero count requires a live borrowed array of descriptors.
        unsafe { std::slice::from_raw_parts(drops, count) }
    };
    let Some(snapshot) = crate::content::read_nbt(expected) else {
        return false;
    };
    let actor = source.get_entity();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if !actor.is_alive() || actor.has_vehicle() || actor.has_passengers()
        || snapshot.get_uuid("UUID") != Some(actor.entity_uuid)
        || saved.get_uuid("UUID").is_none_or(|uuid| uuid.is_nil() || uuid == actor.entity_uuid)
        || saved.get_string("id") != Some("minecraft:villager")
        || saved.get("Passengers").is_some()
        || server.plugin_manager.has_handlers::<
            pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
        >()
    {
        return false;
    }
    let position = actor.pos.load();
    saved.put_list(
        "Pos",
        [position.x, position.y, position.z]
            .into_iter()
            .map(NbtTag::Double)
            .collect(),
    );
    saved.put_list("Motion", vec![NbtTag::Double(0.0); 3]);
    saved.put_bool("OnGround", false);
    saved.put_double("fall_distance", 0.0);
    saved.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    let Some(dimension) = menu_checkpoint::dimension_key(world) else {
        return false;
    };
    let Some(villager) = publication(&DropPlan {
        dimension,
        record: saved,
    }) else {
        return false;
    };
    let mut publications = vec![villager];
    let Some(plans) = crate::block_output::ground_drop_plans_with(
        world,
        position,
        drops,
        crate::stacks::read_exact_stack,
    ) else {
        return false;
    };
    for plan in plans {
        let Some(drop) = publication(&plan) else {
            return false;
        };
        publications.push(drop);
    }
    // SAFETY: the optional descriptor is borrowed for this call.
    if let Some(archive) = unsafe { archive.as_ref() } {
        let Some(archive) = crate::block_output::archive_edit(archive) else {
            return false;
        };
        publications.push(archive);
    }
    if durable_actor_compare(
        world,
        actor,
        PayloadKind::RemoveRoot(&snapshot),
        None,
        &[],
        None,
        Vec::new(),
        None,
        None,
        None,
        publications,
    )
    .is_none()
    {
        return false;
    }
    actor.remove();
    true
}

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn purchase(
    raw_player: EntityRef,
    hand: abi::StackRef,
    merchant: EntityRef,
    stock: *const abi::ActorPayloadEdit,
    payment: *const abi::ActorPayloadEdit,
    additional_debit: u32,
    raw_source: EntityRef,
    source_snapshot: Str,
    spawn: *const abi::JournaledMobSpawn,
    release_job_site: bool,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the caller borrows both entity handles and all descriptors.
    let (Some(player), Some(merchant), Some(stock), Some(payment), Some(spawn)) = (unsafe {
        (
            crate::content::entity(raw_player).and_then(EntityBase::get_player),
            crate::content::entity(merchant),
            stock.as_ref(),
            payment.as_ref(),
            spawn.as_ref(),
        )
    }) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some() {
        return false;
    }
    let world = player.world();
    let (Some(staged), Some(server), Some(kind), Some(living), Some(before), Some(after)) = (
        crate::interaction::matching_entity_hand(player, &world, hand, merchant),
        world.server.upgrade(),
        crate::mobs::registered_kind(merchant),
        merchant.get_living_entity(),
        payload_tag(stock.expected),
        payload_tag(stock.replacement),
    ) else {
        return false;
    };
    let (Some(expected), Some(replacement)) = (
        super::parse_stack(payment.expected),
        super::parse_stack(payment.replacement),
    ) else {
        return false;
    };
    if before == after || replacement.item_count > replacement.get_max_stack_size()
        || server.plugin_manager.has_handlers::<
            pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
        >()
    {
        return false;
    }
    let source = if raw_source.is_null() {
        if source_snapshot.len != 0 {
            return false;
        }
        None
    } else {
        if source_snapshot.len == 0
            || source_snapshot.len > abi::MAX_STACK_BYTES
            || source_snapshot.ptr.is_null()
        {
            return false;
        }
        // SAFETY: the handle and checked snapshot remain borrowed through this decision.
        let (Some(source), Some(snapshot)) = (unsafe {
            (
                crate::content::entity(raw_source),
                crate::content::read_nbt(source_snapshot.bytes()),
            )
        }) else {
            return false;
        };
        if crate::mobs::storage_kind(source) != Some("minecraft:villager")
            || source.get_entity().pose.load() == EntityPose::Sleeping
        {
            return false;
        }
        Some((source, snapshot))
    };
    let Some(output) = prepare_output(&world, spawn) else {
        return false;
    };
    let mut publications = vec![output];
    // SAFETY: the optional descriptor belongs to this synchronous call.
    if let Some(archive) = unsafe { archive.as_ref() } {
        let Some(archive) = crate::block_output::archive_edit(archive) else {
            return false;
        };
        publications.push(archive);
    }
    let actor = merchant.get_entity();
    let merchant = super::managed_mob::Admission::new(kind, living, actor.pos.load());
    let kind = match &source {
        Some((source, snapshot)) => {
            PayloadKind::ReplaceVillager(merchant, source.get_entity(), snapshot)
        }
        None => PayloadKind::ManagedMob(merchant),
    };
    let edit = super::Edit {
        slot: staged.slot,
        expected,
        replacement,
    };
    let committed = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed()
                || !std::ptr::eq(world.as_ref(), player.world().as_ref())
                || !staged.matches(player, edit.slot, &edit.expected)
            {
                return None;
            }
            let slot = edit.slot;
            let image = super::Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let edits = super::extend_hand_debit(&image, edit, additional_debit)?;
            durable_actor_compare(
                &world,
                actor,
                kind,
                Some(player),
                &edits,
                Some((before, after)),
                Vec::new(),
                Some(save),
                None,
                None,
                publications,
            )?;
            staged.mirror(slot, &edits.first()?.replacement);
            Some(edits)
        });
    if committed.is_some()
        && let Some((source, _)) = source
    {
        source.get_entity().remove();
        if let Some(mob) = source.get_mob() {
            crate::entities::release_villager_pois(mob, release_job_site);
        }
    }
    sync_give(player, committed)
}
