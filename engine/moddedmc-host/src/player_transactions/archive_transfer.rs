//! Guarded archive ABI admission, player hand comparisons and experience debits.

use pumpkin_inventory::screen_handler::InventoryPlayer;
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer, java::client::play::CSetCursorItem,
};

use super::{
    ArchiveCell, EntityBase, EntityRef, ItemDebit, Str, TransferEdit, Uuid, WorldRef, abi,
    changes_staged_hand, commit_archive_items, parse_archive_cell, parse_edits, parse_stack, same,
    saved_data, valid_debit,
};

// Match Pumpkin's level debit, which scales the current progress to the new level.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
pub(super) fn level_debit(balance: i32, level: i32, levels: i32) -> Option<i32> {
    use pumpkin_util::math::experience::{checked_balance, points_in_level, points_to_level};
    let next = level.checked_sub(levels).filter(|&next| next >= 0)?;
    let points = balance.checked_sub(points_to_level(level))?;
    let scale = points_in_level(next) as f32 / points_in_level(level) as f32;
    checked_balance(next, (points as f32 * scale) as i32)
}

pub(super) unsafe extern "C" fn compare_archive(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    compare_archive_impl(raw, player, edit, None, false)
}

pub(super) unsafe extern "C" fn compare_archive_with_delay(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    allow_finite_delay: bool,
) -> bool {
    compare_archive_impl(raw, player, edit, None, allow_finite_delay)
}

pub(super) unsafe extern "C" fn compare_archive_cell(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: *const abi::ArchiveCellEdit,
) -> bool {
    // SAFETY: the cell descriptor is borrowed for the synchronous call.
    let Some(cell) = (unsafe { cell.as_ref() }).and_then(parse_archive_cell) else {
        return false;
    };
    compare_archive_impl(raw, player, edit, Some(cell), false)
}

pub(super) unsafe extern "C" fn compare_archive_placement(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: *const abi::ArchiveCellEdit,
) -> bool {
    // SAFETY: the cell descriptor is borrowed for the synchronous call.
    let Some(mut cell) = (unsafe { cell.as_ref() }).and_then(parse_archive_cell) else {
        return false;
    };
    if !archive_placement_cell(&cell) {
        return false;
    }
    cell.placement = true;
    compare_archive_impl(raw, player, edit, Some(cell), false)
}

fn archive_placement_cell(cell: &ArchiveCell) -> bool {
    let before = cell.before.state.to_state();
    cell.before.incarnation == 0
        && !before.has_block_entity()
        && before.replaceable()
        && cell.state != cell.before.state
        && !cell.state.to_state().replaceable()
}

#[derive(Clone, Copy)]
pub(super) enum ArchiveExperience {
    Levels(i32),
    Points { expected: i32, replacement: i32 },
}

pub(super) unsafe extern "C" fn compare_archive_levels(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: *const abi::ArchiveCellEdit,
    levels: i32,
) -> bool {
    if levels < 0 {
        return false;
    }
    compare_archive_experience(raw, player, edit, cell, ArchiveExperience::Levels(levels))
}

pub(super) unsafe extern "C" fn compare_archive_points(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: *const abi::ArchiveCellEdit,
    expected: i32,
    replacement: i32,
) -> bool {
    if expected < 0 || replacement < 0 || expected == replacement {
        return false;
    }
    compare_archive_experience(
        raw,
        player,
        edit,
        cell,
        ArchiveExperience::Points {
            expected,
            replacement,
        },
    )
}

fn compare_archive_experience(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: *const abi::ArchiveCellEdit,
    experience: ArchiveExperience,
) -> bool {
    // SAFETY: these optional descriptors are borrowed for the synchronous call.
    if unsafe { edit.as_ref() }.is_none_or(|edit| !edit.item.is_null()) {
        return false;
    }
    // SAFETY: when present, the descriptor is live for this call.
    let cell = if let Some(cell) = unsafe { cell.as_ref() } {
        let Some(cell) = parse_archive_cell(cell) else {
            return false;
        };
        Some(cell)
    } else {
        None
    };
    compare_archive_with_hand(
        raw,
        player,
        edit,
        cell,
        false,
        ArchiveHandMode::Reject,
        Vec::new(),
        Some(experience),
    )
}

pub(super) fn compare_archive_impl(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: Option<ArchiveCell>,
    allow_finite_delay: bool,
) -> bool {
    compare_archive_with_hand(
        raw,
        player,
        edit,
        cell,
        allow_finite_delay,
        ArchiveHandMode::Reject,
        Vec::new(),
        None,
    )
}

pub(super) unsafe extern "C" fn compare_equipped_archive(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    // SAFETY: the descriptor is borrowed for this synchronous call.
    let Some(edit) = (unsafe { edit.as_ref() }) else {
        return false;
    };
    if !(1..=41).contains(&edit.slot_count)
        || edit.selected_after != -1
        || !edit.cursor.is_null()
        || !edit.item.is_null()
    {
        return false;
    }
    compare_archive_with_hand(
        raw,
        player,
        edit,
        None,
        false,
        ArchiveHandMode::Block,
        Vec::new(),
        None,
    )
}

pub(super) unsafe extern "C" fn compare_item_use_archive(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    // SAFETY: the descriptor is borrowed for this synchronous call.
    let Some(edit) = (unsafe { edit.as_ref() }) else {
        return false;
    };
    if !(1..=41).contains(&edit.slot_count)
        || edit.selected_after != -1
        || !edit.cursor.is_null()
        || !edit.item.is_null()
    {
        return false;
    }
    compare_archive_with_hand(
        raw,
        player,
        edit,
        None,
        false,
        ArchiveHandMode::Item,
        Vec::new(),
        None,
    )
}

fn borrowed_stack_edit(
    slot: usize,
    expected: Str,
    replacement: Str,
) -> Option<abi::PlayerSlotEdit> {
    let before = parse_stack(expected)?;
    let after = parse_stack(replacement)?;
    if same(&before, &after) {
        return None;
    }
    Some(abi::PlayerSlotEdit {
        slot: u32::try_from(slot).ok()?,
        expected,
        replacement,
    })
}

pub unsafe extern "C" fn compare_borrowed_stack_archive(
    raw: WorldRef,
    entity: EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the player handle and archive descriptor are borrowed for this call.
    let (Some(player), Some(archive)) = (
        unsafe { crate::content::entity(entity) }.and_then(EntityBase::get_player),
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    let Some((slot, item_use)) = crate::interaction::borrowed_stack_slot(player, stack) else {
        return false;
    };
    let Some(slot) = borrowed_stack_edit(slot, expected, replacement) else {
        return false;
    };
    let edit = abi::ArchiveItemEdit {
        key: archive.key,
        expected_present: archive.expected_present,
        expected: archive.expected,
        replacement: archive.replacement,
        slots: &raw const slot,
        slot_count: 1,
        selected: -1,
        selected_after: -1,
        cursor: std::ptr::null(),
        item: std::ptr::null(),
    };
    compare_archive_with_hand(
        raw,
        entity,
        &raw const edit,
        None,
        false,
        if item_use {
            ArchiveHandMode::Item
        } else {
            ArchiveHandMode::Block
        },
        Vec::new(),
        None,
    )
}

pub fn compare_held_archive_outputs(
    raw: WorldRef,
    archive: &abi::OutputArchiveEdit,
    held: &abi::OutputHeldEdit,
    cell: &abi::ArchiveCellEdit,
    publications: Vec<TransferEdit>,
) -> bool {
    // SAFETY: the player is borrowed for the synchronous ABI call.
    let Some(player) =
        (unsafe { crate::content::entity(held.player) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    let Some((slot, false)) = crate::interaction::borrowed_stack_slot(player, held.stack) else {
        return false;
    };
    let Some(cell) = parse_archive_cell(cell) else {
        return false;
    };
    let Ok(slot) = u32::try_from(slot) else {
        return false;
    };
    let slot = abi::PlayerSlotEdit {
        slot,
        expected: held.expected,
        replacement: held.replacement,
    };
    let edit = abi::ArchiveItemEdit {
        key: archive.key,
        expected_present: archive.expected_present,
        expected: archive.expected,
        replacement: archive.replacement,
        slots: &raw const slot,
        slot_count: 1,
        selected: -1,
        selected_after: -1,
        cursor: std::ptr::null(),
        item: std::ptr::null(),
    };
    compare_archive_with_hand(
        raw,
        held.player,
        &raw const edit,
        Some(cell),
        false,
        ArchiveHandMode::Block,
        publications,
        None,
    )
}

#[derive(Clone, Copy)]
enum ArchiveHandMode {
    Reject,
    Block,
    Item,
}

#[allow(clippy::too_many_lines)] // Keep archive preimage validation and commit together.
#[expect(
    clippy::too_many_arguments,
    reason = "carry the caller's exact archive participants"
)]
fn compare_archive_with_hand(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    cell: Option<ArchiveCell>,
    allow_finite_delay: bool,
    hand_mode: ArchiveHandMode,
    publications: Vec<TransferEdit>,
    experience: Option<ArchiveExperience>,
) -> bool {
    // SAFETY: ABI borrows the descriptors, world and entities for this call.
    let (Some(world), Some(player), Some(edit)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { edit.as_ref() },
    ) else {
        return false;
    };
    if edit.slot_count > 41
        || (edit.slot_count != 0 && edit.slots.is_null())
        || !(-1..=8).contains(&edit.selected)
        || !(-1..=8).contains(&edit.selected_after)
        || (edit.selected_after >= 0 && edit.selected < 0)
        || edit.expected.len > abi::MAX_SAVED_DATA_BYTES
        || edit.replacement.len > abi::MAX_SAVED_DATA_BYTES
        || (edit.expected.len != 0 && edit.expected.ptr.is_null())
        || (edit.replacement.len != 0 && edit.replacement.ptr.is_null())
        || (!edit.expected_present && edit.expected.len != 0)
        || (cell.is_some() && !edit.item.is_null())
        || (matches!(hand_mode, ArchiveHandMode::Reject)
            && crate::interaction::has_staged_hand_use(player))
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return false;
    }
    if let Some(cell) = &cell
        && cell.placement
        && (!player.may_build()
            || world.is_in_spawn_protection(player, &cell.position)
            || !pumpkin_core::block::registry::player_block_allowed(
                world,
                player,
                cell.position,
                cell.state,
                true,
            ))
    {
        return false;
    }
    let Some(key) = saved_data::transfer_key_name(edit.key) else {
        return false;
    };
    // SAFETY: bounded descriptors are borrowed until return.
    let (expected, replacement) = unsafe {
        (
            edit.expected_present
                .then(|| edit.expected.bytes().to_vec()),
            edit.replacement.bytes().to_vec(),
        )
    };
    if expected.as_ref() == Some(&replacement) {
        return false;
    }
    let slots = if edit.slot_count == 0 {
        &[]
    } else {
        // SAFETY: the nonempty, bounded slot array is borrowed until return.
        unsafe { std::slice::from_raw_parts(edit.slots, edit.slot_count) }
    };
    let Some(slots) = parse_edits(slots, true) else {
        return false;
    };
    let staged = if matches!(hand_mode, ArchiveHandMode::Item) {
        let Some(hands) = crate::interaction::transaction_item_hands(player) else {
            return false;
        };
        if !changes_staged_hand(&slots, |slot| hands.contains(slot)) {
            return false;
        }
        Some(crate::interaction::TransactionAccess::Item(hands))
    } else if matches!(hand_mode, ArchiveHandMode::Block) {
        let Ok(staged) = crate::interaction::transaction_hand(player) else {
            return false;
        };
        // A callback with no hand identity cannot supply a complete staged
        // player image for the durable transaction.
        if matches!(staged, crate::interaction::TransactionAccess::Disjoint(_)) {
            return false;
        }
        Some(staged)
    } else {
        None
    };
    // SAFETY: the optional cursor preimage is borrowed until return.
    let cursor = if let Some(cursor) = unsafe { edit.cursor.as_ref() } {
        let (Some(before), Some(after)) = (
            parse_stack(cursor.expected),
            parse_stack(cursor.replacement),
        ) else {
            return false;
        };
        if !after.is_empty() && after.item_count > after.get_max_stack_size() {
            return false;
        }
        Some((before, after))
    } else {
        None
    };
    let cursor_update = cursor
        .as_ref()
        .and_then(|(before, after)| (!same(before, after)).then(|| after.clone()));
    // SAFETY: the optional dropped item descriptor is borrowed until return.
    let source = if let Some(source) = unsafe { edit.item.as_ref() } {
        let (Some(item), Some(before), Some(after)) = (
            // SAFETY: the dropped item handle is borrowed for this call.
            unsafe { crate::content::entity(source.entity) }.and_then(EntityBase::get_item_entity),
            parse_stack(source.stack.expected),
            parse_stack(source.stack.replacement),
        ) else {
            return false;
        };
        let id = Uuid::from_bytes(source.uuid);
        if id.is_nil() || !valid_debit(&before, &after) {
            return false;
        }
        Some(ItemDebit {
            item,
            id,
            before,
            after,
            allow_finite_delay,
        })
    } else {
        None
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let result =
        server
            .player_data_storage
            .with_transfer_cursor(player, |save, live_cursor, selection| {
                if let Some(staged) = &staged
                    && slots
                        .iter()
                        .any(|edit| !staged.matches(player, edit.slot, &edit.expected))
                {
                    return None;
                }
                let commit = commit_archive_items(
                    world,
                    player,
                    save,
                    live_cursor,
                    key,
                    expected,
                    replacement,
                    &slots,
                    u8::try_from(edit.selected).ok(),
                    u8::try_from(edit.selected_after).ok(),
                    selection,
                    cursor,
                    source,
                    cell,
                    publications,
                    experience.filter(|edit| match edit {
                        ArchiveExperience::Levels(cost) => *cost != 0 && !player.is_creative(),
                        ArchiveExperience::Points { .. } => true,
                    }),
                )?;
                // The journal decision is durable and the live inventory has
                // been published. Suppress the outer staged hand writeback.
                if let Some(staged) = &staged {
                    for edit in &slots {
                        if !same(&edit.expected, &edit.replacement) {
                            staged.mirror(edit.slot, &edit.replacement);
                        }
                    }
                }
                Some(commit)
            });
    if let Some(commit) = result {
        if let Some((old_level, level)) = commit.experience_notification {
            player.notify_experience(old_level, level);
        }
        for edit in slots {
            if !same(&edit.expected, &edit.replacement) {
                player.sync_hand_slot(edit.slot, edit.replacement);
            }
        }
        if edit.selected_after >= 0 && edit.selected_after != edit.selected {
            player.sync_transfer_selection();
        }
        if let Some(stack) = cursor_update {
            player.enqueue_cursor_packet(&CSetCursorItem::new(&ItemStackSerializer::from(stack)));
        }
        if let Some(change) = commit.cell_change {
            change.publish(world);
        }
        return true;
    }
    false
}
