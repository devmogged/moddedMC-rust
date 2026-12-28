//! Guarded player block-cell settlement, placement, replacement and removal.

use super::{
    BlockStateId, Edit, EntityBase, EntityRef, ItemStack, Player, PlayerInventory, TransferEdit,
    World, WorldRef, abi, compare, direct_player_checkpoint, menu_checkpoint, parse_edits,
    parse_stack, player_drop, prepare, same, saved_data, sync_slot_edits,
};

pub(super) enum PlayerCellPlan {
    Existing(Vec<menu_checkpoint::transfer::block::ContentEntitySettlement>),
    Placement(Vec<pumpkin_core::block::registry::JournaledPlacementCell>),
    AdmittedPlacement(
        Vec<pumpkin_core::block::registry::JournaledPlacementCell>,
        u8,
    ),
    Replacement(Vec<menu_checkpoint::transfer::block::CellSettlement>),
    Growth(
        menu_checkpoint::transfer::block::CellSettlement,
        Vec<TransferEdit>,
    ),
    Output(
        Vec<menu_checkpoint::transfer::block::CellSettlement>,
        Vec<TransferEdit>,
    ),
}

fn plain_placement_states(
    request: &abi::PlainPlayerPlacement,
) -> Option<(BlockStateId, BlockStateId)> {
    use pumpkin_data::tag::Taggable;

    let before = BlockStateId::from_runtime_id(request.before)?;
    let after = BlockStateId::from_runtime_id(request.after)?;
    (before != after
        && before.is_vanilla()
        && before.to_state().replaceable()
        && !before.to_state().has_block_entity()
        && !before.to_state().is_liquid()
        && !before.to_state().is_waterlogged()
        && !pumpkin_core::world::is_protected_cell(before)
        && after.is_vanilla()
        && after.to_state().is_full_cube()
        && !after.to_state().has_block_entity()
        && !after.to_state().is_liquid()
        && !after.to_state().is_waterlogged()
        && !after
            .to_block()
            .has_tag(&pumpkin_data::tag::Block::MINECRAFT_SLABS)
        && !pumpkin_core::world::is_protected_cell(after))
    .then_some((before, after))
}

fn plain_placement_edits(
    after: BlockStateId,
    creative: bool,
    payment: Option<&abi::PlayerSlotEdit>,
    guard: Option<&abi::PlayerSlotEdit>,
) -> Option<(ItemStack, Vec<Edit>)> {
    use pumpkin_data::{Block, item::Item};

    let block = after.to_block();
    let mut edits = Vec::with_capacity(2);
    let source = match (creative, payment) {
        (false, Some(payment)) => {
            let edit = parse_edits(std::slice::from_ref(payment), false)?.pop()?;
            if edit.slot >= PlayerInventory::MAIN_SIZE
                || edit.expected.is_empty()
                || edit.expected.item_count > edit.expected.get_max_stack_size()
                || !same(
                    &edit.replacement,
                    &edit.expected.copy_with_count(edit.expected.item_count - 1),
                )
                || Block::from_item_id(edit.expected.item.id) != Some(block)
            {
                return None;
            }
            let source = edit.expected.copy_with_count(1);
            edits.push(edit);
            source
        }
        (true, None) if guard.is_some() => ItemStack::new(1, Item::from_id(block.item_id)?),
        _ => return None,
    };
    if let Some(guard) = guard {
        let edit = parse_edits(std::slice::from_ref(guard), false)?.pop()?;
        if !PlayerInventory::is_valid_hotbar_index(edit.slot)
            || edit.expected.is_empty()
            || !same(&edit.expected, &edit.replacement)
            || edits.iter().any(|payment| payment.slot == edit.slot)
        {
            return None;
        }
        edits.push(edit);
    }
    Some((source, edits))
}

pub unsafe extern "C" fn place_plain_player_block(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlainPlayerPlacement,
) -> bool {
    use crate::interaction::TransactionAccess;
    use pumpkin_data::BlockDirection;
    use pumpkin_protocol::{codec::var_int::VarInt, java::server::play::SUseItemOn};
    use pumpkin_util::{GameMode, math::vector3::Vector3};

    // SAFETY: only borrowed world, player and initialized request for this call.
    let (Some(world), Some(player), Some(request)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            request.as_ref(),
        )
    }) else {
        return false;
    };
    let mode = player.gamemode.load();
    if !matches!(mode, GameMode::Survival | GameMode::Creative)
        || !player.living_entity.is_alive()
        || !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let (Some((before, after)), Some(face), Some(server), Some(live)) = (
        plain_placement_states(request),
        BlockDirection::all()
            .get(usize::from(request.face))
            .copied(),
        world.server.upgrade(),
        world.get_player_by_uuid(player.gameprofile.id),
    ) else {
        return false;
    };
    let pos = crate::content::block_pos(request.position);
    if !std::ptr::eq(live.as_ref(), player)
        || world.get_block_state_id_if_loaded(&pos) != Some(before)
    {
        return false;
    }
    // SAFETY: the optional slot descriptors also remain borrowed until return.
    let (payment, guard) = unsafe { (request.payment.as_ref(), request.guard.as_ref()) };
    let Some((source, edits)) =
        plain_placement_edits(after, mode == GameMode::Creative, payment, guard)
    else {
        return false;
    };
    let hit = SUseItemOn {
        hand: VarInt(0),
        position: pos,
        face: VarInt(i32::from(face.to_index())),
        cursor_pos: Vector3::new(0.5, 0.5, 0.5),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(0),
    };
    let mut edits = Some(edits);
    server
        .block_registry
        .place_player_block_journaled(&live, &source, &hit, face, &mut |cells| {
            let [cell] = cells else {
                return false;
            };
            if cell.position != pos
                || cell.before != before
                || cell.after != after
                || cell.entity.is_some()
                || player.gamemode.load() != mode
            {
                return false;
            }
            let Some(edits) = edits.take() else {
                return false;
            };
            settle_player_cells_with_access(
                world,
                player,
                edits,
                PlayerCellPlan::AdmittedPlacement(
                    vec![pumpkin_core::block::registry::JournaledPlacementCell {
                        position: pos,
                        before,
                        after,
                        entity: None,
                    }],
                    1,
                ),
                None,
                &TransactionAccess::Live,
            )
        })
        .is_some()
}

pub unsafe extern "C" fn compare_player_output(
    raw: WorldRef,
    actor: EntityRef,
    output: *const abi::PlayerCellOutput,
) -> bool {
    // SAFETY: the caller lends the handles and descriptor for this call.
    unsafe { compare_player_output_impl(raw, actor, output, false) }
}

pub unsafe extern "C" fn compare_player_cells(
    raw: WorldRef,
    actor: EntityRef,
    output: *const abi::PlayerCellOutput,
) -> bool {
    // SAFETY: the caller lends the handles and descriptor for this call.
    unsafe { compare_player_output_impl(raw, actor, output, true) }
}

unsafe fn compare_player_output_impl(
    raw: WorldRef,
    actor: EntityRef,
    output: *const abi::PlayerCellOutput,
    optional_output: bool,
) -> bool {
    // SAFETY: these handles and the descriptor are borrowed for the call.
    let (Some(world), Some(player), Some(output)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            output.as_ref(),
        )
    }) else {
        return false;
    };
    let limit = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
    if !(1..=41).contains(&output.slot_count)
        || !(1..=limit).contains(&output.cell_count)
        || output.drop_count > limit
        || (!optional_output && output.drop_count == 0)
        || output.slots.is_null()
        || output.cells.is_null()
        || (output.drop_count != 0 && output.drops.is_null())
        || !std::ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || !player.living_entity.is_alive()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller lends the bounded arrays during the call.
    let (slots, cells, drops) = unsafe {
        (
            std::slice::from_raw_parts(output.slots, output.slot_count),
            std::slice::from_raw_parts(output.cells, output.cell_count),
            if output.drop_count == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(output.drops, output.drop_count)
            },
        )
    };
    let (Some(edits), Some(cells), Some(drops)) = (
        parse_edits(slots, true),
        cells
            .iter()
            .map(|cell| menu_checkpoint::transfer::block::decode_output_cell(world, player, cell))
            .collect::<Option<Vec<_>>>(),
        drops
            .iter()
            .map(|&drop| parse_stack(drop).and_then(|stack| player_drop(world, player, stack)))
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    let plan = PlayerCellPlan::Output(cells, drops);
    if optional_output
        && let Some(hands) = crate::interaction::transaction_ordinary_item_hands(player)
    {
        if !edits.iter().any(|edit| edit.slot == hands.held_slot()) {
            return false;
        }
        return settle_player_cells_with_access(
            world,
            player,
            edits,
            plan,
            None,
            &crate::interaction::TransactionAccess::Item(hands),
        );
    }
    settle_player_cells(world, player, edits, plan, None)
}

/// Commit physical player-slot edits with one validated plain-cell transition.
pub unsafe fn compare_player_plain_cell(
    raw: WorldRef,
    actor: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    cell: Option<pumpkin_core::block::registry::JournaledPlacementCell>,
) -> bool {
    let Some(cell) = cell else {
        // SAFETY: the caller supplies the borrowed handles and slot descriptors.
        return unsafe { compare(raw, actor, slots, count, std::ptr::null()) };
    };
    if !(1..=41).contains(&count) || slots.is_null() || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller supplies the borrowed handles and bounded slot descriptors.
    let (Some(world), Some(player), Some(edits)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            parse_edits(std::slice::from_raw_parts(slots, count), true),
        )
    }) else {
        return false;
    };
    std::ptr::eq(world, player.world().as_ref())
        && settle_player_cells(
            world,
            player,
            edits,
            PlayerCellPlan::Placement(vec![cell]),
            None,
        )
}

pub unsafe extern "C" fn compare_player_placement(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the host ABI lends the handles and arrays for this call.
    unsafe {
        compare_player_cell_states(
            raw,
            player,
            slots,
            slot_count,
            cells,
            cell_count,
            archive,
            decode_player_placement,
        )
    }
}

pub unsafe extern "C" fn compare_player_admitted_placement(
    raw: WorldRef,
    player: EntityRef,
    placement: *const abi::AdmittedCellPlacement,
) -> bool {
    // SAFETY: the caller borrows the initialized descriptor during this call.
    let Some(placement) = (unsafe { placement.as_ref() }) else {
        return false;
    };
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&placement.cell_count)
        || placement.collision_mask == 0
        || u16::from(placement.collision_mask) >> placement.cell_count != 0
    {
        return false;
    }
    // SAFETY: the shared comparison validates the borrowed descriptor arrays.
    unsafe {
        compare_player_cell_states(
            raw,
            player,
            placement.slots,
            placement.slot_count,
            placement.cells,
            placement.cell_count,
            placement.archive,
            |cells| {
                let PlayerCellPlan::Placement(plan) = decode_player_placement(cells)? else {
                    return None;
                };
                Some(PlayerCellPlan::AdmittedPlacement(
                    plan,
                    placement.collision_mask,
                ))
            },
        )
    }
}

pub unsafe extern "C" fn compare_player_replacement(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the host ABI lends the handles and arrays for this call.
    unsafe {
        compare_player_cell_states(
            raw,
            player,
            slots,
            slot_count,
            cells,
            cell_count,
            archive,
            decode_player_replacement,
        )
    }
}

pub unsafe extern "C" fn compare_player_removal(
    raw: WorldRef,
    actor: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if !archive.is_null() {
        return false;
    }
    // SAFETY: retain the legacy prohibition on protected source cells.
    unsafe { remove_player_cells(raw, actor, slots, slot_count, cells, cell_count, archive) }
}

pub unsafe extern "C" fn compare_player_archived_removal(
    raw: WorldRef,
    actor: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: a non-null descriptor is lent for this call.
    if !unsafe { archive.as_ref() }.is_some_and(|edit| edit.expected_present) {
        return false;
    }
    // SAFETY: each cell is checked against this archive before settlement.
    unsafe { remove_player_cells(raw, actor, slots, slot_count, cells, cell_count, archive) }
}

unsafe fn remove_player_cells(
    raw: WorldRef,
    actor: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if cells.is_null() || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count) {
        return false;
    }
    // SAFETY: the handles and bounded cell descriptors are borrowed for this call.
    let (Some(world), Some(player), cells) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            std::slice::from_raw_parts(cells, cell_count),
        )
    }) else {
        return false;
    };
    // SAFETY: both entry points lend the descriptor until this transaction ends.
    let owner = if let Some(edit) = unsafe { archive.as_ref() } {
        let Some(key) = saved_data::transfer_key_name(edit.key) else {
            return false;
        };
        let Some((owner, _)) = key.split_once(':') else {
            return false;
        };
        Some(owner.to_owned())
    } else {
        None
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || cells.iter().any(|cell| {
            let position = crate::content::block_pos(cell.position);
            if let Some(owner) = owner.as_deref() {
                let Some(state) = BlockStateId::from_runtime_id(cell.state) else {
                    return true;
                };
                if !player.living_entity.is_alive()
                    || !world.is_in_build_limit(position)
                    || !player.can_interact_with_block_at(&position, 0.0)
                    || crate::content::block_owner(pumpkin_data::Block::from_state_id(state))
                        != Some(owner)
                {
                    return true;
                }
            }
            !crate::lock(&world.worldborder).contains_block(cell.position.x, cell.position.z)
                || world.is_in_spawn_protection(player, &position)
                || BlockStateId::from_runtime_id(cell.state).is_none_or(|state| {
                    !pumpkin_core::block::registry::player_block_allowed(
                        world, player, position, state, false,
                    )
                })
        })
    {
        return false;
    }
    // SAFETY: the validated arrays and handles remain borrowed for the transaction.
    unsafe {
        compare_player_cell_states(
            raw,
            actor,
            slots,
            slot_count,
            cells.as_ptr(),
            cell_count,
            archive,
            |cells| {
                if owner.is_none() {
                    return decode_player_removal(cells);
                }
                cells
                    .iter()
                    .map(menu_checkpoint::transfer::block::decode_break_output_removal)
                    .collect::<Option<Vec<_>>>()
                    .map(PlayerCellPlan::Replacement)
            },
        )
    }
}

#[allow(clippy::too_many_arguments)] // The shared ABI passes borrowed pointer/count pairs.
unsafe fn compare_player_cell_states(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::OutputCellEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
    decode: impl FnOnce(&[abi::OutputCellEdit]) -> Option<PlayerCellPlan>,
) -> bool {
    if !(1..=41).contains(&slot_count)
        || slots.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count)
        || cells.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the handles and bounded descriptor arrays are borrowed during this call.
    let (Some(world), Some(player), Some(edits), cells) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(player).and_then(EntityBase::get_player),
            parse_edits(std::slice::from_raw_parts(slots, slot_count), true),
            std::slice::from_raw_parts(cells, cell_count),
        )
    }) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    let Some(plan) = decode(cells) else {
        return false;
    };
    // SAFETY: a non-null archive descriptor is borrowed for this call.
    settle_player_cells(world, player, edits, plan, unsafe { archive.as_ref() })
}

fn decode_player_placement(cells: &[abi::OutputCellEdit]) -> Option<PlayerCellPlan> {
    use pumpkin_core::block::registry::JournaledPlacementCell;

    cells
        .iter()
        .map(|cell| {
            let before = BlockStateId::from_runtime_id(cell.state)?;
            let after = BlockStateId::from_runtime_id(cell.replacement_state)?;
            if cell.incarnation != 0
                || cell.expected.len != 0
                || !before.is_vanilla()
                || !before.to_state().replaceable()
                || before.to_state().has_block_entity()
                || after.is_vanilla()
            {
                return None;
            }
            Some(JournaledPlacementCell {
                position: crate::content::block_pos(cell.position),
                before,
                after,
                entity: crate::block_output::optional_entity(cell.replacement)?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .map(PlayerCellPlan::Placement)
}

fn decode_player_replacement(cells: &[abi::OutputCellEdit]) -> Option<PlayerCellPlan> {
    cells
        .iter()
        .map(menu_checkpoint::transfer::block::decode_replacement)
        .collect::<Option<Vec<_>>>()
        .map(PlayerCellPlan::Replacement)
}

fn decode_player_removal(cells: &[abi::OutputCellEdit]) -> Option<PlayerCellPlan> {
    cells
        .iter()
        .map(menu_checkpoint::transfer::block::decode_removal)
        .collect::<Option<Vec<_>>>()
        .map(PlayerCellPlan::Replacement)
}

// Protected blocks keep their contents in the owning mod's archive. Only an
// exact edit of that archive can create them through an admitted placement.
fn admits_destination(state: BlockStateId, archive: Option<&abi::OutputArchiveEdit>) -> bool {
    if !pumpkin_core::world::is_protected_cell(state) {
        return true;
    }
    let Some(owner) = crate::content::block_owner(pumpkin_data::Block::from_state_id(state)) else {
        return false;
    };
    archive
        .and_then(|edit| crate::saved_data::transfer_key_name(edit.key))
        .is_some_and(|key| key.split_once(':').is_some_and(|(id, _)| id == owner))
}

pub(super) fn settle_player_cells(
    world: &World,
    player: &Player,
    edits: Vec<Edit>,
    plan: PlayerCellPlan,
    archive: Option<&abi::OutputArchiveEdit>,
) -> bool {
    if let PlayerCellPlan::AdmittedPlacement(cells, _) = &plan
        && (!player.may_build()
            || !player.living_entity.is_alive()
            || cells.iter().any(|cell| {
                !world.is_in_build_limit(cell.position)
                    || world.is_in_spawn_protection(player, &cell.position)
                    || pumpkin_core::world::is_protected_cell(cell.before)
                    || !admits_destination(cell.after, archive)
                    || !pumpkin_core::block::registry::player_block_allowed(
                        world,
                        player,
                        cell.position,
                        cell.after,
                        true,
                    )
            }))
    {
        return false;
    }
    let Ok(staged) = crate::interaction::transaction_hand(player) else {
        return false;
    };
    settle_player_cells_with_access(world, player, edits, plan, archive, &staged)
}

/// A face-pattern call has already authenticated the exact hand and bounded the nine states.
/// Reuse ordinary cell and player checkpoints; do not widen any public general CAS limit.
pub fn settle_face_pattern(
    world: &World,
    player: &Player,
    hand: crate::interaction::TransactionHand,
    edit: Edit,
    cells: Vec<menu_checkpoint::transfer::block::CellSettlement>,
) -> bool {
    cells.len() == 9
        && settle_player_cells_with_access(
            world,
            player,
            vec![edit],
            PlayerCellPlan::Replacement(cells),
            None,
            &crate::interaction::TransactionAccess::Block(hand),
        )
}

pub(super) fn settle_player_cells_with_access(
    world: &World,
    player: &Player,
    edits: Vec<Edit>,
    plan: PlayerCellPlan,
    archive: Option<&abi::OutputArchiveEdit>,
    staged: &crate::interaction::TransactionAccess,
) -> bool {
    use menu_checkpoint::transfer::block::{
        settle_content_entities_with_player, settle_growth_with_player,
        settle_placement_with_player, settle_replacements_with_player,
    };

    let archive = match archive {
        Some(archive) => {
            let Some(edit) = crate::block_output::archive_edit(archive) else {
                return false;
            };
            Some(edit)
        }
        None => None,
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let changes = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let prepared = prepare(player.inventory(), &edits)?;
            if edits
                .iter()
                .any(|edit| !staged.matches(player, edit.slot, &edit.expected))
            {
                return None;
            }
            let (checkpoint, metadata) = direct_player_checkpoint(
                player,
                &prepared,
                save,
                &edits,
                saved_data::world_save_path(world),
            )?;
            let publish = || {
                player.menu_checkpoint.store(metadata);
                prepared.commit(&edits);
                for edit in &edits {
                    if !same(&edit.expected, &edit.replacement)
                        || matches!(staged, crate::interaction::TransactionAccess::Item(hands)
                            if hands.held_slot() == edit.slot)
                    {
                        staged.mirror(edit.slot, &edit.replacement);
                    }
                }
            };
            match plan {
                PlayerCellPlan::Existing(cells) => settle_content_entities_with_player(
                    world, &cells, archive, player, checkpoint, publish,
                )
                .map(|()| Vec::new()),
                PlayerCellPlan::Placement(cells) => settle_placement_with_player(
                    world, &cells, archive, player, checkpoint, None, publish,
                ),
                PlayerCellPlan::AdmittedPlacement(cells, mask) => settle_placement_with_player(
                    world,
                    &cells,
                    archive,
                    player,
                    checkpoint,
                    Some(mask),
                    publish,
                ),
                PlayerCellPlan::Replacement(cells) => settle_replacements_with_player(
                    world,
                    &cells,
                    archive.into_iter().collect(),
                    player,
                    checkpoint,
                    publish,
                ),
                PlayerCellPlan::Growth(cell, drops) => {
                    settle_growth_with_player(world, &cell, drops, player, checkpoint, publish)
                }
                PlayerCellPlan::Output(cells, drops) => settle_replacements_with_player(
                    world, &cells, drops, player, checkpoint, publish,
                ),
            }
            .ok()
        });
    let Some(changes) = changes else {
        return false;
    };
    for change in changes {
        change.publish(world);
    }
    sync_slot_edits(player, edits);
    true
}
