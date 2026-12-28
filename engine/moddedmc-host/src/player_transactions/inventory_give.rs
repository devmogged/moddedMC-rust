//! Existing native player inventory give callbacks and durable paid source settlement.
use super::{
    EntityBase, EntityRef, Image, InteractionEntity, ItemStack, LiveCellStorage, PayloadKind,
    PlayerInventory, Str, TransferOutcome, WorldRef, abi, actor_block_edit, block_give_transfer,
    commit_archive_items, commit_with_publications, direct_player_checkpoint, durable_actor_compare,
    give_trial, managed_mob, menu_checkpoint, parse_stack, payload_tag, plan_give, prepare, same,
    saved_data, sync_give,
};

fn give_inventory(
    inventory: &PlayerInventory,
    source: &ItemStack,
) -> Option<Vec<(usize, ItemStack)>> {
    // Same lock order as prepare(); never wait while in another host callback.
    let mut equipment = inventory.entity_equipment.try_lock().ok()?;
    let mut main = inventory.main_inventory.try_write().ok()?;
    let offhand_slot = inventory
        .equipment_slots
        .get(&PlayerInventory::OFF_HAND_SLOT)?;
    let mut trial_main = main.clone();
    let mut trial_offhand = equipment.get(offhand_slot);
    if !give_trial(
        &mut trial_main,
        &mut trial_offhand,
        usize::from(inventory.get_selected_slot()),
        source,
    ) {
        return None;
    }
    let mut changed = Vec::new();
    for (index, (slot, replacement)) in main.iter_mut().zip(trial_main).enumerate() {
        if !same(slot, &replacement) {
            *slot = replacement.clone();
            changed.push((index, replacement));
        }
    }
    if !same(&equipment.get(offhand_slot), &trial_offhand) {
        equipment.put(offhand_slot, trial_offhand.clone());
        changed.push((PlayerInventory::OFF_HAND_SLOT, trial_offhand));
    }
    Some(changed)
}

pub(super) unsafe extern "C" fn atomic_give(raw: WorldRef, player: EntityRef, source: Str) -> bool {
    if source.len == 0 || source.ptr.is_null() {
        return false;
    }
    // SAFETY: both handles are borrowed for this call.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(stack) = crate::stacks::read_stack(source) else {
        return false;
    };
    let Some(changed) = give_inventory(player.inventory(), &stack) else {
        return false;
    };
    for (slot, stack) in changed {
        player.sync_hand_slot(slot, stack);
    }
    true
}

/// A source image is mandatory for a durable give. The legacy entry point
/// cannot infer which persistent owner the caller intends to debit.
pub(super) unsafe extern "C" fn atomic_give_archive(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: forward the same borrowed ABI descriptors.
    unsafe { durable_give_archive(raw, player, source, archive, false) }
}

pub(super) unsafe extern "C" fn give_archive_or_drop(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: forward the same borrowed ABI descriptors.
    unsafe { durable_give_archive(raw, player, source, archive, true) }
}

unsafe fn durable_give_archive(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    archive: *const abi::OutputArchiveEdit,
    overflow: bool,
) -> bool {
    // SAFETY: handles and source descriptor are borrowed for this call.
    let (Some(world), Some(player), Some(archive)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
        || player.get_entity().is_removed()
        || !archive.expected_present
        || archive.expected.len == 0
        || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
        || archive.expected.ptr.is_null()
        || archive.replacement.len > abi::MAX_SAVED_DATA_BYTES
        || (archive.replacement.len != 0 && archive.replacement.ptr.is_null())
    {
        return false;
    }
    let (Some(key), Some(stack), Some(server)) = (
        saved_data::transfer_key_name(archive.key),
        parse_stack(source),
        world.server.upgrade(),
    ) else {
        return false;
    };
    // SAFETY: the bounded archive images remain borrowed until return.
    let (expected, replacement) = unsafe {
        (
            archive.expected.bytes().to_vec(),
            archive.replacement.bytes().to_vec(),
        )
    };
    if expected == replacement {
        return false;
    }
    let result =
        server
            .player_data_storage
            .with_transfer_cursor(player, |save, live_cursor, selection| {
                let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
                let (edits, publications) = plan_give(world, player, &image, &stack, overflow)?;
                commit_archive_items(
                    world,
                    player,
                    save,
                    live_cursor,
                    key,
                    Some(expected),
                    replacement,
                    &edits,
                    Some(image.selected),
                    None,
                    selection,
                    None,
                    None,
                    None,
                    publications,
                    None,
                )?;
                Some(edits)
            });
    sync_give(player, result)
}

pub(super) unsafe extern "C" fn atomic_give_actor(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    // SAFETY: forward the same borrowed ABI descriptors.
    unsafe { durable_give_actor(raw, player, source, actor, uuid, payload, false) }
}

pub(super) unsafe extern "C" fn give_actor_or_drop(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    // SAFETY: forward the same borrowed ABI descriptors.
    unsafe { durable_give_actor(raw, player, source, actor, uuid, payload, true) }
}

unsafe fn durable_give_actor(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
    overflow: bool,
) -> bool {
    // SAFETY: all handles and descriptors are borrowed for the synchronous call.
    let (Some(world), Some(player), Some(actor), Some(uuid), Some(payload)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { crate::content::entity(actor) }
            .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>()),
        unsafe { uuid.as_ref() },
        unsafe { payload.as_ref() },
    ) else {
        return false;
    };
    let actor = &actor.entity;
    if *uuid == [0; 16]
        || actor.entity_uuid.as_bytes() != uuid
        || !std::ptr::eq(world, player.world().as_ref())
        || player.get_entity().is_removed()
        || actor.is_removed()
        || !std::ptr::eq(world, actor.world.load().as_ref())
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let (Some(before), Some(after), Some(stack), Some(server)) = (
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        parse_stack(source),
        world.server.upgrade(),
    ) else {
        return false;
    };
    if before == after || payload.expected.len == 0 {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let (edits, publications) = plan_give(world, player, &image, &stack, overflow)?;
            durable_actor_compare(
                world,
                actor,
                PayloadKind::Actor,
                Some(player),
                &edits,
                Some((before, after)),
                Vec::new(),
                Some(save),
                None,
                None,
                publications,
            )?;
            Some(edits)
        });
    sync_give(player, result)
}

pub(super) unsafe extern "C" fn give_mob_or_drop(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    mob: EntityRef,
    uuid: *const [u8; 16],
    state: *const abi::ActorPayloadEdit,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the handles and descriptors remain borrowed for the call.
    let (Some(world), Some(player), Some(mob), Some(uuid), Some(state)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(player).and_then(EntityBase::get_player),
            crate::content::entity(mob),
            uuid.as_ref(),
            state.as_ref(),
        )
    }) else {
        return false;
    };
    let actor = mob.get_entity();
    let (Some(kind), Some(living), Some(before), Some(after), Some(stack), Some(server)) = (
        crate::mobs::registered_kind(mob),
        mob.get_living_entity(),
        payload_tag(state.expected),
        payload_tag(state.replacement),
        parse_stack(source),
        world.server.upgrade(),
    ) else {
        return false;
    };
    if actor.entity_uuid.as_bytes() != uuid
        || before == after
        || !std::ptr::eq(world, player.world().as_ref())
        || player.get_entity().is_removed()
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: a non-null archive descriptor is borrowed for this call.
    let archive = match unsafe { archive.as_ref() } {
        Some(edit) => match crate::block_output::archive_edit(edit) {
            Some(edit) => Some(edit),
            None => return false,
        },
        None => None,
    };
    let guard = managed_mob::Admission::new(kind, living, actor.pos.load());
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let (edits, mut publications) = if stack.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
                plan_give(world, player, &image, &stack, true)?
            };
            publications.extend(archive);
            durable_actor_compare(
                world,
                actor,
                PayloadKind::ManagedMob(guard),
                Some(player),
                &edits,
                Some((before, after)),
                Vec::new(),
                Some(save),
                None,
                None,
                publications,
            )?;
            Some(edits)
        });
    sync_give(player, result)
}

pub(super) unsafe extern "C" fn give_block_or_drop(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    block: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: all handles and descriptors are borrowed for this call.
    let (Some(world), Some(player), Some(block)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { block.as_ref() }.and_then(actor_block_edit),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || player.get_entity().is_removed()
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
        || block.before.entity.as_ref() == Some(&block.after)
    {
        return false;
    }
    let (Some(stack), Some(server)) = (parse_stack(source), world.server.upgrade()) else {
        return false;
    };
    if stack.is_empty() {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder {
                return None;
            }
            let gate = world.try_entity_checkpoint()?;
            if player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let (edits, publications) = plan_give(world, player, &image, &stack, true)?;
            let prepared = prepare(player.inventory(), &edits)?;
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, &edits, path.clone())?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(
                    &checkpoint.player,
                    checkpoint.before_order,
                    checkpoint.before_nbt,
                )
                .ok()?;
            if Image::from_nbt(checkpoint.player, &persisted)?.encode()? != checkpoint.before {
                return None;
            }
            let dimension = menu_checkpoint::dimension_key(world)?;
            let position = block.position;
            let pos = [position.0.x, position.0.y, position.0.z];
            let state = block.before.state;
            let ((), change) = world.with_block_checkpoint(&gate, position, |cell| {
                let (mut storage, cell_edit) = LiveCellStorage::prepare(
                    &server,
                    cell,
                    dimension,
                    pos,
                    block.before,
                    state,
                    Some(block.after),
                    menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
                )?;
                let transfer = block_give_transfer(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                    cell_edit?,
                    publications,
                );
                match commit_with_publications(&path, &transfer, world, &server, &mut storage) {
                    TransferOutcome::Rejected(_) => return None,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("block give requires recovery")
                    }
                    TransferOutcome::Applied => {}
                }
                player.menu_checkpoint.store(metadata);
                prepared.commit(&edits);
                Some(())
            })?;
            debug_assert!(change.is_none());
            Some(edits)
        });
    sync_give(player, result)
}
