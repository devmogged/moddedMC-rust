//! Managed results backed by content entities or one player's exact save image.

use super::{
    Arc, EntityBase, EntityRef, Image, Player, TransferEdit, World, WorldRef, abi,
    apply_archive_slot_edits, menu_checkpoint, menu_checkpoint::transfer::block, parse_edits,
    parse_stack, player_drop, prepare, projected_player_checkpoint, same, saved_data,
    sync_slot_edits,
};

pub unsafe extern "C" fn compare_menu(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor through return.
    unsafe { compare_menu_as(raw, actor, edit, false) }
}

/// v8 admits no arbitrary archives, ground drops, foreign content cells, or out-of-callback results.
pub unsafe extern "C" fn compare_catalogue_menu(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor through return.
    unsafe { compare_menu_as(raw, actor, edit, true) }
}

fn valid_cell_descriptor(edit: &abi::MenuCellEdit, catalogue: bool) -> bool {
    !(edit.selected > 8
        || !(1..=41).contains(&edit.slot_count)
        || edit.slots.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&edit.cell_count)
        || edit.cells.is_null()
        || edit.drop_count > abi::MAX_MENU_CELL_DROPS
        || (edit.drop_count != 0 && edit.drops.is_null())
        || (catalogue && (!edit.archive.is_null() || edit.drop_count != 0)))
}

fn cells_belong_to(owner: &str, cells: &[block::ContentEntitySettlement]) -> bool {
    cells
        .iter()
        .all(|cell| crate::content::block_owner(cell.expected.state.to_block()) == Some(owner))
}

unsafe fn compare_menu_as(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
    catalogue: bool,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor through return.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some()
        || !matches!(
            crate::interaction::transaction_hand(player),
            Ok(crate::interaction::TransactionAccess::Live)
        )
        || !std::ptr::eq(world, player.world().as_ref())
        || !valid_cell_descriptor(edit, catalogue)
    {
        return false;
    }
    // SAFETY: the caller lends bounded initialized arrays and an optional archive.
    let (slots, cells, archive, drops) = unsafe {
        (
            std::slice::from_raw_parts(edit.slots, edit.slot_count),
            std::slice::from_raw_parts(edit.cells, edit.cell_count),
            edit.archive.as_ref(),
            if edit.drop_count == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(edit.drops, edit.drop_count)
            },
        )
    };
    let (Some(slots), Some(cells), Some(expected), Some(replacement)) = (
        parse_edits(slots, true),
        cells
            .iter()
            .map(block::decode_participant)
            .collect::<Option<Vec<_>>>(),
        parse_stack(edit.cursor.expected),
        parse_stack(edit.cursor.replacement),
    ) else {
        return false;
    };
    if !slots
        .iter()
        .any(|slot| slot.slot == usize::from(edit.selected))
        || (!replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size())
    {
        return false;
    }
    let menu = (edit.kind, edit.inventory);
    let view = if catalogue {
        crate::inventory_menu::catalogue_result_view_if(player, menu, |owner| {
            cells_belong_to(owner, &cells)
        })
    } else {
        crate::inventory_menu::withdrawal_view(player, menu, true)
    };
    let Some(view) = view else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let Some(outputs) = menu_outputs(world, player, archive, drops) else {
        return false;
    };
    let committed =
        server
            .player_data_storage
            .with_transfer_cursor(player, |save, live_cursor, _| {
                if !Arc::ptr_eq(&view, &*player.current_screen_handler.try_lock().ok()?)
                    || !std::ptr::eq(world, player.world().as_ref())
                    || player.get_entity().is_removed()
                    || player.inventory().get_selected_slot() != edit.selected
                    || !same(live_cursor, &expected)
                {
                    return None;
                }
                let prepared = prepare(player.inventory(), &slots)?;
                let (checkpoint, metadata) = projected_player_checkpoint(
                    player,
                    &prepared,
                    save,
                    &slots,
                    saved_data::world_save_path(world),
                    Some((&expected, &replacement)),
                )?;
                block::settle_menu_result(world, &cells, outputs, player, checkpoint, || {
                    player.menu_checkpoint.store(metadata);
                    *live_cursor = replacement;
                    prepared.commit(&slots);
                })
                .ok()
            });
    if committed.is_none() {
        return false;
    }
    sync_slot_edits(player, slots);
    true
}

/// Commit a result that has exactly one owner: the current player's NBT.
pub unsafe extern "C" fn compare_menu_player(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuPlayerEdit,
) -> bool {
    // SAFETY: the world, actor and descriptor are borrowed for this synchronous call.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some()
        || !matches!(
            crate::interaction::transaction_hand(player),
            Ok(crate::interaction::TransactionAccess::Live)
        )
        || !std::ptr::eq(world, player.world().as_ref())
        || edit.selected > 8
        || !(1..=37).contains(&edit.slot_count)
        || edit.slots.is_null()
    {
        return false;
    }
    // SAFETY: the descriptor lends a bounded, initialized slice for this call.
    let edits = unsafe { std::slice::from_raw_parts(edit.slots, edit.slot_count) };
    let (Some(slots), Some(expected), Some(replacement)) = (
        parse_edits(edits, false),
        parse_stack(edit.cursor.expected),
        parse_stack(edit.cursor.replacement),
    ) else {
        return false;
    };
    if !slots
        .iter()
        .any(|slot| slot.slot == usize::from(edit.selected))
        || (!replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size())
        || (same(&expected, &replacement)
            && slots
                .iter()
                .all(|slot| same(&slot.expected, &slot.replacement)))
    {
        return false;
    }
    let menu = (edit.kind, edit.inventory);
    let Some(view) = crate::inventory_menu::withdrawal_view(player, menu, true)
        .or_else(|| crate::inventory_menu::catalogue_result_view(player, menu))
    else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let storage = &server.player_data_storage;
    if storage
        .save_root()
        .is_none_or(|root| root != world.level.level_folder.root_folder)
    {
        return false;
    }
    let committed = storage.with_transfer_cursor(player, |save, live_cursor, _| {
        let _player_mutation = player.get_entity().try_checkpoint_mutation()?;
        if !Arc::ptr_eq(&view, &*player.current_screen_handler.try_lock().ok()?)
            || !std::ptr::eq(world, player.world().as_ref())
            || player.get_entity().is_removed()
            || !player.living_entity.is_alive()
            || player.inventory().get_selected_slot() != edit.selected
            || !same(live_cursor, &expected)
        {
            return None;
        }
        let prepared = prepare(player.inventory(), &slots)?;
        let id = player.gameprofile.id;
        let mut image = Image::from_nbt(id, &save.nbt)?;
        if !prepared.matches_image(&image)
            || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            || !same(&image.cursor, &expected)
        {
            return None;
        }
        apply_archive_slot_edits(&mut image, &slots)?;
        image.cursor = replacement.clone();
        image.revision = image.revision.checked_add(1)?;
        let mut nbt = save.nbt.clone();
        image.write_nbt(&mut nbt)?;
        let metadata = menu_checkpoint::metadata(&nbt)?;

        // No other world image participates. The existing timestamp-ordered
        // atomic player-file replacement owns the result before it is visible.
        let saved = storage
            .save_menu_snapshot(&id, Some(save.order), nbt)
            .unwrap_or_else(|error| saved_data::fail_stop(&error.to_string()));
        if menu_checkpoint::metadata(&saved) != Some(metadata) || !image.matches_nbt(&saved) {
            saved_data::fail_stop("player-only menu after-image did not reach the player file");
        }
        saved_data::crash_at("host_after_durable_commit");

        player.menu_checkpoint.store(metadata);
        *live_cursor = replacement;
        prepared.commit(&slots);
        Some(())
    });
    if committed.is_none() {
        return false;
    }
    sync_slot_edits(player, slots);
    true
}

fn menu_outputs(
    world: &World,
    player: &Player,
    archive: Option<&abi::OutputArchiveEdit>,
    drops: &[abi::Str],
) -> Option<Vec<TransferEdit>> {
    let mut outputs = Vec::with_capacity(drops.len() + usize::from(archive.is_some()));
    if let Some(archive) = archive {
        outputs.push(crate::block_output::archive_edit(archive)?);
    }
    for &drop in drops {
        outputs.push(player_drop(world, player, parse_stack(drop)?)?);
    }
    Some(outputs)
}
