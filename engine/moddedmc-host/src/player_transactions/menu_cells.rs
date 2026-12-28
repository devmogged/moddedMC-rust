//! Managed results backed by content entities or one player's exact save image.

use super::{
    Arc, Edit, EntityBase, EntityRef, Image, ItemStack, Player, TransferEdit, World, WorldRef, abi,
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
    unsafe { compare_menu_as(raw, actor, edit, Mode::Legacy) }
}

/// v8 admits no arbitrary archives, ground drops, foreign content cells, or out-of-callback results.
pub unsafe extern "C" fn compare_catalogue_menu(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor through return.
    unsafe { compare_menu_as(raw, actor, edit, Mode::Catalogue) }
}

pub unsafe extern "C" fn compare_catalogue_overflow(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor through return.
    unsafe { compare_menu_as(raw, actor, edit, Mode::Overflow) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Legacy,
    Catalogue,
    Overflow,
}

fn valid_cell_descriptor(edit: &abi::MenuCellEdit, mode: Mode) -> bool {
    let limit = if mode == Mode::Overflow { 37 } else { 41 };
    if edit.selected > 8
        || !(1..=limit).contains(&edit.slot_count)
        || edit.slots.is_null()
        || edit.cell_count > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        || (edit.cell_count != 0 && edit.cells.is_null())
        || (edit.drop_count != 0 && edit.drops.is_null())
    {
        return false;
    }
    match mode {
        Mode::Legacy => edit.cell_count != 0 && edit.drop_count <= abi::MAX_MENU_CELL_DROPS,
        Mode::Catalogue => edit.cell_count != 0 && edit.archive.is_null() && edit.drop_count == 0,
        Mode::Overflow => edit.archive.is_null() && edit.drop_count == 1,
    }
}

fn cells_belong_to(owner: &str, cells: &[block::ContentEntitySettlement]) -> bool {
    cells
        .iter()
        .all(|cell| crate::content::block_owner(cell.expected.state.to_block()) == Some(owner))
}

struct MenuInputs<'a> {
    slots: Vec<Edit>,
    cells: Vec<block::ContentEntitySettlement>,
    expected: ItemStack,
    replacement: ItemStack,
    archive: Option<&'a abi::OutputArchiveEdit>,
    drops: &'a [abi::Str],
}

unsafe fn decode_menu_inputs(edit: &abi::MenuCellEdit, mode: Mode) -> Option<MenuInputs<'_>> {
    // SAFETY: the caller lends bounded initialized arrays and an optional archive.
    let (slots, cells, archive, drops) = unsafe {
        (
            std::slice::from_raw_parts(edit.slots, edit.slot_count),
            if edit.cell_count == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(edit.cells, edit.cell_count)
            },
            edit.archive.as_ref(),
            if edit.drop_count == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(edit.drops, edit.drop_count)
            },
        )
    };
    let slots = parse_edits(slots, mode != Mode::Overflow)?;
    let cells = cells
        .iter()
        .map(block::decode_participant)
        .collect::<Option<_>>()?;
    let expected = parse_stack(edit.cursor.expected)?;
    let replacement = parse_stack(edit.cursor.replacement)?;
    if !slots
        .iter()
        .any(|slot| slot.slot == usize::from(edit.selected))
        || (!replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size())
    {
        return None;
    }
    if mode == Mode::Overflow
        && same(&expected, &replacement)
        && slots
            .iter()
            .all(|slot| same(&slot.expected, &slot.replacement))
    {
        return None;
    }
    Some(MenuInputs {
        slots,
        cells,
        expected,
        replacement,
        archive,
        drops,
    })
}

unsafe fn compare_menu_as(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCellEdit,
    mode: Mode,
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
        || !valid_cell_descriptor(edit, mode)
        || (mode == Mode::Overflow && !player.living_entity.is_alive())
    {
        return false;
    }
    // SAFETY: the validated descriptor lends its bounded buffers through return.
    let Some(MenuInputs {
        slots,
        cells,
        expected,
        replacement,
        archive,
        drops,
    }) = (unsafe { decode_menu_inputs(edit, mode) })
    else {
        return false;
    };
    let menu = (edit.kind, edit.inventory);
    let view = if mode == Mode::Legacy {
        crate::inventory_menu::legacy_menu_result_view(player, menu, &expected)
    } else {
        crate::inventory_menu::catalogue_result_view_if(player, menu, |owner| {
            cells_belong_to(owner, &cells)
        })
    };
    let Some(view) = view else {
        return false;
    };
    let Some(outputs) = compare_outputs(world, player, archive, drops, mode) else {
        return false;
    };
    pay_live_menu(
        world,
        player,
        MenuPayment {
            view,
            slots,
            cells: &cells,
            cursor: (expected, replacement),
            selected: edit.selected,
            require_alive: mode == Mode::Overflow,
            outputs,
        },
    )
}

struct MenuPayment<'a> {
    view: crate::inventory_menu::ScreenView,
    slots: Vec<Edit>,
    cells: &'a [block::ContentEntitySettlement],
    cursor: (ItemStack, ItemStack),
    selected: u8,
    require_alive: bool,
    outputs: MenuOutputs<'a>,
}

fn pay_live_menu(world: &World, player: &Player, payment: MenuPayment<'_>) -> bool {
    let MenuPayment {
        view,
        slots,
        cells,
        cursor: (expected, replacement),
        selected,
        require_alive,
        outputs,
    } = payment;
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let committed =
        server
            .player_data_storage
            .with_transfer_cursor(player, |save, live_cursor, _| {
                if !Arc::ptr_eq(&view, &*player.current_screen_handler.try_lock().ok()?)
                    || !std::ptr::eq(world, player.world().as_ref())
                    || player.get_entity().is_removed()
                    || (require_alive && !player.living_entity.is_alive())
                    || player.inventory().get_selected_slot() != selected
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
                let publish = || {
                    player.menu_checkpoint.store(metadata);
                    *live_cursor = replacement;
                    prepared.commit(&slots);
                };
                match outputs {
                    MenuOutputs::Existing(outputs) => block::settle_menu_result(
                        world, cells, outputs, player, checkpoint, publish,
                    ),
                    MenuOutputs::Overflow(item) => block::settle_catalogue_overflow(
                        world, cells, item, player, checkpoint, publish,
                    ),
                    MenuOutputs::ArchiveDebit(witness) => block::settle_menu_archive_debit(
                        world, cells, &witness, player, checkpoint, publish,
                    ),
                }
                .ok()
            });
    if committed.is_none() {
        return false;
    }
    sync_slot_edits(player, slots);
    true
}

/// The registered SWAP admits a count decrease only. Exact shell and archive
/// preimages witness that choice; they are never content mutations.
pub unsafe extern "C" fn compare_menu_hotbar_debit(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuHotbarArchiveDebit,
) -> bool {
    // SAFETY: the same actual SWAP descriptor is lent for the synchronous comparison.
    unsafe { compare_menu_swap_debit(raw, actor, edit, false) }
}

pub unsafe extern "C" fn compare_menu_offhand_debit(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuHotbarArchiveDebit,
) -> bool {
    // SAFETY: the offhand descriptor is lent for the synchronous comparison.
    unsafe { compare_menu_swap_debit(raw, actor, edit, true) }
}

unsafe fn compare_menu_swap_debit(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuHotbarArchiveDebit,
    offhand: bool,
) -> bool {
    // SAFETY: the caller lends the live handles and complete bounded descriptor.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if !live_debit_actor(world, player)
        || edit.ticket == 0
        || edit.selected > 8
        || if offhand {
            edit.payer.slot != u32::from(abi::MENU_SWAP_OFFHAND)
        } else {
            edit.payer.slot > 8
        }
    {
        return false;
    }
    // SAFETY: all descriptor fields are borrowed through this exact comparison.
    let Some((cells, archive)) =
        (unsafe { debit_inputs(edit.guards, edit.guard_count, &edit.archive) })
    else {
        return false;
    };
    let Some(slots) = hotbar_debit_slots(edit) else {
        return false;
    };
    let [payer, ..] = slots.as_slice() else {
        return false;
    };
    let selected = slots.get(1).unwrap_or(payer);
    let Some(view) = crate::inventory_menu::hotbar_debit::consume(
        player,
        crate::inventory_menu::hotbar_debit::Request {
            menu: (edit.kind, edit.inventory),
            ticket: edit.ticket,
            payer: u8::try_from(edit.payer.slot).ok(),
            selected: edit.selected,
            selected_stack: &selected.expected,
            expected: &payer.expected,
        },
        |owner| debit_scope(raw, owner, &archive.key, &cells),
    ) else {
        return false;
    };
    pay_live_menu(
        world,
        player,
        MenuPayment {
            view,
            slots,
            cells: &cells,
            cursor: (ItemStack::EMPTY.clone(), ItemStack::EMPTY.clone()),
            selected: edit.selected,
            require_alive: true,
            outputs: MenuOutputs::ArchiveDebit(archive),
        },
    )
}

/// Settle one actual primary-button cursor offer decrease with no player-slot or bank mutation.
pub unsafe extern "C" fn compare_menu_cursor_debit(
    raw: WorldRef,
    actor: EntityRef,
    edit: *const abi::MenuCursorArchiveDebit,
) -> bool {
    // SAFETY: the caller lends live handles and the complete bounded descriptor.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if !live_debit_actor(world, player) || edit.ticket == 0 || edit.selected > 8 {
        return false;
    }
    // SAFETY: all descriptor fields are borrowed through settlement.
    let Some((cells, archive)) =
        (unsafe { debit_inputs(edit.guards, edit.guard_count, &edit.archive) })
    else {
        return false;
    };
    let (Some(expected), Some(after), Some(selected_stack)) = (
        parse_stack(edit.cursor.expected),
        parse_stack(edit.cursor.replacement),
        parse_stack(edit.selected_stack),
    ) else {
        return false;
    };
    if !debit_decreases(&expected, &after) {
        return false;
    }
    let Some(view) = crate::inventory_menu::hotbar_debit::consume(
        player,
        crate::inventory_menu::hotbar_debit::Request {
            menu: (edit.kind, edit.inventory),
            ticket: edit.ticket,
            payer: None,
            selected: edit.selected,
            selected_stack: &selected_stack,
            expected: &expected,
        },
        |owner| debit_scope(raw, owner, &archive.key, &cells),
    ) else {
        return false;
    };
    let slots = vec![Edit {
        slot: usize::from(edit.selected),
        expected: selected_stack.clone(),
        replacement: selected_stack,
    }];
    pay_live_menu(
        world,
        player,
        MenuPayment {
            view,
            slots,
            cells: &cells,
            cursor: (expected, after),
            selected: edit.selected,
            require_alive: true,
            outputs: MenuOutputs::ArchiveDebit(archive),
        },
    )
}

fn live_debit_actor(world: &World, player: &Player) -> bool {
    saved_data::external_checkpoint().is_none()
        && matches!(
            crate::interaction::transaction_hand(player),
            Ok(crate::interaction::TransactionAccess::Live)
        )
        && std::ptr::eq(world, player.world().as_ref())
        && player.living_entity.is_alive()
        && player.gamemode.load() == pumpkin_util::GameMode::Survival
}

unsafe fn debit_inputs(
    raw_guards: *const abi::OutputCellGuard,
    len: usize,
    archive: &abi::GuardedArchiveWitness,
) -> Option<(
    Vec<block::ContentEntitySettlement>,
    saved_data::ArchiveWitness<'_>,
)> {
    if !(1..=2).contains(&len)
        || raw_guards.is_null()
        || archive.expected.len == 0
        || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
        || archive.expected.ptr.is_null()
    {
        return None;
    }
    // SAFETY: the exact caller-lent descriptor has a bounded one/two guard span.
    let guards = unsafe { std::slice::from_raw_parts(raw_guards, len) };
    let cells = guards
        .iter()
        .map(block::decode_guard)
        .collect::<Option<Vec<_>>>()?;
    let witness = saved_data::ArchiveWitness {
        key: saved_data::transfer_key_name(archive.key)?,
        // SAFETY: the present validated archive is immutable through the comparison.
        expected: unsafe { archive.expected.bytes() },
    };
    Some((cells, witness))
}

fn debit_scope(
    raw: WorldRef,
    owner: &'static str,
    key: &str,
    cells: &[block::ContentEntitySettlement],
) -> bool {
    key.split_once(':')
        .is_some_and(|(prefix, _)| prefix == owner)
        && cells_belong_to(owner, cells)
        && cells
            .iter()
            .all(|cell| crate::content::owns_block_in_tick(raw, cell.expected.state))
}

fn hotbar_debit_slots(edit: &abi::MenuHotbarArchiveDebit) -> Option<Vec<Edit>> {
    let guard = abi::PlayerSlotEdit {
        slot: u32::from(edit.selected),
        expected: edit.selected_stack,
        replacement: edit.selected_stack,
    };
    let plan = [edit.payer, guard];
    let len = if edit.payer.slot == guard.slot { 1 } else { 2 };
    let slots = parse_edits(&plan[..len], false)?;
    let payer = slots.first()?;
    if (len == 1 && !same(&payer.expected, &parse_stack(edit.selected_stack)?))
        || !debit_decreases(&payer.expected, &payer.replacement)
    {
        return None;
    }
    Some(slots)
}

fn debit_decreases(before: &ItemStack, after: &ItemStack) -> bool {
    if before.is_empty() || before.item_count <= after.item_count {
        return false;
    }
    if after.is_empty() {
        return true;
    }
    let mut expected_after = before.clone();
    expected_after.item_count = after.item_count;
    same(&expected_after, after)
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

enum MenuOutputs<'a> {
    Existing(Vec<TransferEdit>),
    Overflow(TransferEdit),
    ArchiveDebit(saved_data::ArchiveWitness<'a>),
}

fn compare_outputs(
    world: &World,
    player: &Player,
    archive: Option<&abi::OutputArchiveEdit>,
    drops: &[abi::Str],
    mode: Mode,
) -> Option<MenuOutputs<'static>> {
    if mode == Mode::Overflow {
        let [drop] = drops else {
            return None;
        };
        let stack = parse_stack(*drop)?;
        if stack.item_count != 1 {
            return None;
        }
        return player_drop(world, player, stack).map(MenuOutputs::Overflow);
    }
    menu_outputs(world, player, archive, drops).map(MenuOutputs::Existing)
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

#[cfg(test)]
mod tests {
    use super::{ItemStack, Mode, abi, debit_decreases, valid_cell_descriptor};
    use pumpkin_data::item::Item;
    use std::ptr::{dangling, null};

    #[test]
    fn witnessed_hotbar_debit_has_no_output_or_replacement_variant() {
        let original = ItemStack::new(5, &Item::HONEYCOMB_BLOCK);
        let rest = ItemStack::new(2, &Item::HONEYCOMB_BLOCK);
        assert!(debit_decreases(&original, &rest));
        assert!(debit_decreases(&original, ItemStack::EMPTY));
        assert!(!debit_decreases(&original, &original));
        assert!(!debit_decreases(&rest, &original));
        assert!(!debit_decreases(ItemStack::EMPTY, &rest));
        assert!(!debit_decreases(
            &original,
            &ItemStack::new(2, &Item::HONEYCOMB)
        ));
    }

    #[test]
    fn only_new_typed_overflow_accepts_a_player_only_single_drop() {
        let mut edit = abi::MenuCellEdit {
            kind: 1,
            inventory: 2,
            cursor: abi::StackCompare {
                expected: abi::Str::new(b""),
                replacement: abi::Str::new(b""),
            },
            slots: dangling(),
            slot_count: 1,
            cells: null(),
            cell_count: 0,
            archive: null(),
            drops: dangling(),
            drop_count: 1,
            selected: 0,
        };
        // Only the descriptor shape is checked here; no pointer is dereferenced.
        assert!(valid_cell_descriptor(&edit, Mode::Overflow));
        assert!(!valid_cell_descriptor(&edit, Mode::Legacy));
        assert!(!valid_cell_descriptor(&edit, Mode::Catalogue));

        edit.cells = dangling();
        edit.cell_count = 1;
        assert!(valid_cell_descriptor(&edit, Mode::Overflow));
        assert!(valid_cell_descriptor(&edit, Mode::Legacy));
        assert!(!valid_cell_descriptor(&edit, Mode::Catalogue));
        edit.drop_count = 0;
        assert!(!valid_cell_descriptor(&edit, Mode::Overflow));
        assert!(valid_cell_descriptor(&edit, Mode::Catalogue));
        edit.drop_count = 2;
        assert!(!valid_cell_descriptor(&edit, Mode::Overflow));
        edit.drop_count = 1;
        edit.archive = dangling();
        assert!(!valid_cell_descriptor(&edit, Mode::Overflow));
    }
}
