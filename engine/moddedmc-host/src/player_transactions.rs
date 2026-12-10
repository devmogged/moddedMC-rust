//! Guarded player inventory edits with an optional custom entity participant.
use std::sync::{Arc, Mutex, MutexGuard, RwLockWriteGuard};

use crate::menu_checkpoint::{
    self, DropPlan, Image,
    transfer::{
        Edit as TransferEdit, ReplayError, Storage, Target, Transfer,
        block::LiveCellStorage,
        entity::{self, LiveEntityStorage},
    },
};
use crate::saved_data::{self, ExternalCheckpoint, TransferOutcome};
use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::{Entity, player::Player};
use pumpkin_core::{
    entity::{EntityBase, interaction::InteractionEntity},
    world::{BlockCellChange, BlockCellSnapshot, World},
};
use pumpkin_data::{
    BlockStateId,
    data_component::DataComponent,
    data_component_impl::{EnchantmentsImpl, EquippableImpl, StoredEnchantmentsImpl, get_mut},
    item_stack::ItemStack,
};
use pumpkin_inventory::native_menu::MenuSave;
use pumpkin_inventory::{
    entity_equipment::EntityEquipment, player::player_inventory::PlayerInventory,
    screen_handler::InventoryPlayer,
};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer, java::client::play::CSetCursorItem,
};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

pub mod custody;
pub mod managed_mob;
pub mod mob_replacement;

#[derive(Clone, Copy)]
pub enum PickupHook {
    Legacy(abi::ItemPickupFn),
    Journaled(abi::JournaledItemPickupFn),
}

#[derive(Clone, Copy)]
enum BlockPickHook {
    Legacy(abi::BlockPickFn),
    Journaled(abi::JournaledBlockPickFn),
}

static PICKUP: Mutex<Vec<PickupHook>> = Mutex::new(Vec::new());
static BLOCK_PICK: Mutex<Vec<BlockPickHook>> = Mutex::new(Vec::new());

pub static PAIR_SLOTS: abi::PlayerPairSlotsV1 = abi::PlayerPairSlotsV1 {
    size: size_of::<abi::PlayerPairSlotsV1>(),
    compare: compare_pair_slots,
};

pub static CROSS_WORLD_PAIR_SLOTS: abi::CrossWorldPlayerPairSlotsV1 =
    abi::CrossWorldPlayerPairSlotsV1 {
        size: size_of::<abi::CrossWorldPlayerPairSlotsV1>(),
        compare: compare_cross_world_pair_slots,
    };

unsafe extern "C" fn compare_pair_slots(
    world: WorldRef,
    first: EntityRef,
    first_slot: *const abi::PlayerSlotEdit,
    second: EntityRef,
    second_slot: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: the v1 caller borrows both players in this one world.
    unsafe { compare_cross_world_pair_slots(world, first, first_slot, world, second, second_slot) }
}

unsafe extern "C" fn compare_cross_world_pair_slots(
    world: WorldRef,
    first: EntityRef,
    first_slot: *const abi::PlayerSlotEdit,
    other: WorldRef,
    second: EntityRef,
    second_slot: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: both entity and world handles and slot descriptors are borrowed.
    let (Some(world), Some(first), Some(first_slot), Some(other), Some(second), Some(second_slot)) =
        (unsafe {
            (
                crate::content::world(world),
                crate::content::entity(first).and_then(EntityBase::get_player),
                first_slot.as_ref(),
                crate::content::world(other),
                crate::content::entity(second).and_then(EntityBase::get_player),
                second_slot.as_ref(),
            )
        })
    else {
        return false;
    };
    let (Some(first_edits), Some(second_edits)) = (
        parse_edits(std::slice::from_ref(first_slot), false),
        parse_edits(std::slice::from_ref(second_slot), false),
    ) else {
        return false;
    };
    if first.gameprofile.id == second.gameprofile.id
        || !can_compare_pair_slot(world, first)
        || !can_compare_pair_slot(other, second)
        || !same_pair_save(world, other)
    {
        return false;
    }
    let ((first, first_edits), (second, second_edits)) =
        if first.gameprofile.id < second.gameprofile.id {
            ((first, first_edits), (second, second_edits))
        } else {
            ((second, second_edits), (first, first_edits))
        };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let storage = &server.player_data_storage;
    let path = saved_data::world_save_path(world);
    storage
        .with_transfer_save(first, |first_save| {
            storage.with_transfer_save(second, |second_save| {
                let first_prepared = prepare(first.inventory(), &first_edits)?;
                let second_prepared = prepare(second.inventory(), &second_edits)?;
                let (first_checkpoint, first_marker) = direct_player_checkpoint(
                    first,
                    &first_prepared,
                    first_save,
                    &first_edits,
                    path.clone(),
                )?;
                let (second_checkpoint, second_marker) = direct_player_checkpoint(
                    second,
                    &second_prepared,
                    second_save,
                    &second_edits,
                    path.clone(),
                )?;
                let stages = [first_checkpoint, second_checkpoint];
                let mut edits = Vec::with_capacity(stages.len());
                for stage in stages {
                    if storage
                        .save_menu_preimage(&stage.player, stage.before_order, stage.before_nbt)
                        .is_err()
                    {
                        return None;
                    }
                    edits.push(TransferEdit {
                        target: Target::Player(stage.player),
                        before: Some(stage.before),
                        after: Some(stage.after),
                    });
                }
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits,
                };
                match saved_data::commit_transfer(
                    &path,
                    &transfer,
                    &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
                ) {
                    TransferOutcome::Rejected(_) => return None,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("paired player slots require recovery")
                    }
                    TransferOutcome::Applied => {}
                }
                first.menu_checkpoint.store(first_marker);
                second.menu_checkpoint.store(second_marker);
                first_prepared.commit(&first_edits);
                second_prepared.commit(&second_edits);
                Some(())
            })
        })
        .map(|()| {
            sync_slot_edits(first, first_edits);
            sync_slot_edits(second, second_edits);
        })
        .is_some()
}

fn same_pair_save(world: &World, other: &World) -> bool {
    std::ptr::eq(world, other)
        || (world.server.ptr_eq(&other.server)
            && saved_data::world_save_path(world) == saved_data::world_save_path(other))
}

fn can_compare_pair_slot(world: &World, player: &Player) -> bool {
    std::ptr::eq(world, player.world().as_ref())
        && world
            .get_player_by_uuid(player.gameprofile.id)
            .is_some_and(|live| std::ptr::eq(live.as_ref(), player))
        && player.living_entity.is_alive()
        && !crate::interaction::has_staged_hand_use(player)
}

pub static TRANSFER_HOOKS: abi::ItemTransferHooksV1Journaled = abi::ItemTransferHooksV1Journaled {
    base: abi::ItemTransferHooksV1 {
        size: size_of::<abi::ItemTransferHooksV1Journaled>(),
        on_pickup,
        on_block_pick,
    },
    on_journaled_pickup,
    on_block_pick_journaled,
};

pub static ARCHIVE_TRANSFER: abi::ArchiveItemTransferV1 = abi::ArchiveItemTransferV1 {
    size: size_of::<abi::ArchiveItemTransferV1>(),
    compare: compare_archive,
    read_archive: saved_data::read_transfer_value,
    snapshot_player,
};

pub static ARCHIVE_TRANSFER_V2: abi::ArchiveItemTransferV2 = abi::ArchiveItemTransferV2 {
    size: size_of::<abi::ArchiveItemTransferV2>(),
    compare: compare_archive,
    read_archive: saved_data::read_transfer_value,
    snapshot_player,
    compare_cell: compare_archive_cell,
};

pub static ARCHIVE_TRANSFER_V3: abi::ArchiveItemTransferV3 = abi::ArchiveItemTransferV3 {
    base: abi::ArchiveItemTransferV2 {
        size: size_of::<abi::ArchiveItemTransferV3>(),
        compare: compare_archive,
        read_archive: saved_data::read_transfer_value,
        snapshot_player,
        compare_cell: compare_archive_cell,
    },
    foreign_player_clear,
};

pub static ARCHIVE_TRANSFER_V4: abi::ArchiveItemTransferV4 = abi::ArchiveItemTransferV4 {
    base: abi::ArchiveItemTransferV3 {
        base: abi::ArchiveItemTransferV2 {
            size: size_of::<abi::ArchiveItemTransferV4>(),
            compare: compare_archive,
            read_archive: saved_data::read_transfer_value,
            snapshot_player,
            compare_cell: compare_archive_cell,
        },
        foreign_player_clear,
    },
    compare_with_delay: compare_archive_with_delay,
};

pub static ARCHIVE_TRANSFER_V6: abi::ArchiveItemTransferV6 = abi::ArchiveItemTransferV6 {
    base: abi::ArchiveItemTransferV5 {
        base: abi::ArchiveItemTransferV4 {
            base: abi::ArchiveItemTransferV3 {
                base: abi::ArchiveItemTransferV2 {
                    size: size_of::<abi::ArchiveItemTransferV6>(),
                    ..ARCHIVE_TRANSFER_V2
                },
                foreign_player_clear,
            },
            compare_with_delay: compare_archive_with_delay,
        },
        compare_placement: compare_archive_placement,
    },
    compare_levels: compare_archive_levels,
    compare_points: compare_archive_points,
};

pub static EQUIPPED_ARCHIVE_TRANSACTIONS: abi::EquippedArchiveTransactionV1 =
    abi::EquippedArchiveTransactionV1 {
        size: size_of::<abi::EquippedArchiveTransactionV1>(),
        compare: compare_equipped_archive,
        compare_item_use: compare_item_use_archive,
    };

unsafe extern "C" fn foreign_player_clear(
    raw: WorldRef,
    except: i32,
    ctx: *mut std::ffi::c_void,
    conflicts: unsafe extern "C" fn(*mut std::ffi::c_void, Str) -> bool,
) -> bool {
    // SAFETY: the world and callback context are borrowed by this invocation.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let scan = |image: &Image| -> bool {
        image
            .slots
            .iter()
            .chain(std::iter::once(&image.cursor))
            .all(|stack| {
                if stack.is_empty() {
                    return true;
                }
                let Some(nbt) = stack.to_nbt() else {
                    return false;
                };
                let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
                // SAFETY: stack bytes and predicate context are live for this callback.
                !unsafe { conflicts(ctx, Str::new(&bytes)) }
            })
    };
    let mut live = std::collections::HashSet::new();
    let worlds = server.worlds.load();
    for level in worlds.iter() {
        for player in level.players.load().iter() {
            let id = player.gameprofile.id;
            if !live.insert(id) {
                return false;
            }
            if player.entity_id() == except {
                continue;
            }
            let image = server
                .player_data_storage
                .with_transfer_save(player, |save| {
                    let prepared = prepare(player.inventory(), &[])?;
                    let image = Image::from_nbt(id, &save.nbt)?;
                    prepared.matches_image(&image).then_some(image)
                });
            if !image.as_ref().is_some_and(&scan) {
                return false;
            }
        }
    }
    let Ok(ids) = server.player_data_storage.persisted_player_ids() else {
        return false;
    };
    for id in ids {
        if live.contains(&id) {
            continue;
        }
        let Ok(Some(nbt)) = server.player_data_storage.load_persisted_data(&id) else {
            return false;
        };
        let Some(image) = Image::from_nbt(id, &nbt) else {
            return false;
        };
        if !scan(&image) {
            return false;
        }
    }
    true
}

unsafe extern "C" fn snapshot_player(raw: EntityRef, out: abi::Sink) -> bool {
    // SAFETY: entity is borrowed for the call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if crate::interaction::has_staged_hand_use(player) {
        return false;
    }
    let Some(server) = player.world().server.upgrade() else {
        return false;
    };
    let image = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let prepared = prepare(player.inventory(), &[])?;
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            prepared.matches_image(&image).then_some(image)
        });
    let Some(image) = image else {
        return false;
    };
    emit_snapshot(&image, &out)
}

fn emit_snapshot(image: &Image, out: &abi::Sink) -> bool {
    let Some(fields) = image
        .slots
        .iter()
        .chain(std::iter::once(&image.cursor))
        .map(|stack| {
            if stack.is_empty() {
                Some(Vec::new())
            } else {
                Some(
                    pumpkin_nbt::Nbt::from(stack.to_nbt()?)
                        .write_canonical()
                        .to_vec(),
                )
            }
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    for (index, bytes) in fields.iter().enumerate() {
        // SAFETY: output borrows the field bytes only for the call.
        unsafe { (out.put)(out.ctx, index as u64, Str::new(bytes)) };
    }
    // SAFETY: the selected byte lives through the synchronous callback.
    unsafe { (out.put)(out.ctx, 42, Str::new(&[image.selected])) };
    true
}

struct ItemDebit<'a> {
    item: &'a pumpkin_core::entity::item::ItemEntity,
    id: Uuid,
    before: ItemStack,
    after: ItemStack,
    allow_finite_delay: bool,
}

const fn pickup_delay_allowed(delay: i16, allow_finite_delay: bool) -> bool {
    delay == 0 || (allow_finite_delay && delay != i16::MAX)
}

fn valid_debit(before: &ItemStack, after: &ItemStack) -> bool {
    !before.is_empty()
        && (after.is_empty()
            || (after.item_count < before.item_count
                && after.are_items_and_components_equal(before)))
}

pub fn debit_record(
    record: &NbtCompound,
    id: Uuid,
    before: &ItemStack,
    replacement: &ItemStack,
    allow_finite_delay: bool,
) -> Result<Option<NbtCompound>, ()> {
    if !valid_debit(before, replacement)
        || record.get_uuid("UUID") != Some(id)
        || record.get_string("id") != Some("minecraft:item")
        || record.get_compound("Item") != before.to_nbt().as_ref()
        || !record
            .get_numeric_short("PickupDelay")
            .is_some_and(|delay| pickup_delay_allowed(delay, allow_finite_delay))
        || record
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return Err(());
    }
    if replacement.is_empty() {
        return Ok(None);
    }
    let mut after = record.clone();
    after.put_compound("Item", replacement.to_nbt().ok_or(())?);
    Ok(Some(after))
}

struct ArchiveCell {
    placement: bool,
    position: BlockPos,
    before: BlockCellSnapshot,
    state: BlockStateId,
    entity: Option<NbtCompound>,
}

fn parse_archive_cell(cell: &abi::ArchiveCellEdit) -> Option<ArchiveCell> {
    if (cell.incarnation == 0) != (cell.expected.len == 0)
        || cell.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || cell.replacement.len > abi::MAX_BLOCK_ENTITY_BYTES
        || (cell.expected.len != 0 && cell.expected.ptr.is_null())
        || (cell.replacement.len != 0 && cell.replacement.ptr.is_null())
    {
        return None;
    }
    let read = |raw: Str| {
        if raw.len == 0 {
            Some(None)
        } else {
            // SAFETY: the bounded descriptor bytes are borrowed until return.
            crate::content::read_nbt(unsafe { raw.bytes() }).map(Some)
        }
    };
    Some(ArchiveCell {
        placement: false,
        position: crate::content::block_pos(cell.position),
        before: BlockCellSnapshot {
            state: BlockStateId::from_runtime_id(cell.state)?,
            incarnation: cell.incarnation,
            entity: read(cell.expected)?,
        },
        state: BlockStateId::from_runtime_id(cell.replacement_state)?,
        entity: read(cell.replacement)?,
    })
}

fn complete_archive(outcome: TransferOutcome) -> Option<()> {
    match outcome {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("archive item transfer requires recovery")
        }
        TransferOutcome::Applied => Some(()),
    }
}

/// A death claim retires all native inventory slots (including vanishing
/// stacks), but preserves the cursor and selected slot. The archive record
/// and this player image share a single durable transfer decision.
pub fn death_claim_transfer(
    before: &Image,
    drops: &[pumpkin_core::entity::player::PlayerInventoryDrop],
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
) -> Option<(Transfer, Image)> {
    if drops.is_empty() || before.slots.len() != 41 || expected.as_ref() == Some(&replacement) {
        return None;
    }
    let mut seen = [false; 41];
    for drop in drops {
        let slot = usize::try_from(drop.slot).ok()?;
        if drop.stack.is_empty()
            || std::mem::replace(seen.get_mut(slot)?, true)
            || !same(before.slots.get(slot)?, &drop.stack)
        {
            return None;
        }
    }
    if before.slots.iter().zip(seen).any(|(stack, present)| {
        pumpkin_core::entity::player::PlayerInventoryDrop::would_drop(stack) != present
    }) {
        return None;
    }
    let after = Image {
        player: before.player,
        revision: before.revision.checked_add(1)?,
        selected: before.selected,
        slots: vec![ItemStack::EMPTY.clone(); 41],
        cursor: before.cursor.clone(),
    };
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Archive(key),
                before: expected,
                after: Some(replacement),
            },
            TransferEdit {
                target: Target::Player(before.player),
                before: Some(before.encode()?),
                after: Some(after.encode()?),
            },
        ],
    };
    Some((transfer, after))
}

/// Commit a claim while the full death inventory is still owned by the player.
/// The native hook must suppress its normal removal and drops on success.
pub fn commit_death_claim(
    world: &World,
    player: &Player,
    drops: &[pumpkin_core::entity::player::PlayerInventoryDrop],
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
) -> Option<()> {
    let server = world.server.upgrade()?;
    if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
    {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let mut prepared = prepare(player.inventory(), &[])?;
            let id = player.gameprofile.id;
            let before = Image::from_nbt(id, &save.nbt)?;
            if !prepared.matches_image(&before)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            let (transfer, after) =
                death_claim_transfer(&before, drops, key, expected, replacement)?;
            let mut nbt = save.nbt.clone();
            after.write_nbt(&mut nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if Image::from_nbt(id, &persisted)?.encode()? != before.encode()? {
                return None;
            }
            complete_archive(saved_data::commit_transfer(
                &saved_data::world_save_path(world),
                &transfer,
                &mut menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
            ))?;
            // Nothing fallible remains after the durable decision. Keep the save
            // fence until the live inventory and its checkpoint match disk.
            player.menu_checkpoint.store(metadata);
            prepared.main.fill(ItemStack::EMPTY.clone());
            for slot in PlayerInventory::MAIN_SIZE..=PlayerInventory::OFF_HAND_SLOT {
                prepared
                    .equipment
                    .equipment
                    .remove(&prepared.inventory.equipment_slots[&slot]);
            }
            Some(())
        })
}

struct ArchiveCommit {
    cell_change: Option<BlockCellChange>,
    experience_notification: Option<(i32, i32)>,
}

fn archive_player_transfer(
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
    player: Uuid,
    before: Vec<u8>,
    after: Vec<u8>,
) -> Transfer {
    Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Archive(key),
                before: expected,
                after: Some(replacement),
            },
            TransferEdit {
                target: Target::Player(player),
                before: Some(before),
                after: Some(after),
            },
        ],
    }
}

fn apply_cursor_edit(
    image: &mut Image,
    live: &ItemStack,
    expected: &ItemStack,
    replacement: ItemStack,
) -> Option<()> {
    if !same(live, expected) {
        return None;
    }
    image.cursor = replacement;
    Some(())
}

fn apply_archive_slot_edits(image: &mut Image, slots: &[Edit]) -> Option<()> {
    for edit in slots {
        if !same(image.slots.get(edit.slot)?, &edit.expected) {
            return None;
        }
    }
    for edit in slots {
        image.slots[edit.slot] = edit.replacement.clone();
    }
    Some(())
}

#[cfg(test)]
pub fn fixture_equipped_compare_transfer(
    image: Image,
    key: &str,
    slots: &[abi::PlayerSlotEdit],
    expected: Vec<u8>,
    replacement: Vec<u8>,
) -> Option<Transfer> {
    fixture_compare_transfer(image, key, slots, true, expected, replacement)
}

#[cfg(test)]
pub fn fixture_plain_compare_transfer(
    image: Image,
    key: &str,
    slots: &[abi::PlayerSlotEdit],
    expected: Vec<u8>,
    replacement: Vec<u8>,
) -> Option<Transfer> {
    fixture_compare_transfer(image, key, slots, false, expected, replacement)
}

#[cfg(test)]
fn fixture_compare_transfer(
    mut image: Image,
    key: &str,
    slots: &[abi::PlayerSlotEdit],
    equipped: bool,
    expected: Vec<u8>,
    replacement: Vec<u8>,
) -> Option<Transfer> {
    let slots = parse_edits(slots, equipped)?;
    let before = image.encode()?;
    apply_archive_slot_edits(&mut image, &slots)?;
    image.revision = image.revision.checked_add(1)?;
    Some(archive_player_transfer(
        key.to_owned(),
        Some(expected),
        replacement,
        image.player,
        before,
        image.encode()?,
    ))
}

fn changes_staged_hand(slots: &[Edit], contains: impl Fn(usize) -> bool) -> bool {
    slots
        .iter()
        .any(|edit| contains(edit.slot) && !same(&edit.expected, &edit.replacement))
}

#[cfg(test)]
pub fn fixture_item_use_compare_transfer(
    image: Image,
    key: &str,
    slots: &[abi::PlayerSlotEdit],
    expected: Vec<u8>,
    replacement: Vec<u8>,
    phased: bool,
) -> Option<Transfer> {
    let selected = usize::from(image.selected);
    if !changes_staged_hand(&parse_edits(slots, true)?, |slot| {
        slot == selected || (phased && slot == PlayerInventory::OFF_HAND_SLOT)
    }) {
        return None;
    }
    fixture_equipped_compare_transfer(image, key, slots, expected, replacement)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn commit_archive_items(
    world: &World,
    player: &Player,
    save: &MenuSave<'_>,
    live_cursor: &mut ItemStack,
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
    slots: &[Edit],
    selected: Option<u8>,
    selected_after: Option<u8>,
    selection: &pumpkin_inventory::player::player_inventory::SelectionGuard<'_>,
    cursor: Option<(ItemStack, ItemStack)>,
    source: Option<ItemDebit<'_>>,
    cell: Option<ArchiveCell>,
    publications: Vec<TransferEdit>,
    experience_edit: Option<ArchiveExperience>,
) -> Option<ArchiveCommit> {
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    if server.player_data_storage.save_root()? != root
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return None;
    }
    let gate = if source.is_some() || cell.is_some() || !publications.is_empty() {
        Some(world.try_entity_checkpoint()?)
    } else {
        None
    };
    let mutation = match &source {
        Some(source) => Some(source.item.get_entity().try_checkpoint_mutation()?),
        None => None,
    };
    let entity_record = if let (Some(source), Some(gate)) = (&source, &gate) {
        let base = source.item.get_entity();
        let pos = base.chunk_pos.load();
        if base.is_removed()
            || base.get_vehicle().is_some()
            || !std::ptr::eq(world, base.world.load().as_ref())
            || base.entity_uuid != source.id
            || !pickup_delay_allowed(
                i16::try_from(source.item.pickup_delay_ticks()).ok()?,
                source.allow_finite_delay,
            )
        {
            return None;
        }
        for candidate in server
            .worlds
            .load()
            .iter()
            .filter(|candidate| candidate.level.level_folder.root_folder == *root)
        {
            let (live, dormant) = candidate.entity_uuid_locations(source.id)?;
            if !dormant.is_empty()
                || if std::ptr::eq(world, candidate.as_ref()) {
                    live.as_slice() != [pos]
                } else {
                    !live.is_empty()
                }
            {
                return None;
            }
        }
        menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(gate, pos))
            .ok()?;
        let record = world.checkpointed_entity_record(gate, pos, source.id)?;
        let after = debit_record(
            &record,
            source.id,
            &source.before,
            &source.after,
            source.allow_finite_delay,
        )
        .ok()?;
        Some((pos, record, after))
    } else {
        None
    };
    let mut item_guard = match &source {
        Some(source) => {
            let stack = source.item.get_item_stack().try_lock().ok()?;
            if !same(&stack, &source.before) {
                return None;
            }
            Some(stack)
        }
        None => None,
    };
    let prepared = prepare(player.inventory(), slots)?;
    let id = player.gameprofile.id;
    let mut image = Image::from_nbt(id, &save.nbt)?;
    if !prepared.matches_image(&image)
        || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
        || !same(live_cursor, &image.cursor)
        || selected.is_some_and(|selected| selected != image.selected)
    {
        return None;
    }
    let before = image.encode()?;
    if let Some(slot) = selected_after {
        image.selected = slot;
    }
    apply_archive_slot_edits(&mut image, slots)?;
    if let Some((expected, replacement)) = cursor {
        apply_cursor_edit(&mut image, live_cursor, &expected, replacement)?;
    }
    image.revision = image.revision.checked_add(1)?;
    let after = image.encode()?;
    let mut nbt = save.nbt.clone();
    image.write_nbt(&mut nbt)?;
    let metadata = menu_checkpoint::metadata(&nbt)?;
    let persisted = server
        .player_data_storage
        .save_menu_preimage(&id, save.before_order, save.nbt.clone())
        .ok()?;
    if Image::from_nbt(id, &persisted)?.encode()? != before {
        return None;
    }
    let mut transfer = archive_player_transfer(key, expected, replacement, id, before, after);
    transfer.edits.extend(publications);
    let experience = if let Some(experience) = experience_edit {
        use menu_checkpoint::transfer::player::{
            combine_inventory_experience, experience_image, write_experience,
        };
        let before = experience_image(&persisted)?;
        let balance = i32::from_le_bytes(before.as_slice().try_into().ok()?);
        let after = match experience {
            ArchiveExperience::Levels(levels) => {
                level_debit(balance, persisted.get_int("XpLevel")?, levels)?
            }
            ArchiveExperience::Points {
                expected,
                replacement,
            } if expected == balance => replacement,
            ArchiveExperience::Points { .. } => return None,
        };
        write_experience(&mut nbt, after)?;
        let inventory = &mut transfer.edits[1];
        inventory.target = Target::PlayerInventoryExperience(id);
        inventory.before = Some(combine_inventory_experience(
            inventory.before.take()?,
            balance,
        ));
        inventory.after = Some(combine_inventory_experience(inventory.after.take()?, after));
        Some((balance, after))
    } else {
        None
    };
    let path = saved_data::world_save_path(world);
    let publish = || {
        player.menu_checkpoint.store(metadata);
        *live_cursor = image.cursor;
        prepared.commit(slots);
        selection.publish(image.selected);
        if let (Some(stack), Some(source)) = (item_guard.as_mut(), &source) {
            **stack = source.after.clone();
        }
        drop(item_guard);
    };
    let commit = || {
        let change = if let Some(cell) = cell {
            let gate = gate.as_ref()?;
            let pos = [cell.position.0.x, cell.position.0.y, cell.position.0.z];
            let dimension = menu_checkpoint::dimension_key(world)?;
            let settle = || {
                world.with_block_checkpoint(gate, cell.position, |checkpoint| {
                    let (mut storage, edit) = LiveCellStorage::prepare(
                        &server,
                        checkpoint,
                        dimension,
                        pos,
                        cell.before,
                        cell.state,
                        cell.entity,
                        menu_checkpoint::transfer::player::PlayerStorage(
                            &server.player_data_storage,
                        ),
                    )?;
                    if let Some(edit) = edit {
                        transfer.edits.push(edit);
                    }
                    complete_archive(commit_with_publications(
                        &path,
                        &transfer,
                        world,
                        &server,
                        &mut storage,
                    ))?;
                    publish();
                    Some(())
                })
            };
            let ((), change) = if cell.placement {
                pumpkin_core::block::registry::BlockRegistry::with_unobstructed_placement(
                    world,
                    gate,
                    cell.position,
                    cell.state,
                    settle,
                )
            } else {
                settle()
            }?;
            change
        } else if let Some(source) = &source {
            let gate = gate.as_ref()?;
            let (pos, record, after) = entity_record?;
            let dimension = menu_checkpoint::dimension_key(world)?;
            let after = match after.as_ref() {
                Some(record) => Some(entity::encode(&dimension, source.id, record)?),
                None => None,
            };
            transfer.edits.push(TransferEdit {
                target: Target::Entity(source.id),
                before: Some(entity::encode(&dimension, source.id, &record)?),
                after,
            });
            let mut storage = LiveEntityStorage {
                server: &server,
                world,
                gate,
                pos,
                id: source.id,
                dimension,
            };
            complete_archive(saved_data::commit_transfer(&path, &transfer, &mut storage))?;
            publish();
            None
        } else {
            complete_archive(commit_with_publications(
                &path,
                &transfer,
                world,
                &server,
                &mut menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
            ))?;
            publish();
            None
        };
        Some(change)
    };
    let (change, experience_notification) = if let Some((before, after)) = experience {
        let (change, notification) = player.try_checkpoint_experience(before, after, commit)?;
        (change, Some(notification))
    } else {
        (commit()?, None)
    };
    drop(mutation);
    if let Some(source) = source {
        source.item.finish_transfer_pickup(
            player,
            &source.before,
            if source.after.is_empty() {
                0
            } else {
                source.after.item_count
            },
        );
    }
    Some(ArchiveCommit {
        cell_change: change,
        experience_notification,
    })
}

// Match Pumpkin's level debit, which scales the current progress to the new level.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn level_debit(balance: i32, level: i32, levels: i32) -> Option<i32> {
    use pumpkin_util::math::experience::{checked_balance, points_in_level, points_to_level};
    let next = level.checked_sub(levels).filter(|&next| next >= 0)?;
    let points = balance.checked_sub(points_to_level(level))?;
    let scale = points_in_level(next) as f32 / points_in_level(level) as f32;
    checked_balance(next, (points as f32 * scale) as i32)
}

#[cfg(test)]
#[test]
fn archive_level_debit_scales_progress_and_rejects_shortfall() {
    assert_eq!(level_debit(19, 2, 1), Some(9));
    assert_eq!(level_debit(19, 2, 3), None);
}

unsafe extern "C" fn compare_archive(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    compare_archive_impl(raw, player, edit, None, false)
}

unsafe extern "C" fn compare_archive_with_delay(
    raw: WorldRef,
    player: EntityRef,
    edit: *const abi::ArchiveItemEdit,
    allow_finite_delay: bool,
) -> bool {
    compare_archive_impl(raw, player, edit, None, allow_finite_delay)
}

unsafe extern "C" fn compare_archive_cell(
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

unsafe extern "C" fn compare_archive_placement(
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

#[test]
fn archive_placement_requires_a_replaceable_cell_without_an_entity() {
    use pumpkin_data::Block;
    let mut cell = ArchiveCell {
        placement: true,
        position: crate::content::block_pos(abi::Pos { x: 0, y: 0, z: 0 }),
        before: BlockCellSnapshot {
            state: BlockStateId::AIR,
            incarnation: 0,
            entity: None,
        },
        state: Block::STONE.default_state.id,
        entity: None,
    };
    assert!(archive_placement_cell(&cell));
    cell.before.state = Block::WATER.default_state.id;
    assert!(archive_placement_cell(&cell));
    cell.before.incarnation = 1;
    assert!(!archive_placement_cell(&cell));
    cell.before.incarnation = 0;
    cell.before.state = Block::DIRT.default_state.id;
    assert!(!archive_placement_cell(&cell));
}

#[derive(Clone, Copy)]
enum ArchiveExperience {
    Levels(i32),
    Points { expected: i32, replacement: i32 },
}

unsafe extern "C" fn compare_archive_levels(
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

unsafe extern "C" fn compare_archive_points(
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

fn compare_archive_impl(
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

unsafe extern "C" fn compare_equipped_archive(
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

unsafe extern "C" fn compare_item_use_archive(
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

#[cfg(test)]
pub fn fixture_borrowed_stack_archive_transfer(
    image: Image,
    key: &str,
    slot: usize,
    stack: (Str, Str),
    expected: Vec<u8>,
    replacement: Vec<u8>,
) -> Option<Transfer> {
    let edit = borrowed_stack_edit(slot, stack.0, stack.1)?;
    fixture_equipped_compare_transfer(image, key, &[edit], expected, replacement)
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

unsafe extern "C" fn on_pickup(reg: abi::Reg, callback: abi::ItemPickupFn) -> i32 {
    // SAFETY: registration is borrowed during mod registration.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_pickup.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_pickup = Some(PickupHook::Legacy(callback));
    abi::code::OK
}

unsafe extern "C" fn on_journaled_pickup(
    reg: abi::Reg,
    callback: abi::JournaledItemPickupFn,
) -> i32 {
    // SAFETY: registration is borrowed during mod registration.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_pickup.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_pickup = Some(PickupHook::Journaled(callback));
    abi::code::OK
}

unsafe extern "C" fn on_block_pick(reg: abi::Reg, callback: abi::BlockPickFn) -> i32 {
    // SAFETY: registration is borrowed during mod registration.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.block_pick.is_some() || staging.journaled_block_pick.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.block_pick = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_block_pick_journaled(
    reg: abi::Reg,
    callback: abi::JournaledBlockPickFn,
) -> i32 {
    // SAFETY: registration is borrowed during mod registration.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.block_pick.is_some() || staging.journaled_block_pick.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.journaled_block_pick = Some(callback);
    abi::code::OK
}

pub fn register_transfer_hooks(
    pickup: Option<PickupHook>,
    pick: Option<abi::BlockPickFn>,
    journaled_pick: Option<abi::JournaledBlockPickFn>,
) {
    if let Some(callback) = pickup {
        PICKUP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(callback);
        let _ = pumpkin_core::entity::item::install_item_pickup_hook(dispatch_pickup);
    }
    if let Some(callback) = pick {
        BLOCK_PICK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(BlockPickHook::Legacy(callback));
        let _ = pumpkin_core::net::java::play::pick_item::install_block_pick_hook(dispatch_pick);
    }
    if let Some(callback) = journaled_pick {
        BLOCK_PICK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(BlockPickHook::Journaled(callback));
        let _ = pumpkin_core::net::java::play::pick_item::install_block_pick_hook(dispatch_pick);
    }
}

fn pickup_stack_image(stack: &ItemStack) -> Option<Vec<u8>> {
    Some(
        pumpkin_nbt::Nbt::from(stack.to_nbt()?)
            .write_canonical()
            .to_vec(),
    )
}

/// Both images are derived by the host; the callback supplies only a destination.
pub fn journaled_pickup_transfer(
    dimension: &str,
    id: Uuid,
    record: &NbtCompound,
    owner: String,
    expected: &[u8],
    destination: &[u8],
) -> Option<(Transfer, ItemStack)> {
    let source = ItemStack::read_item_stack(record.get_compound("Item")?)?;
    if source.is_empty() || pickup_stack_image(&source)?.as_slice() != expected {
        return None;
    }
    if debit_record(record, id, &source, ItemStack::EMPTY, false)
        .ok()?
        .is_some()
    {
        return None;
    }
    let credit = if destination.is_empty() {
        source.clone()
    } else {
        let mut existing = crate::stacks::read_stack(Str::new(destination))?;
        if existing.is_empty()
            || !existing.are_items_and_components_equal(&source)
            || pickup_stack_image(&existing)?.as_slice() != destination
        {
            return None;
        }
        let total = existing.item_count.checked_add(source.item_count)?;
        if total > existing.get_max_stack_size() {
            return None;
        }
        existing.set_count(total);
        existing
    };
    if credit.item_count > credit.get_max_stack_size() {
        return None;
    }
    let after = pickup_stack_image(&credit)?;
    if after.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    Some((
        Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Entity(id),
                    before: Some(entity::encode(dimension, id, record)?),
                    after: None,
                },
                TransferEdit {
                    target: Target::Archive(owner),
                    before: Some(destination.to_vec()),
                    after: Some(after),
                },
            ],
        },
        source,
    ))
}

fn journaled_pickup(
    item: &pumpkin_core::entity::item::ItemEntity,
    player: &Player,
    key: u64,
    expected: &[u8],
) -> Option<()> {
    let owner = saved_data::output_archive_key(key)?;
    let base = item.get_entity();
    let world = player.world();
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let path = saved_data::world_save_path(&world);
    let destination = saved_data::pickup_archive_image(&path, &owner)?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = base.try_checkpoint_mutation()?;
    let id = base.entity_uuid;
    let pos = base.chunk_pos.load();
    if base.is_removed()
        || base.get_vehicle().is_some()
        || item.get_pickup_delay() != 0
        || !std::ptr::eq(world.as_ref(), base.world.load().as_ref())
    {
        return None;
    }
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let (transfer, source) =
        journaled_pickup_transfer(&dimension, id, &record, owner, expected, &destination)?;
    let mut live = item.get_item_stack().try_lock().ok()?;
    if pickup_stack_image(&live)?.as_slice() != expected {
        return None;
    }
    let mut storage = LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    complete_archive(saved_data::commit_persisted_archive_transfer(
        &path,
        &transfer,
        &mut storage,
    ))?;
    *live = ItemStack::EMPTY.clone();
    drop(live);
    drop(mutation);
    item.finish_transfer_pickup(player, &source, 0);
    drop(gate);
    Some(())
}

fn dispatch_pickup(
    item: &pumpkin_core::entity::item::ItemEntity,
    player: &std::sync::Arc<pumpkin_core::entity::player::Player>,
) -> bool {
    let callbacks = PICKUP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let world = player.world();
    let live_player = player.as_ref();
    let player: &dyn EntityBase = live_player;
    let entity: &dyn EntityBase = item;
    for callback in callbacks {
        let Some(nbt) = item
            .get_item_stack()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .to_nbt()
        else {
            return false;
        };
        let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
        let handled = match callback {
            PickupHook::Legacy(callback) => {
                // SAFETY: all borrowed handles and stack bytes remain live during dispatch.
                unsafe {
                    callback(
                        std::sync::Arc::as_ptr(&world).cast(),
                        (&raw const player).cast(),
                        (&raw const entity).cast(),
                        Str::new(&bytes),
                    )
                }
            }
            PickupHook::Journaled(callback) => {
                // SAFETY: borrowed handles and stack bytes remain live during dispatch.
                let key = unsafe {
                    callback(
                        std::sync::Arc::as_ptr(&world).cast(),
                        (&raw const player).cast(),
                        Str::new(&bytes),
                    )
                };
                key != 0 && journaled_pickup(item, live_player, key, &bytes).is_some()
            }
        };
        if handled {
            return true;
        }
        // A committed debit must not fall through to vanilla even if a mod
        // panics after commit or another contact changed the source.
        if item.get_entity().is_removed()
            || item
                .get_item_stack()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .to_nbt()
                .as_ref()
                .is_none_or(|current| {
                    pumpkin_nbt::Nbt::from(current.clone()).write_canonical() != bytes
                })
        {
            return true;
        }
    }
    false
}

fn dispatch_pick(
    player: &std::sync::Arc<pumpkin_core::entity::player::Player>,
    stack: &ItemStack,
) -> bool {
    let callbacks = BLOCK_PICK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
    let world = player.world();
    let player: &dyn EntityBase = player.as_ref();
    let raw_world = std::sync::Arc::as_ptr(&world).cast();
    let raw_player = (&raw const player).cast();
    for callback in callbacks {
        match callback {
            BlockPickHook::Legacy(callback) => {
                // SAFETY: all borrowed handles and stack bytes remain live during dispatch.
                if unsafe { callback(raw_world, raw_player, Str::new(&bytes)) } {
                    return true;
                }
            }
            BlockPickHook::Journaled(callback) => {
                let mut context = BlockPickContext {
                    world: raw_world,
                    player: raw_player,
                    picked_stack: &bytes,
                    attempted: false,
                    committed: false,
                };
                // SAFETY: context, handles and stack bytes remain live for this synchronous callback.
                let _handled = unsafe {
                    callback(
                        raw_world,
                        raw_player,
                        Str::new(&bytes),
                        (&raw mut context).cast(),
                        commit_block_pick,
                    )
                };
                // A durable decision suppresses vanilla even if the mod panics
                // or returns false after the host has committed it.
                if context.committed {
                    return true;
                }
            }
        }
    }
    false
}

struct BlockPickContext<'a> {
    world: WorldRef,
    player: EntityRef,
    picked_stack: &'a [u8],
    attempted: bool,
    committed: bool,
}

unsafe extern "C" fn commit_block_pick(
    raw: *mut std::ffi::c_void,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    // SAFETY: the dispatcher supplies this stack context for the active callback.
    let Some(context) = (unsafe { raw.cast::<BlockPickContext<'_>>().as_mut() }) else {
        return false;
    };
    if context.attempted {
        return false;
    }
    context.attempted = true;
    // SAFETY: the plan is borrowed only for this synchronous commit call.
    let Some(edit) = (unsafe { edit.as_ref() }) else {
        return false;
    };
    if !edit.expected_present
        || !(-1..=8).contains(&edit.selected)
        || edit.selected < 0
        || !(0..=8).contains(&edit.selected_after)
        || !edit.cursor.is_null()
        || !edit.item.is_null()
        || edit.slot_count == 0
        || edit.slot_count > 36
        || edit.slots.is_null()
    {
        return false;
    }
    // SAFETY: the bounded, nonempty slot array is borrowed for this call.
    let slots = unsafe { std::slice::from_raw_parts(edit.slots, edit.slot_count) };
    if slots.iter().any(|slot| slot.slot >= 36) {
        return false;
    }
    let destination = edit.selected_after as u32;
    let Some(target) = slots.iter().find(|slot| slot.slot == destination) else {
        return false;
    };
    let (Some(before), Some(after), Some(picked)) = (
        parse_stack(target.expected),
        parse_stack(target.replacement),
        parse_stack(Str::new(context.picked_stack)),
    ) else {
        return false;
    };
    if same(&before, &after) || !same(&after, &picked) {
        return false;
    }
    let committed = compare_archive_impl(context.world, context.player, edit, None, false);
    context.committed = committed;
    committed
}

pub static TRANSACTIONS: abi::PlayerItemTransactionV1 = abi::PlayerItemTransactionV1 {
    size: size_of::<abi::PlayerItemTransactionV1>(),
    compare,
    compare_equipped,
    compare_archive: compare_plain_archive,
    compare_item_use,
    compare_block_drop,
};

pub static ATOMIC_GIVE: abi::AtomicGiveV1 = abi::AtomicGiveV1 {
    size: size_of::<abi::AtomicGiveV1>(),
    give: atomic_give,
};

pub static ATOMIC_GIVE_V2: abi::AtomicGiveV2 = abi::AtomicGiveV2 {
    base: abi::AtomicGiveV1 {
        size: size_of::<abi::AtomicGiveV2>(),
        give: atomic_give,
    },
    give_archive: atomic_give_archive,
    give_actor: atomic_give_actor,
};

pub static ATOMIC_GIVE_V3: abi::AtomicGiveV3 = abi::AtomicGiveV3 {
    base: abi::AtomicGiveV2 {
        base: abi::AtomicGiveV1 {
            size: size_of::<abi::AtomicGiveV3>(),
            give: atomic_give,
        },
        give_archive: atomic_give_archive,
        give_actor: atomic_give_actor,
    },
    give_archive_or_drop,
    give_actor_or_drop,
};

pub static ATOMIC_GIVE_V4: abi::AtomicGiveV4 = abi::AtomicGiveV4 {
    base: abi::AtomicGiveV3 {
        base: abi::AtomicGiveV2 {
            base: abi::AtomicGiveV1 {
                size: size_of::<abi::AtomicGiveV4>(),
                give: atomic_give,
            },
            give_archive: atomic_give_archive,
            give_actor: atomic_give_actor,
        },
        give_archive_or_drop,
        give_actor_or_drop,
    },
    give_block_or_drop,
};

pub static ATOMIC_GIVE_V5: abi::AtomicGiveV5 = abi::AtomicGiveV5 {
    base: abi::AtomicGiveV4 {
        base: abi::AtomicGiveV3 {
            base: abi::AtomicGiveV2 {
                base: abi::AtomicGiveV1 {
                    size: size_of::<abi::AtomicGiveV5>(),
                    give: atomic_give,
                },
                give_archive: atomic_give_archive,
                give_actor: atomic_give_actor,
            },
            give_archive_or_drop,
            give_actor_or_drop,
        },
        give_block_or_drop,
    },
    give_mob_or_drop,
};

pub static ACTOR_TRANSACTIONS: abi::ActorTransactionV1 = abi::ActorTransactionV1 {
    size: size_of::<abi::ActorTransactionV1>(),
    compare: compare_actor,
};

pub static ACTOR_TRANSACTIONS_V2: abi::ActorTransactionV2 = abi::ActorTransactionV2 {
    size: size_of::<abi::ActorTransactionV2>(),
    compare: compare_actor_with_block,
};

pub static ACTOR_TRANSACTIONS_V3: abi::ActorTransactionV3Player = abi::ActorTransactionV3Player {
    base: abi::ActorTransactionV3 {
        base: abi::ActorTransactionV2 {
            size: size_of::<abi::ActorTransactionV3Player>(),
            compare: compare_actor_with_block,
        },
        compare_publish: compare_actor_publish,
    },
    compare_player: compare_actor_player,
};

pub struct Edit {
    slot: usize,
    expected: ItemStack,
    replacement: ItemStack,
}

/// A validated held-stack edit used by the guarded player teleport commit.
pub struct TravelHandChange {
    main_hand: bool,
    expected: ItemStack,
    replacement: ItemStack,
}

impl TravelHandChange {
    pub fn read(input: &abi::TravelHandEdit) -> Option<Self> {
        let expected = parse_stack(input.expected)?;
        let replacement = parse_stack(input.replacement)?;
        if expected.is_empty()
            || (!replacement.is_empty()
                && replacement.item_count > replacement.get_max_stack_size())
        {
            return None;
        }
        Some(Self {
            main_hand: input.main_hand,
            expected,
            replacement,
        })
    }

    pub fn commit(self, player: &Player) -> Option<(usize, ItemStack)> {
        if crate::interaction::has_staged_hand_use(player) {
            return None;
        }
        let inventory = player.inventory();
        let _selection = inventory.try_selection_gate()?;
        let slot = if self.main_hand {
            usize::from(inventory.get_selected_slot())
        } else {
            PlayerInventory::OFF_HAND_SLOT
        };
        let edit = [Edit {
            slot,
            expected: self.expected,
            replacement: self.replacement,
        }];
        prepare(inventory, &edit)?.commit(&edit);
        let [edit] = edit;
        Some((slot, edit.replacement))
    }
}

pub struct TravelArrival {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub expected_points: i32,
    pub cost: i32,
    pub vitals: abi::TravelVitalCosts,
}

struct VitalDebit {
    before: menu_checkpoint::transfer::player::Vitals,
    after: menu_checkpoint::transfer::player::Vitals,
}

impl VitalDebit {
    fn prepare(saved: &NbtCompound, costs: abi::TravelVitalCosts) -> Option<Self> {
        let before = menu_checkpoint::transfer::player::Vitals::read(saved)?;
        let health = before.health - costs.health;
        let food = before.food.checked_sub(u8::try_from(costs.food).ok()?)?;
        (health > 0.0).then_some(Self {
            before,
            after: menu_checkpoint::transfer::player::Vitals { health, food },
        })
    }

    fn commit(self, player: &Player, publish: impl FnOnce() -> bool) -> bool {
        // A lethal hit cannot change the health preimage across the journal decision.
        let Some(_mutation) = player.get_entity().try_checkpoint_mutation() else {
            return false;
        };
        let living = &player.living_entity;
        if living.health.load().to_bits() != self.before.health.to_bits() {
            return false;
        }
        player
            .hunger_manager
            .compare_food_level_with(self.before.food, self.after.food, || {
                if !publish() {
                    return false;
                }
                living.health.store(self.after.health);
                player.get_entity().set_synced_data(
                    pumpkin_data::tracked_data::living_entity::DATA_HEALTH_ID,
                    self.after.health,
                );
                true
            })
    }
}

impl TravelArrival {
    pub fn valid(&self) -> bool {
        self.cost >= 0
            && self.expected_points >= self.cost
            && self
                .position
                .iter()
                .all(|value| value.is_finite() && value.abs() < 30_000_000.0)
            && self.yaw.is_finite()
            && self.pitch.is_finite()
    }

    /// Journal the exact player arrival while the engine owns the transfer fence.
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::too_many_lines,
        reason = "the player, location and costs share one save fence"
    )]
    pub fn settle(
        self,
        player: &Player,
        source: &World,
        destination: &World,
        hand: Option<TravelHandChange>,
        cell: Option<&menu_checkpoint::transfer::block::ContentEntitySettlement>,
        archives: Vec<TransferEdit>,
        mut edits: Vec<Edit>,
        followers: &[(i32, Uuid)],
        publish: &mut dyn FnMut(),
    ) -> bool {
        use menu_checkpoint::transfer::player::{
            arrival_image, experience_image, write_experience,
        };
        use menu_checkpoint::transfer::{Target, Transfer};

        if crate::interaction::has_staged_hand_use(player) {
            return false;
        }
        let Some(server) = source.server.upgrade() else {
            return false;
        };
        let storage = &server.player_data_storage;
        if storage.save_root().is_none_or(|root| {
            root != source.level.level_folder.root_folder
                || root != destination.level.level_folder.root_folder
        }) {
            return false;
        }
        let id = player.gameprofile.id;
        let inventory = player.inventory();
        let include_vitals = self.vitals != abi::TravelVitalCosts::default();
        storage
            .with_transfer_save(player, |save| {
                let vitals = if include_vitals {
                    Some(VitalDebit::prepare(&save.nbt, self.vitals)?)
                } else {
                    None
                };
                if let Some(hand) = hand {
                    let slot = if hand.main_hand {
                        usize::from(inventory.get_selected_slot())
                    } else {
                        PlayerInventory::OFF_HAND_SLOT
                    };
                    if edits.iter().any(|edit| edit.slot == slot) {
                        return None;
                    }
                    edits.push(Edit {
                        slot,
                        expected: hand.expected,
                        replacement: hand.replacement,
                    });
                }
                let edits = edits.as_slice();
                let prepared = prepare(inventory, edits)?;
                let mut image = Image::from_nbt(id, &save.nbt)?;
                if !prepared.matches_image(&image)
                    || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
                {
                    return None;
                }
                let balance = i32::from_le_bytes(experience_image(&save.nbt)?.try_into().ok()?);
                if self.cost != 0 && balance != self.expected_points {
                    return None;
                }
                let before = arrival_image(id, &save.nbt, include_vitals)?;
                player_slot_images(&mut image, edits)?;
                let mut after = save.nbt.clone();
                image.write_nbt(&mut after)?;
                let metadata = menu_checkpoint::metadata(&after)?;
                after.put_string("Dimension", destination.dimension.minecraft_name.to_owned());
                after.put_list(
                    "Pos",
                    self.position.into_iter().map(NbtTag::Double).collect(),
                );
                after.put_list(
                    "Rotation",
                    [self.yaw, self.pitch.clamp(-90.0, 90.0)]
                        .into_iter()
                        .map(NbtTag::Float)
                        .collect(),
                );
                if self.cost != 0 {
                    write_experience(&mut after, self.expected_points - self.cost)?;
                }
                let target = vitals.as_ref().map_or(Target::PlayerArrival(id), |vitals| {
                    vitals.after.write(&mut after);
                    Target::PlayerArrivalVitals(id)
                });
                let mut edits_and_arrival = vec![menu_checkpoint::transfer::Edit {
                    target,
                    before: Some(before),
                    after: Some(arrival_image(id, &after, include_vitals)?),
                }];
                edits_and_arrival.extend(archives);
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits: edits_and_arrival,
                };
                let commit = || {
                    if !persist_arrival(
                        &self,
                        player,
                        destination,
                        storage,
                        save,
                        transfer,
                        cell,
                        followers,
                    ) {
                        return false;
                    }
                    player.menu_checkpoint.store(metadata);
                    prepared.commit(edits);
                    true
                };
                let commit = || match vitals {
                    Some(vitals) => vitals.commit(player, commit),
                    None => commit(),
                };
                let committed = if self.cost == 0 {
                    player.with_experience_balance(balance, commit)
                } else {
                    player.compare_experience_balance_with(balance, -self.cost, commit)
                };
                if !committed {
                    return None;
                }
                publish();
                Some(())
            })
            .map(|()| {
                sync_slot_edits(player, edits);
                if include_vitals {
                    player.send_health();
                }
            })
            .is_some()
    }
}

pub fn read_arrival_slots(edits: &[abi::PlayerSlotEdit]) -> Option<Vec<Edit>> {
    parse_edits(edits, true)
}

#[allow(clippy::too_many_arguments)]
fn persist_arrival(
    arrival: &TravelArrival,
    player: &Player,
    destination: &World,
    storage: &pumpkin_core::data::player_server::ServerPlayerData,
    save: &MenuSave<'_>,
    mut transfer: menu_checkpoint::transfer::Transfer,
    cell: Option<&menu_checkpoint::transfer::block::ContentEntitySettlement>,
    followers: &[(i32, Uuid)],
) -> bool {
    if storage
        .save_menu_preimage(&player.gameprofile.id, save.before_order, save.nbt.clone())
        .is_err()
    {
        return false;
    }
    let source = player.world();
    if !followers.is_empty() {
        let Some(server) = source.server.upgrade() else {
            return false;
        };
        let worlds = server.worlds.load();
        let Some(destination) = worlds
            .iter()
            .find(|world| std::ptr::eq(world.as_ref(), destination))
        else {
            return false;
        };
        let [x, y, z] = arrival.position;
        let position = pumpkin_util::math::vector3::Vector3::new(x, y, z);
        return source.settle_entity_arrivals(
            destination,
            followers,
            position,
            (arrival.yaw, arrival.pitch),
            |trees| {
                menu_checkpoint::transfer::entity_tree::settle_with(trees, cell, &mut transfer)
                    .is_some()
            },
        );
    }
    let path = saved_data::world_save_path(&source);
    if let Some(cell) = cell {
        return menu_checkpoint::transfer::block::with_mixed_content(
            &source,
            &[],
            std::slice::from_ref(cell),
            |_, _, _, _, edits, mut adapter| {
                let mut transfer = transfer;
                transfer.edits.extend(edits);
                arrival_committed(saved_data::commit_transfer(&path, &transfer, &mut adapter))
            },
        );
    }
    arrival_committed(saved_data::commit_transfer(
        &path,
        &transfer,
        &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
    ))
}

fn arrival_committed(outcome: TransferOutcome) -> bool {
    match outcome {
        TransferOutcome::Applied => true,
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("player arrival requires recovery")
        }
    }
}

fn parse_stack(data: Str) -> Option<ItemStack> {
    if data.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    if data.ptr.is_null() {
        return None;
    }
    let stack = crate::stacks::read_stack(data)?;
    (!stack.is_empty()).then_some(stack)
}

fn parse_edits(edits: &[abi::PlayerSlotEdit], armor: bool) -> Option<Vec<Edit>> {
    let mut used = 0u64;
    let mut result = Vec::with_capacity(edits.len());
    for edit in edits {
        let slot = usize::try_from(edit.slot).ok()?;
        if !(slot < PlayerInventory::MAIN_SIZE
            || slot == PlayerInventory::OFF_HAND_SLOT
            || (armor && (36..=39).contains(&slot)))
            || used & (1 << slot) != 0
        {
            return None;
        }
        used |= 1 << slot;
        let expected = parse_stack(edit.expected)?;
        let replacement = parse_stack(edit.replacement)?;
        if !replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size() {
            return None;
        }
        result.push(Edit {
            slot,
            expected,
            replacement,
        });
    }
    Some(result)
}

/// Compare saved item preimages, including order-independent enchantment maps.
/// Shared with the durable inventory journal.
pub fn same(a: &ItemStack, b: &ItemStack) -> bool {
    if (a.is_empty() && b.is_empty()) || a.are_equal(b) {
        return true;
    }
    if a.item_count != b.item_count || a.item != b.item || a.patch.len() != b.patch.len() {
        return false;
    }
    // Container components deliberately do not implement native stack equality.
    // Exact transaction preimages compare their full recursive saved image.
    if a.patch
        .iter()
        .any(|(id, data)| *id == DataComponent::Container && data.is_some())
    {
        return a.to_nbt().zip(b.to_nbt()).is_some_and(|(a, b)| {
            pumpkin_nbt::Nbt::from(a).write_canonical()
                == pumpkin_nbt::Nbt::from(b).write_canonical()
        });
    }
    if !a.patch.iter().any(|(id, data)| {
        matches!(
            id,
            DataComponent::Enchantments | DataComponent::StoredEnchantments
        ) && data.is_some()
    }) {
        return false;
    }

    // Saved enchantments are NBT maps; their iteration order is not part of the preimage.
    // Normalize only explicit enchantment patches, keeping all other native equality checks.
    let mut a = a.clone();
    let mut b = b.clone();
    sort_enchantments(&mut a);
    sort_enchantments(&mut b);
    a.are_equal(&b)
}

#[test]
fn container_stack_comparison_preserves_nested_item_count_and_slot() {
    use pumpkin_data::{data_component_impl::ContainerImpl, item::Item};
    let mut stack = ItemStack::new(1, &Item::IRON_PICKAXE);
    stack.set_data_component(ContainerImpl {
        items: vec![(0, ItemStack::new(4, &Item::STONE))],
    });
    let mut changed = stack.clone();
    assert!(same(&stack, &changed));
    changed.set_data_component(ContainerImpl {
        items: vec![(1, ItemStack::new(4, &Item::STONE))],
    });
    assert!(!same(&stack, &changed));
    changed.set_data_component(ContainerImpl {
        items: vec![(0, ItemStack::new(3, &Item::STONE))],
    });
    assert!(!same(&stack, &changed));
}

fn sort_enchantments(stack: &mut ItemStack) {
    for (id, data) in &mut stack.patch {
        let Some(data) = data else { continue };
        let levels = match id {
            DataComponent::Enchantments => {
                &mut get_mut::<EnchantmentsImpl>(data.as_mut()).enchantment
            }
            DataComponent::StoredEnchantments => {
                &mut get_mut::<StoredEnchantmentsImpl>(data.as_mut()).enchantment
            }
            _ => continue,
        };
        levels
            .to_mut()
            .sort_unstable_by_key(|(enc, level)| (enc.id, *level));
    }
}

/// Match native occupied-slot priority (selected, offhand, then main),
/// followed by empty main slots. Work on a private copy until all items fit.
fn give_trial(
    main: &mut [ItemStack; PlayerInventory::MAIN_SIZE],
    offhand: &mut ItemStack,
    selected: usize,
    source: &ItemStack,
) -> bool {
    give_remainder(main, offhand, selected, source) == Some(0)
}

fn give_remainder(
    main: &mut [ItemStack; PlayerInventory::MAIN_SIZE],
    offhand: &mut ItemStack,
    selected: usize,
    source: &ItemStack,
) -> Option<u8> {
    let max = source.get_max_stack_size();
    if source.is_empty() || max == 0 || selected >= 9 {
        return None;
    }
    let mut remaining = source.item_count;
    let merge = |slot: &mut ItemStack, remaining: &mut u8| {
        if !slot.is_empty() && slot.is_stackable() && slot.are_items_and_components_equal(source) {
            let amount =
                (*remaining).min(slot.get_max_stack_size().saturating_sub(slot.item_count));
            slot.increment(amount);
            *remaining -= amount;
        }
    };
    merge(&mut main[selected], &mut remaining);
    merge(offhand, &mut remaining);
    for (index, slot) in main.iter_mut().enumerate() {
        if index != selected {
            merge(slot, &mut remaining);
        }
    }
    for slot in main.iter_mut().filter(|slot| slot.is_empty()) {
        if remaining == 0 {
            break;
        }
        let amount = remaining.min(max);
        *slot = source.copy_with_count(amount);
        remaining -= amount;
    }
    Some(remaining)
}

/// Plan the same insertion against a complete checkpoint, without touching
/// either the source owner or live player inventory.
fn give_edits(image: &Image, source: &ItemStack) -> Option<Vec<Edit>> {
    let (edits, remaining) = give_split(image, source)?;
    (remaining == 0).then_some(edits)
}

fn give_split(image: &Image, source: &ItemStack) -> Option<(Vec<Edit>, u8)> {
    let main: &[ItemStack; PlayerInventory::MAIN_SIZE] = image
        .slots
        .get(..PlayerInventory::MAIN_SIZE)?
        .try_into()
        .ok()?;
    let mut main = main.clone();
    let mut offhand = image.slots.get(PlayerInventory::OFF_HAND_SLOT)?.clone();
    let remaining = give_remainder(&mut main, &mut offhand, usize::from(image.selected), source)?;
    Some((
        main.into_iter()
            .enumerate()
            .chain(std::iter::once((PlayerInventory::OFF_HAND_SLOT, offhand)))
            .filter(|(slot, replacement)| !same(&image.slots[*slot], replacement))
            .map(|(slot, replacement)| Edit {
                slot,
                expected: image.slots[slot].clone(),
                replacement,
            })
            .collect(),
        remaining,
    ))
}

/// Publications are absent until the existing journal retires every source
/// and player image. The caller holds the world's entity checkpoint gate.
struct PublicationStorage<'a, S: ?Sized> {
    world: &'a World,
    server: &'a pumpkin_core::server::Server,
    edits: &'a [TransferEdit],
    inner: &'a mut S,
}

impl<S: Storage + ?Sized> Storage for PublicationStorage<'_, S> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if let Target::Entity(id) = target
            && self
                .edits
                .iter()
                .any(|edit| edit.target == Target::Publication(*id))
        {
            let root = &self.world.level.level_folder.root_folder;
            for world in self
                .server
                .worlds
                .load()
                .iter()
                .filter(|world| world.level.level_folder.root_folder == *root)
            {
                let (live, dormant) = world
                    .entity_uuid_locations(*id)
                    .ok_or(ReplayError::Unavailable)?;
                if !live.is_empty() || !dormant.is_empty() {
                    return Err(ReplayError::Stale);
                }
            }
            return Ok(None);
        }
        self.inner.read(target)
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        self.inner.apply(edit)
    }
}

pub fn commit_with_publications(
    path: &std::path::Path,
    transfer: &Transfer,
    world: &World,
    server: &pumpkin_core::server::Server,
    storage: &mut (impl Storage + ?Sized),
) -> TransferOutcome {
    saved_data::commit_transfer(
        path,
        transfer,
        &mut PublicationStorage {
            world,
            server,
            edits: &transfer.edits,
            inner: storage,
        },
    )
}

pub fn publication(plan: &DropPlan) -> Option<TransferEdit> {
    Some(TransferEdit {
        target: Target::Publication(plan.id()?),
        before: None,
        after: Some(plan.encode()?),
    })
}

/// The actor is constructed privately; the journal owns its UUID until the
/// source is durable and the existing publication worker admits the record.
/// Commit exact physical slot edits and the durable actor publication together.
pub unsafe extern "C" fn spawn_player_journaled(
    settings: *const abi::NativeEntitySpawn,
    raw_player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
) -> bool {
    // SAFETY: the actor settings and player are borrowed during the call.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        (unsafe { crate::content::entity(raw_player) }).and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !(1..=41).contains(&count)
        || slots.is_null()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    // SAFETY: the caller supplies a readable array of the validated length.
    let Some(edits) = parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, true) else {
        return false;
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    spawn_from_player(&world, player, &edits, || Some(vec![output]), None, None).is_some()
}

#[allow(clippy::too_many_lines)]
pub unsafe extern "C" fn spawn_journaled(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
    block: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: all descriptors and handles are borrowed for the synchronous call.
    let Some(settings) = (unsafe { settings.as_ref() }) else {
        return false;
    };
    let Some((world, server, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    let path = saved_data::world_save_path(&world);
    if !player.is_null() && archive.is_null() && block.is_null() {
        if !(1..=37).contains(&count) || slots.is_null() {
            return false;
        }
        let (Some(player), Some(edits)) = (
            // SAFETY: the player handle is borrowed for this call.
            unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
            // SAFETY: the caller borrows count entries for this call.
            parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, false),
        ) else {
            return false;
        };
        if edits.iter().any(|edit| {
            edit.expected.is_empty()
                || (!edit.replacement.is_empty()
                    && (edit.replacement.item_count >= edit.expected.item_count
                        || !same(
                            &edit.expected.copy_with_count(edit.replacement.item_count),
                            &edit.replacement,
                        )))
        }) {
            return false;
        }
        return !crate::interaction::has_staged_hand_use(player)
            && spawn_from_player(&world, player, &edits, || Some(vec![output]), None, None)
                .is_some();
    }
    if !player.is_null() || count != 0 || !slots.is_null() || archive.is_null() == block.is_null() {
        return false;
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![output],
    };
    let mut storage = menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
    // SAFETY: exactly one non-null source descriptor is borrowed for this call.
    if let Some(archive) = unsafe { archive.as_ref() } {
        if !archive.expected_present
            || archive.expected.len == 0
            || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
            || archive.expected.ptr.is_null()
            || archive.replacement.len > abi::MAX_SAVED_DATA_BYTES
            || (archive.replacement.len != 0 && archive.replacement.ptr.is_null())
        {
            return false;
        }
        let Some(key) = saved_data::transfer_key_name(archive.key) else {
            return false;
        };
        // SAFETY: validated bounded archive images are borrowed for this call.
        let (before, after) = unsafe {
            (
                archive.expected.bytes().to_vec(),
                archive.replacement.bytes().to_vec(),
            )
        };
        if before == after {
            return false;
        }
        transfer.edits.insert(
            0,
            TransferEdit {
                target: Target::Archive(key),
                before: Some(before),
                after: Some(after),
            },
        );
        let outcome = saved_data::commit_persisted_archive_transfer(
            &path,
            &transfer,
            &mut PublicationStorage {
                world: &world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            },
        );
        return match outcome {
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::Applied => true,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("actor spawn requires recovery")
            }
        };
    }
    // SAFETY: the block descriptor is non-null and borrowed for this call.
    let Some(block) = (unsafe { block.as_ref() }).and_then(actor_block_edit) else {
        return false;
    };
    let Some(dimension) = menu_checkpoint::dimension_key(&world) else {
        return false;
    };
    let position = block.position;
    let pos = [position.0.x, position.0.y, position.0.z];
    let state = block.before.state;
    world
        .with_block_checkpoint(&gate, position, |cell| {
            let (mut storage, edit) = LiveCellStorage::prepare(
                &server,
                cell,
                dimension,
                pos,
                block.before,
                state,
                Some(block.after),
                storage,
            )?;
            transfer.edits.insert(0, edit?);
            let mut storage = PublicationStorage {
                world: &world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)
        })
        .is_some()
}

fn prepare_journaled_actor(
    settings: &abi::NativeEntitySpawn,
) -> Option<(
    std::sync::Arc<World>,
    std::sync::Arc<pumpkin_core::server::Server>,
    TransferEdit,
)> {
    if settings.data.len == 0 || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let (world, carrier) = crate::native_entity::prepare_spawn(settings)?;
    let server = world.server.upgrade()?;
    if server
        .plugin_manager
        .has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>()
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let mut record = NbtCompound::new();
    carrier.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    Some((world, server, publication(&DropPlan { dimension, record })?))
}

pub static STAGED_ACTOR_SPAWN: abi::StagedActorSpawnV1Debit = abi::StagedActorSpawnV1Debit {
    base: abi::StagedActorSpawnV1 {
        size: size_of::<abi::StagedActorSpawnV1Debit>(),
        compare_spawn: compare_staged_actor_spawn,
    },
    debit_spawn: debit_staged_actor_spawn,
};

unsafe extern "C" fn debit_staged_actor_spawn(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
) -> bool {
    // SAFETY: both handles are borrowed from the active item-use callback.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let (Some(slot), Some(expected)) = (
        hands.active_slot(stack),
        crate::stacks::read_exact_stack(expected).filter(|stack| !stack.is_empty()),
    ) else {
        return false;
    };
    let replacement = if player.is_creative() {
        expected.clone()
    } else if expected.item_count == 1 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(expected.item_count - 1)
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    let item = expected.item.id;
    if spawn_from_player(
        &world,
        player,
        &[Edit {
            slot,
            expected,
            replacement,
        }],
        || Some(vec![output]),
        Some(hands),
        None,
    )
    .is_none()
    {
        return false;
    }
    player.increment_stat(
        pumpkin_data::statistic::StatisticCategory::Used,
        i32::from(item),
        1,
    );
    true
}

pub static STAGED_ACTOR_PAIR: abi::StagedActorSpawnV2 = abi::StagedActorSpawnV2 {
    size: size_of::<abi::StagedActorSpawnV2>(),
    compare_spawn_pair: compare_staged_actor_pair,
};

fn staged_spawn_edit(
    slot: usize,
    expected: Str,
    replacement: Str,
    creative: bool,
    allow_durability_outcomes: bool,
) -> Option<Edit> {
    let expected = crate::stacks::read_exact_stack(expected)?;
    if allow_durability_outcomes && replacement.len == 0 && !creative {
        return (expected.item_count == 1 && expected.next_damage_will_break()).then_some(Edit {
            slot,
            expected,
            replacement: ItemStack::EMPTY.clone(),
        });
    }
    let replacement = crate::stacks::read_exact_stack(replacement)?;
    (expected.item == replacement.item
        && expected.item_count == replacement.item_count
        && replacement.item_count <= replacement.get_max_stack_size()
        && (creative || allow_durability_outcomes || !same(&expected, &replacement)))
    .then_some(Edit {
        slot,
        expected,
        replacement,
    })
}

unsafe extern "C" fn compare_staged_actor_spawn(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: the descriptors and player are borrowed during this call.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let Some(edit) = hands.active_slot(stack).and_then(|slot| {
        staged_spawn_edit(slot, expected, replacement, player.is_creative(), false)
    }) else {
        return false;
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    spawn_from_player(
        &world,
        player,
        &[edit],
        || Some(vec![output]),
        Some(hands),
        None,
    )
    .is_some()
}

unsafe extern "C" fn compare_staged_actor_pair(
    settings: *const [abi::NativeEntitySpawn; 2],
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: both spawn descriptors and the player handle are borrowed during the call.
    let (Some([source, sister]), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if source.uuid == sister.uuid {
        return false;
    }
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let Some(edit) = hands.active_slot(stack).and_then(|slot| {
        staged_spawn_edit(slot, expected, replacement, player.is_creative(), true)
    }) else {
        return false;
    };
    let (Some((world, server, first)), Some((destination, destination_server, second))) = (
        prepare_journaled_actor(source),
        prepare_journaled_actor(sister),
    ) else {
        return false;
    };
    if !std::sync::Arc::ptr_eq(&server, &destination_server)
        || world.level.level_folder.root_folder != destination.level.level_folder.root_folder
    {
        return false;
    }
    spawn_from_player(
        &world,
        player,
        &[edit],
        || Some(vec![first, second]),
        Some(hands),
        None,
    )
    .is_some()
}

fn player_spawn_transfer(
    player: Uuid,
    before: Vec<u8>,
    after: Vec<u8>,
    outputs: Vec<TransferEdit>,
) -> Transfer {
    Transfer {
        id: Uuid::new_v4(),
        edits: std::iter::once(TransferEdit {
            target: Target::Player(player),
            before: Some(before),
            after: Some(after),
        })
        .chain(outputs)
        .collect(),
    }
}

#[cfg(test)]
pub fn fixture_staged_actor_spawn(
    mut image: Image,
    slot: usize,
    stack: (Str, Str),
    creative: bool,
    plan: &DropPlan,
) -> Option<Transfer> {
    if slot != usize::from(image.selected) && slot != PlayerInventory::OFF_HAND_SLOT {
        return None;
    }
    let edit = staged_spawn_edit(slot, stack.0, stack.1, creative, false)?;
    let (before, after) = player_slot_images(&mut image, &[edit])?;
    Some(player_spawn_transfer(
        image.player,
        before,
        after,
        vec![publication(plan)?],
    ))
}

#[derive(Clone, Copy)]
pub enum LaunchHandEdit {
    Replace(Str),
    Consume(u8),
}

pub fn launch_from_player_hand(
    world: &World,
    player: &Player,
    stack: abi::StackRef,
    expected: Str,
    change: LaunchHandEdit,
    plan: impl FnOnce() -> Option<Vec<TransferEdit>>,
) -> bool {
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let Some(slot) = hands.active_slot(stack) else {
        return false;
    };
    let edit = match change {
        LaunchHandEdit::Replace(replacement) => {
            staged_projectile_edit(slot, expected, replacement, player.is_creative())
        }
        LaunchHandEdit::Consume(count) => crate::stacks::read_exact_stack(expected)
            .and_then(|expected| projectile_debit(slot, expected, count, player.is_creative())),
    };
    edit.is_some_and(|edit| {
        spawn_from_player(world, player, &[edit], plan, Some(hands), None).is_some()
    })
}

fn projectile_debit(slot: usize, expected: ItemStack, count: u8, creative: bool) -> Option<Edit> {
    if expected.is_empty() || count == 0 || count > expected.item_count {
        return None;
    }
    let remaining = expected.item_count - if creative { 0 } else { count };
    let replacement = if remaining == 0 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(remaining)
    };
    Some(Edit {
        slot,
        expected,
        replacement,
    })
}

fn staged_projectile_edit(
    slot: usize,
    expected: Str,
    replacement: Str,
    creative: bool,
) -> Option<Edit> {
    if replacement.len != 0 {
        return staged_spawn_edit(slot, expected, replacement, creative, false);
    }
    let expected = crate::stacks::read_exact_stack(expected)?;
    let may_consume = expected.get_max_damage().is_none() || expected.next_damage_will_break();
    (!creative && !expected.is_empty() && expected.item_count == 1 && may_consume).then_some(Edit {
        slot,
        expected,
        replacement: ItemStack::EMPTY.clone(),
    })
}

#[cfg(test)]
pub fn fixture_staged_projectile_launch(
    mut image: Image,
    replacement: Str,
    expected: Str,
    shots: &[DropPlan],
) -> Option<Transfer> {
    let edit = staged_projectile_edit(usize::from(image.selected), expected, replacement, false)?;
    let (before, after) = player_slot_images(&mut image, &[edit])?;
    Some(player_spawn_transfer(
        image.player,
        before,
        after,
        shots.iter().map(publication).collect::<Option<Vec<_>>>()?,
    ))
}

#[cfg(test)]
pub fn fixture_native_projectile_launch(
    mut image: Image,
    expected: ItemStack,
    count: u8,
    creative: bool,
    shot: &DropPlan,
) -> Option<Transfer> {
    let edit = projectile_debit(usize::from(image.selected), expected, count, creative)?;
    let (before, after) = player_slot_images(&mut image, &[edit])?;
    Some(player_spawn_transfer(
        image.player,
        before,
        after,
        vec![publication(shot)?],
    ))
}

pub fn publish_mob_from_hand(
    world: &World,
    player: &Player,
    hands: crate::interaction::ItemHands,
    slot: usize,
    expected: ItemStack,
    mob: &dyn EntityBase,
) -> bool {
    let Some(output) = mob_publication(world, mob).filter(|_| !expected.is_empty()) else {
        return false;
    };
    let replacement = if expected.item_count == 1 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(expected.item_count - 1)
    };
    let edit = Edit {
        slot,
        expected,
        replacement,
    };
    spawn_from_player(
        world,
        player,
        &[edit],
        || Some(vec![output]),
        Some(hands),
        None,
    )
    .is_some()
}

fn mob_publication(world: &World, mob: &dyn EntityBase) -> Option<TransferEdit> {
    use pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent;
    if mob.get_mob().is_none()
        || saved_data::external_checkpoint().is_some()
        || world
            .server
            .upgrade()?
            .plugin_manager
            .has_handlers::<EntitySpawnEvent>()
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let mut record = NbtCompound::new();
    mob.write_nbt(&mut record);
    record.child_tags.remove("Passengers");
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan { dimension, record })
}

pub fn publish_mob_from_container(
    world: &World,
    position: BlockPos,
    slot: usize,
    expected: &ItemStack,
    mob: &dyn EntityBase,
) -> bool {
    let (Some(output), Some(server), Some(gate), Ok(slot)) = (
        mob_publication(world, mob),
        world.server.upgrade(),
        world.try_entity_checkpoint(),
        u32::try_from(slot),
    ) else {
        return false;
    };
    let mut other = menu_checkpoint::transfer::block::BlockStorage {
        server: &server,
        root: &world.level.level_folder.root_folder,
    };
    let mut storage = PublicationStorage {
        world,
        server: &server,
        edits: std::slice::from_ref(&output),
        inner: &mut other,
    };
    crate::containers::extract_to(
        world,
        &server,
        &gate,
        crate::native::pos(position),
        abi::NO_FACE,
        slot,
        expected.clone(),
        1,
        output.clone(),
        &mut storage,
    )
}

fn spawn_from_player(
    world: &World,
    player: &Player,
    edits: &[Edit],
    plan: impl FnOnce() -> Option<Vec<TransferEdit>>,
    staged: Option<crate::interaction::ItemHands>,
    selected: Option<usize>,
) -> Option<()> {
    let server = world.server.upgrade()?;
    if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let _gate = world.try_entity_checkpoint()?;
            if player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            if staged.is_some_and(|hands| {
                edits
                    .iter()
                    .any(|edit| !hands.matches(player, edit.slot, &edit.expected))
            }) {
                return None;
            }
            let outputs = plan()?;
            let prepared = prepare(player.inventory(), edits)?;
            if selected
                .is_some_and(|slot| usize::from(prepared.inventory.get_selected_slot()) != slot)
            {
                return None;
            }
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, edits, path.clone())?;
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
            let transfer = player_spawn_transfer(
                checkpoint.player,
                checkpoint.before,
                checkpoint.after,
                outputs,
            );
            let mut storage =
                menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
            let mut storage = PublicationStorage {
                world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(edits);
            if let Some(hands) = staged {
                for edit in edits {
                    hands.mirror(edit.slot, &edit.replacement);
                }
            }
            Some(())
        })?;
    for edit in edits {
        player.sync_hand_slot(edit.slot, edit.replacement.clone());
    }
    Some(())
}

fn plan_give(
    world: &World,
    player: &Player,
    image: &Image,
    source: &ItemStack,
    overflow: bool,
) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
    if !overflow {
        return Some((give_edits(image, source)?, Vec::new()));
    }
    let (edits, remaining) = give_split(image, source)?;
    let mut publications = Vec::new();
    if remaining != 0 {
        publications.push(player_drop(
            world,
            player,
            source.copy_with_count(remaining),
        )?);
    }
    Some((edits, publications))
}

fn plan_hand_exchange(
    image: &Image,
    slot: usize,
    expected: &ItemStack,
    output: &ItemStack,
    creative: bool,
) -> Option<(Vec<Edit>, u8)> {
    if expected.is_empty() || !same(image.slots.get(slot)?, expected) {
        return None;
    }
    let (mut edits, remainder) = give_split(image, output)?;
    let replacement = |stack: &ItemStack| {
        if creative {
            stack.clone()
        } else {
            stack.copy_with_count(stack.item_count - 1)
        }
    };
    if let Some(hand) = edits.iter_mut().find(|edit| edit.slot == slot) {
        hand.replacement = replacement(&hand.replacement);
    } else {
        edits.push(Edit {
            slot,
            expected: expected.clone(),
            replacement: replacement(expected),
        });
    }
    Some((edits, remainder))
}

/// Ordinary Item.use exchanges debit before insertion, so a consumed final
/// input can release an inventory slot even when every other slot is full.
fn plan_ordinary_hand_exchange(
    image: &mut Image,
    slot: usize,
    expected: &ItemStack,
    output: &ItemStack,
    retain_input: bool,
) -> Option<(Vec<Edit>, u8)> {
    if retain_input {
        return plan_hand_exchange(image, slot, expected, output, true);
    }
    if expected.is_empty() || !same(image.slots.get(slot)?, expected) {
        return None;
    }
    image.slots[slot] = expected.copy_with_count(expected.item_count - 1);
    let (mut edits, remaining) = give_split(image, output)?;
    if let Some(hand) = edits.iter_mut().find(|edit| edit.slot == slot) {
        hand.expected = expected.clone();
    } else {
        edits.push(Edit {
            slot,
            expected: expected.clone(),
            replacement: image.slots[slot].clone(),
        });
    }
    Some((edits, remaining))
}

/// # Safety
/// Both stack descriptors must remain valid for this call.
pub unsafe fn exchange_hand(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
) -> bool {
    // SAFETY: the caller lends both saved stack descriptors.
    unsafe { exchange_hand_with(world, player, hand, expected, output, false, false) }
}

/// # Safety
/// Both stack descriptors must remain valid for this call.
pub unsafe fn exchange_ordinary_hand(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
    consume_creative: bool,
) -> bool {
    // SAFETY: the caller lends both saved stack descriptors.
    unsafe {
        exchange_hand_with(
            world,
            player,
            hand,
            expected,
            output,
            consume_creative,
            true,
        )
    }
}

unsafe fn exchange_hand_with(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
    consume_creative: bool,
    debit_first: bool,
) -> bool {
    if crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let (Some(expected), Some(output), Some(server)) = (
        parse_stack(expected),
        parse_stack(output),
        world.server.upgrade(),
    ) else {
        return false;
    };
    let creative = player.is_creative() && !consume_creative;
    let plan = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let mut image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let slot = if hand == pumpkin_util::Hand::Right {
                usize::from(image.selected)
            } else {
                PlayerInventory::OFF_HAND_SLOT
            };
            let (edits, remaining) = if debit_first {
                plan_ordinary_hand_exchange(&mut image, slot, &expected, &output, creative)?
            } else {
                plan_hand_exchange(&image, slot, &expected, &output, creative)?
            };
            Some((edits, remaining, slot))
        });
    let Some((edits, remaining, slot)) = plan else {
        return false;
    };
    let selected = (hand == pumpkin_util::Hand::Right).then_some(slot);
    if remaining > 0 && !creative {
        return player_drop(world, player, output.copy_with_count(remaining)).is_some_and(|drop| {
            spawn_from_player(world, player, &edits, || Some(vec![drop]), None, selected).is_some()
        });
    }
    let Some(prepared) = prepare(player.inventory(), &edits) else {
        return false;
    };
    if selected.is_some_and(|slot| usize::from(prepared.inventory.get_selected_slot()) != slot) {
        return false;
    }
    prepared.commit(&edits);
    sync_slot_edits(player, edits);
    if remaining > 0 {
        player.drop_item(output.copy_with_count(remaining));
    }
    true
}

fn player_drop(world: &World, player: &Player, stack: ItemStack) -> Option<TransferEdit> {
    use pumpkin_core::plugin::api::events::entity::{
        entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent,
    };

    let server = world.server.upgrade()?;
    if stack.is_empty()
        || stack.item_count > stack.get_max_stack_size()
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        || server.plugin_manager.has_handlers::<ItemSpawnEvent>()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let entity = player.prepare_drop_entity(Uuid::new_v4(), stack);
    let mut record = NbtCompound::new();
    entity.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan { dimension, record })
}

#[cfg(test)]
pub fn fixture_cursor_transfer(mut image: Image, key: &str, credit: ItemStack) -> Option<Transfer> {
    let before = image.encode()?;
    let old_cursor = image.cursor.clone();
    let source = credit.copy_with_count(credit.item_count.checked_add(3)?);
    let remaining = credit.copy_with_count(3);
    apply_cursor_edit(&mut image, &old_cursor, &old_cursor, credit)?;
    image.revision = image.revision.checked_add(1)?;
    let mut transfer = archive_player_transfer(
        key.to_owned(),
        None,
        pumpkin_nbt::Nbt::from(old_cursor.to_nbt()?)
            .write_canonical()
            .to_vec(),
        image.player,
        before,
        image.encode()?,
    );
    let id = Uuid::new_v4();
    let mut record = NbtCompound::new();
    record.put_uuid("UUID", id);
    record.put_string("id", "minecraft:item".to_owned());
    record.put_short("PickupDelay", 0);
    record.put_compound("Item", source.to_nbt()?);
    let after = debit_record(&record, id, &source, &remaining, false).ok()??;
    transfer.edits.push(TransferEdit {
        target: Target::Entity(id),
        before: Some(entity::encode("world", id, &record)?),
        after: Some(entity::encode("world", id, &after)?),
    });
    Some(transfer)
}

#[cfg(test)]
pub fn fixture_give_transfer(mut image: Image, key: &str, source: &ItemStack) -> Option<Transfer> {
    let before = image.encode()?;
    let edits = give_edits(&image, source)?;
    for edit in edits {
        image.slots[edit.slot] = edit.replacement;
    }
    image.revision = image.revision.checked_add(1)?;
    let expected = pumpkin_nbt::Nbt::from(source.to_nbt()?)
        .write_canonical()
        .to_vec();
    Some(archive_player_transfer(
        key.to_owned(),
        Some(expected),
        Vec::new(),
        image.player,
        before,
        image.encode()?,
    ))
}

#[cfg(test)]
pub fn fixture_give_overflow_transfer(
    mut image: Image,
    key: &str,
    source: &ItemStack,
) -> Option<Transfer> {
    let before = image.encode()?;
    let (edits, remaining) = give_split(&image, source)?;
    for edit in edits {
        image.slots[edit.slot] = edit.replacement;
    }
    image.revision = image.revision.checked_add(1)?;
    let expected = pumpkin_nbt::Nbt::from(source.to_nbt()?)
        .write_canonical()
        .to_vec();
    let mut transfer = archive_player_transfer(
        key.to_owned(),
        Some(expected),
        Vec::new(),
        image.player,
        before,
        image.encode()?,
    );
    if remaining != 0 {
        let (mut journal, _, _) = menu_checkpoint::fixture_drop_journal(image.player);
        let mut plan = journal.pending.drops.pop()?;
        plan.record
            .put_compound("Item", source.copy_with_count(remaining).to_nbt()?);
        transfer.edits.push(publication(&plan)?);
    }
    Some(transfer)
}

#[test]
fn hand_exchange_verifies_stack_and_obeys_creative_and_overflow() -> Result<(), &'static str> {
    use pumpkin_data::item::Item;

    let bottles = ItemStack::new(2, &Item::GLASS_BOTTLE);
    let output = ItemStack::new(1, &Item::DIAMOND);
    let mut image = Image {
        player: Uuid::nil(),
        revision: 0,
        selected: 5,
        slots: vec![ItemStack::new(64, &Item::STONE); 41],
        cursor: ItemStack::EMPTY.clone(),
    };
    image.slots[5] = bottles.clone();
    assert!(plan_hand_exchange(&image, 4, &bottles, &output, false).is_none());
    let (edits, remaining) = plan_hand_exchange(&image, 5, &bottles, &output, false)
        .ok_or("expected a survival exchange plan")?;
    assert_eq!(remaining, 1);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].replacement.item_count, 1);
    image.slots[6] = ItemStack::EMPTY.clone();
    let (edits, remaining) = plan_hand_exchange(&image, 5, &bottles, &output, true)
        .ok_or("expected a creative exchange plan")?;
    assert_eq!(remaining, 0);
    assert!(
        edits
            .iter()
            .any(|edit| edit.slot == 5 && same(&edit.replacement, &bottles))
    );
    assert!(
        edits
            .iter()
            .any(|edit| edit.slot == 6 && same(&edit.replacement, &output))
    );
    Ok(())
}

#[test]
fn ordinary_exchange_debits_before_insertion_and_preserves_exact_preimages()
-> Result<(), &'static str> {
    use pumpkin_data::item::Item;

    let bottle = ItemStack::new(1, &Item::GLASS_BOTTLE);
    let output = ItemStack::new(1, &Item::DIAMOND);
    let mut image = Image {
        player: Uuid::nil(),
        revision: 0,
        selected: 5,
        slots: vec![ItemStack::new(64, &Item::STONE); 41],
        cursor: ItemStack::EMPTY.clone(),
    };
    image.slots[5] = bottle.clone();
    assert!(plan_ordinary_hand_exchange(&mut image, 4, &bottle, &output, false).is_none());
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottle, &output, false)
        .ok_or("expected final input to release a slot")?;
    assert_eq!(remaining, 0);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].slot, 5);
    assert!(same(&edits[0].expected, &bottle));
    assert!(same(&edits[0].replacement, &output));

    let bottles = ItemStack::new(2, &Item::GLASS_BOTTLE);
    image.slots[5] = bottles.clone();
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottles, &output, false)
        .ok_or("expected overflow plan")?;
    assert_eq!(remaining, 1);
    assert_eq!(edits.len(), 1);
    assert!(same(&edits[0].expected, &bottles));
    assert!(same(&edits[0].replacement, &bottle));
    image.slots[5] = bottles.clone();
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottles, &output, true)
        .ok_or("expected creative retention plan")?;
    assert_eq!(remaining, 1);
    assert!(same(&edits[0].replacement, &bottles));
    Ok(())
}

#[test]
fn journaled_give_plans_all_slots_or_none() {
    let stone = ItemStack::new(64, &pumpkin_data::item::Item::STONE);
    let diamond = |count| ItemStack::new(count, &pumpkin_data::item::Item::DIAMOND);
    let mut slots = vec![stone; 41];
    slots[5] = diamond(63);
    slots[40] = diamond(63);
    let image = Image {
        player: Uuid::nil(),
        revision: 0,
        selected: 5,
        slots,
        cursor: ItemStack::EMPTY.clone(),
    };
    assert!(give_edits(&image, &diamond(3)).is_none());
    let edits = give_edits(&image, &diamond(2));
    assert!(edits.is_some_and(|edits| {
        edits.len() == 2
            && edits
                .iter()
                .all(|edit| edit.expected.item_count == 63 && edit.replacement.item_count == 64)
    }));
    assert_eq!(image.slots[5].item_count, 63);
    assert_eq!(image.slots[40].item_count, 63);
    let split = give_split(&image, &diamond(3));
    assert!(split.is_some_and(|(edits, remaining)| edits.len() == 2 && remaining == 1));
    let split = give_split(
        &image,
        &ItemStack::new(7, &pumpkin_data::item::Item::GOLD_INGOT),
    );
    assert!(split.is_some_and(|(edits, remaining)| edits.is_empty() && remaining == 7));
}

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

unsafe extern "C" fn atomic_give(raw: WorldRef, player: EntityRef, source: Str) -> bool {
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
unsafe extern "C" fn atomic_give_archive(
    raw: WorldRef,
    player: EntityRef,
    source: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: forward the same borrowed ABI descriptors.
    unsafe { durable_give_archive(raw, player, source, archive, false) }
}

unsafe extern "C" fn give_archive_or_drop(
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

/// Project hunger and saturation with the native eating rules.
fn food_balance(level: u8, saturation: f32, nutrition: u8, saturation_added: f32) -> (u8, f32) {
    let level = level.saturating_add(nutrition).min(20);
    (
        level,
        (saturation + saturation_added).clamp(0.0, f32::from(level)),
    )
}

unsafe extern "C" fn food_archive_record(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
    // SAFETY: the planner receives the pointer to this synchronous output.
    let result = unsafe { &mut *ctx.cast::<Option<Vec<u8>>>() };
    if key == 0 && (1..=abi::MAX_SAVED_DATA_BYTES).contains(&value.len) && !value.ptr.is_null() {
        // SAFETY: the nonempty bounded bytes live for this call.
        *result = Some(unsafe { value.bytes() }.to_vec());
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "validate the ABI descriptor and prepare one settlement"
)]
pub unsafe extern "C" fn finish_food_archive(
    raw: WorldRef,
    player: EntityRef,
    food: Str,
    key: u64,
    expected: Str,
    context: *mut std::ffi::c_void,
    plan: abi::FoodArchivePlanFn,
) -> i32 {
    use pumpkin_core::entity::living::LivingEntity;
    use pumpkin_data::data_component_impl::{
        ConsumableImpl, FoodImpl, OminousBottleAmplifierImpl, PotionContentsImpl,
        SuspiciousStewEffectsImpl,
    };

    // SAFETY: the world, player and food are borrowed for this call.
    let (Some(world), Some(player), Some(stack)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        parse_stack(food),
    ) else {
        return 0;
    };
    let (Some(food), Some(consumable)) = (
        stack.get_data_component::<FoodImpl>(),
        stack.get_data_component::<ConsumableImpl>(),
    ) else {
        return 0;
    };
    let Ok(nutrition) = u8::try_from(food.nutrition) else {
        return 0;
    };
    if stack.item_count != 1
        || nutrition == 0
        || !food.saturation.is_finite()
        || food.saturation < 0.0
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !player.can_eat(food.can_always_eat)
    {
        return 0;
    }
    let pending = (!consumable.effects.is_empty()
        || stack.get_data_component::<PotionContentsImpl>().is_some()
        || stack
            .get_data_component::<OminousBottleAmplifierImpl>()
            .is_some()
        || stack
            .get_data_component::<SuspiciousStewEffectsImpl>()
            .is_some())
    .then_some(&stack);
    if crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || expected.len == 0
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || expected.ptr.is_null()
        || context.is_null()
    {
        return -2;
    }
    let prepared = if pending.is_some() {
        let Some(prepared) = player.living_entity.prepare_consumption(player, &stack) else {
            return -1;
        };
        Some(prepared)
    } else {
        None
    };
    let creative = player.is_creative();
    let remainder = LivingEntity::detached_use_remainder(&stack, creative);
    let bytes = remainder
        .to_nbt()
        .map_or_default(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical());
    let mut replacement = None::<Vec<u8>>;
    let sink = abi::Sink {
        ctx: (&raw mut replacement).cast(),
        put: food_archive_record,
    };
    // SAFETY: the planner context and remainder are valid until it returns.
    let result = unsafe { plan(context, Str::new(&bytes), sink) };
    let Some(replacement) = replacement.filter(|_| matches!(result, 1 | 2)) else {
        return -2;
    };
    let Some(archive) = crate::block_output::archive_edit(&abi::OutputArchiveEdit {
        key,
        expected_present: true,
        expected,
        replacement: Str::new(&replacement),
    }) else {
        return -2;
    };
    let Some((edits, feedback)) = commit_food_archive(
        world,
        player,
        archive,
        (nutrition, food.saturation, food.can_always_eat),
        (result == 2 && !remainder.is_empty()).then_some(&remainder),
        prepared,
        creative,
    ) else {
        return -2;
    };
    sync_give(player, Some(edits));
    player.send_health();
    if let Some(feedback) = feedback {
        player
            .living_entity
            .publish_consumption_feedback(player, feedback);
    }
    player
        .living_entity
        .publish_checkpointed_food(player, &stack);
    1
}

#[expect(
    clippy::too_many_lines,
    reason = "compare and publish all participants under the same fences"
)]
fn commit_food_archive(
    world: &World,
    player: &Player,
    archive: TransferEdit,
    nutrition: (u8, f32, bool),
    remainder: Option<&ItemStack>,
    consumption: Option<pumpkin_core::entity::living::PreparedConsumption>,
    creative: bool,
) -> Option<(
    Vec<Edit>,
    Option<pumpkin_core::entity::living::ConsumptionFeedback>,
)> {
    use crate::menu_checkpoint::transfer::player::{
        PlayerStorage, food_image, meal_image, vitals_image, write_vitals_image,
    };
    use pumpkin_core::data::player_server::PENDING_FOOD_EFFECTS;

    let server = world.server.upgrade()?;
    let storage = &server.player_data_storage;
    if storage.save_root()? != world.level.level_folder.root_folder {
        return None;
    }
    let id = player.gameprofile.id;
    let (nutrition, saturation_modifier, always_edible) = nutrition;
    storage.with_transfer_save(player, |save| {
        let mut image = Image::from_nbt(id, &save.nbt)?;
        let (edits, publications) = match remainder {
            Some(stack) => plan_give(world, player, &image, stack, true)?,
            None => (Vec::new(), Vec::new()),
        };
        let _world = if publications.is_empty() {
            None
        } else {
            Some(world.try_entity_checkpoint()?)
        };
        let effects_checkpoint = player.try_food_effects_checkpoint()?;
        if effects_checkpoint.is_some() || save.nbt.get(PENDING_FOOD_EFFECTS).is_some() {
            return None;
        }
        let settle = |living: Option<(
            &pumpkin_nbt::compound::NbtCompound,
            &pumpkin_nbt::compound::NbtCompound,
        )>| {
            let prepared = prepare(player.inventory(), &edits)?;
            if !prepared.matches_image(&image)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
                || !player.living_entity.is_alive()
                || player.is_creative() != creative
                || !player.can_eat(always_edible)
                || player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
            {
                return None;
            }
            let level = player.hunger_manager.level.load();
            let saturation = player.hunger_manager.saturation.load();
            if save.nbt.get_int("foodLevel")? != i32::from(level)
                || save.nbt.get_float("foodSaturationLevel")?.to_bits() != saturation.to_bits()
            {
                return None;
            }
            let (next_level, next_saturation) =
                food_balance(level, saturation, nutrition, saturation_modifier);
            let image_for = if living.is_some() {
                meal_image
            } else {
                food_image
            };
            let before = image_for(id, &save.nbt)?;
            let mut nbt = save.nbt.clone();
            apply_archive_slot_edits(&mut image, &edits)?;
            image.revision = image.revision.checked_add(1)?;
            image.write_nbt(&mut nbt)?;
            nbt.put_int("foodLevel", i32::from(next_level));
            nbt.put_float("foodSaturationLevel", next_saturation);
            if let Some((before, after)) = living {
                if vitals_image(&save.nbt) != vitals_image(before)
                    || before
                        .get("Pos")
                        .is_some_and(|position| save.nbt.get("Pos") != Some(position))
                {
                    return None;
                }
                write_vitals_image(&mut nbt, &vitals_image(after));
                for key in ["Pos", "fall_distance"] {
                    if let Some(value) = after.get(key) {
                        nbt.put(key, value.clone());
                    }
                }
                if after.get_bool("moddedmc:dismount") == Some(true) {
                    nbt.child_tags.remove("RootVehicle");
                }
            }
            let after = image_for(id, &nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if image_for(id, &persisted)? != before {
                return None;
            }
            let mut transfer = Transfer {
                id: Uuid::new_v4(),
                edits: vec![
                    archive,
                    TransferEdit {
                        target: if living.is_some() {
                            Target::PlayerMeal(id)
                        } else {
                            Target::PlayerFood(id)
                        },
                        before: Some(before),
                        after: Some(after),
                    },
                ],
            };
            transfer.edits.extend(publications);
            complete_archive(commit_with_publications(
                &saved_data::world_save_path(world),
                &transfer,
                world,
                &server,
                &mut PlayerStorage(storage),
            ))?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            player.hunger_manager.set_level(next_level);
            player.hunger_manager.set_saturation(next_saturation);
            Some(())
        };
        if let Some(consumption) = consumption {
            let feedback = player.living_entity.with_consumption_checkpoint(
                player,
                consumption,
                |before, after, _| settle(Some((before, after))).is_some(),
            )?;
            Some((edits, Some(feedback)))
        } else {
            let _mutation = player.get_entity().try_checkpoint_mutation()?;
            settle(None)?;
            Some((edits, None))
        }
    })
}

unsafe extern "C" fn atomic_give_actor(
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

unsafe extern "C" fn give_actor_or_drop(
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

unsafe extern "C" fn give_mob_or_drop(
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

unsafe extern "C" fn give_block_or_drop(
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

/// Journal one exact native slot debit with player inventory or menu delivery.
pub fn withdraw_native<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    withdrawal: &crate::containers::NativeWithdrawal,
    into_inventory: bool,
) -> bool {
    let Some((server, destination, remote)) = withdrawal_worlds::<REMOTE>(world, player) else {
        return false;
    };
    if menu.is_none() && !into_inventory {
        return false;
    }
    let view = menu.and_then(|(menu, cursor)| {
        crate::inventory_menu::withdrawal_view(player, menu).map(|view| (view, cursor))
    });
    if menu.is_some() && view.is_none() {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_cursor(player, |save, live_cursor, _| {
            if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
                || !std::ptr::eq(destination.as_ref(), player.world().as_ref())
                || player.get_entity().is_removed()
            {
                return None;
            }
            if let Some((view, expected_cursor)) = &view
                && (!std::sync::Arc::ptr_eq(view, &*player.current_screen_handler.try_lock().ok()?)
                    || !same(live_cursor, expected_cursor))
            {
                return None;
            }
            let gate = world.try_entity_checkpoint()?;
            let _destination_gate = if remote {
                Some(destination.try_entity_checkpoint()?)
            } else {
                None
            };
            let credit = withdrawal.expected.copy_with_count(withdrawal.debit.count);
            let id = player.gameprofile.id;
            let mut image = Image::from_nbt(id, &save.nbt)?;
            if !same(live_cursor, &image.cursor)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            let (slots, publications, cursor) = if into_inventory {
                let (slots, publications) = plan_give(&destination, player, &image, &credit, true)?;
                (slots, publications, image.cursor.clone())
            } else {
                (
                    Vec::new(),
                    Vec::new(),
                    native_cursor_credit(live_cursor, &credit)?,
                )
            };
            let prepared = prepare(player.inventory(), &slots)?;
            if !prepared.matches_image(&image) {
                return None;
            }

            let before = image.encode()?;
            apply_archive_slot_edits(&mut image, &slots)?;
            image.cursor = cursor;
            image.revision = image.revision.checked_add(1)?;
            let after = image.encode()?;
            let mut nbt = save.nbt.clone();
            image.write_nbt(&mut nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if Image::from_nbt(id, &persisted)?.encode()? != before {
                return None;
            }

            let path = saved_data::world_save_path(world);
            let mut storage =
                menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
            let committed = crate::containers::settle_withdrawal(
                world,
                &server,
                &gate,
                withdrawal,
                &mut storage,
                |cell, storage| {
                    let transfer = block_give_transfer(id, before, after, cell, publications);
                    match commit_with_publications(&path, &transfer, world, &server, storage) {
                        TransferOutcome::Rejected(_) => false,
                        TransferOutcome::Applied => true,
                        TransferOutcome::CommittedPending(_) => {
                            saved_data::fail_stop("native container withdrawal requires recovery")
                        }
                    }
                },
            );
            if !committed {
                return None;
            }
            player.menu_checkpoint.store(metadata);
            *live_cursor = image.cursor;
            prepared.commit(&slots);
            Some(slots)
        });
    sync_give(player, result)
}

fn withdrawal_worlds<const REMOTE: bool>(
    source: &World,
    player: &Player,
) -> Option<(
    std::sync::Arc<pumpkin_core::server::Server>,
    std::sync::Arc<World>,
    bool,
)> {
    if player.get_entity().is_removed()
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let server = source.server.upgrade()?;
    let destination = player.world();
    let remote = !std::ptr::eq(source, destination.as_ref());
    if remote
        && (!REMOTE
            || source.level.level_folder.root_folder != destination.level.level_folder.root_folder
            || !std::sync::Arc::ptr_eq(&server, &destination.server.upgrade()?))
    {
        return None;
    }
    Some((server, destination, remote))
}

fn native_cursor_credit(cursor: &ItemStack, credit: &ItemStack) -> Option<ItemStack> {
    if !cursor.is_empty() && !same(cursor, &credit.copy_with_count(cursor.item_count)) {
        return None;
    }
    let count = cursor.item_count.checked_add(credit.item_count)?;
    (count <= credit.get_max_stack_size()).then(|| credit.copy_with_count(count))
}

fn block_give_transfer(
    player: Uuid,
    before: Vec<u8>,
    after: Vec<u8>,
    cell: TransferEdit,
    publications: Vec<TransferEdit>,
) -> Transfer {
    let mut transfer = player_block_transfer(player, before, after, Some(cell));
    transfer.edits.extend(publications);
    transfer
}

#[cfg(test)]
pub fn fixture_block_give_overflow_transfer(
    mut image: Image,
    cell: TransferEdit,
    source: &ItemStack,
) -> Option<Transfer> {
    let (edits, remaining) = give_split(&image, source)?;
    let (before, after) = player_slot_images(&mut image, &edits)?;
    let mut publications = Vec::new();
    if remaining != 0 {
        let (mut journal, _, _) = menu_checkpoint::fixture_drop_journal(image.player);
        let mut plan = journal.pending.drops.pop()?;
        plan.record
            .put_compound("Item", source.copy_with_count(remaining).to_nbt()?);
        publications.push(publication(&plan)?);
    }
    Some(block_give_transfer(
        image.player,
        before,
        after,
        cell,
        publications,
    ))
}

fn sync_give(player: &Player, result: Option<Vec<Edit>>) -> bool {
    let Some(edits) = result else {
        return false;
    };
    for edit in edits {
        player.sync_hand_slot(edit.slot, edit.replacement);
    }
    true
}

struct Prepared<'a> {
    equipment: MutexGuard<'a, EntityEquipment>,
    main: RwLockWriteGuard<'a, [ItemStack; PlayerInventory::MAIN_SIZE]>,
    inventory: &'a PlayerInventory,
}

fn prepare<'a>(inventory: &'a PlayerInventory, edits: &[Edit]) -> Option<Prepared<'a>> {
    // Never wait for player inventory while the world/entity locks are held.
    // Take equipment before main inventory, like PlayerInventory::swap_item.
    let equipment = inventory.entity_equipment.try_lock().ok()?;
    let main = inventory.main_inventory.try_write().ok()?;
    for edit in edits {
        if edit.slot >= PlayerInventory::MAIN_SIZE {
            let slot = inventory.equipment_slots.get(&edit.slot)?;
            if !same(&equipment.get(slot), &edit.expected) {
                return None;
            }
            if edit.slot != PlayerInventory::OFF_HAND_SLOT
                && !edit.replacement.is_empty()
                && !same(&edit.expected, &edit.replacement)
                && (edit.replacement.item_count != 1
                    || !inventory.equipment_admitted(&edit.replacement, slot)
                    || !edit
                        .replacement
                        .get_data_component::<EquippableImpl>()
                        .is_some_and(|eq| {
                            std::mem::discriminant(eq.slot) == std::mem::discriminant(slot)
                                && eq.allowed_entities.as_ref().is_none_or(|allowed| {
                                    allowed.contains(&pumpkin_data::entity::EntityType::PLAYER)
                                })
                        }))
            {
                return None;
            }
        } else if !same(&main[edit.slot], &edit.expected) {
            return None;
        }
    }
    Some(Prepared {
        equipment,
        main,
        inventory,
    })
}

#[cfg(test)]
pub fn fixture_compare_slot(
    inventory: &PlayerInventory,
    slot: usize,
    expected: ItemStack,
    replacement: ItemStack,
) -> bool {
    let edits = [Edit {
        slot,
        expected,
        replacement,
    }];
    let Some(prepared) = prepare(inventory, &edits) else {
        return false;
    };
    prepared.commit(&edits);
    true
}

impl Prepared<'_> {
    fn matches_image(&self, image: &Image) -> bool {
        image.selected == self.inventory.get_selected_slot()
            && image.slots.len() == 41
            && self
                .main
                .iter()
                .zip(&image.slots)
                .all(|(live, saved)| same(live, saved))
            && (36..41).all(|slot| {
                self.inventory
                    .equipment_slots
                    .get(&slot)
                    .is_some_and(|equipment| {
                        same(&self.equipment.get(equipment), &image.slots[slot])
                    })
            })
    }

    // All indices, counts, preimages and equipment mappings are validated.
    // No fallible work after the block entity commits.
    fn commit(mut self, edits: &[Edit]) {
        for edit in edits {
            if edit.slot >= PlayerInventory::MAIN_SIZE {
                self.equipment.put(
                    &self.inventory.equipment_slots[&edit.slot],
                    edit.replacement.clone(),
                );
            } else {
                self.main[edit.slot] = edit.replacement.clone();
            }
        }
    }
}

struct DataEdit {
    key: String,
    expected: Option<NbtTag>,
    replacement: Option<NbtTag>,
}

const fn valid_bytes(bytes: Str) -> bool {
    bytes.len <= abi::MAX_ENTITY_DATA_BYTES && (bytes.len == 0 || !bytes.ptr.is_null())
}

fn compound(bytes: Str) -> Result<Option<NbtTag>, ()> {
    if !valid_bytes(bytes) {
        return Err(());
    }
    if bytes.len == 0 {
        return Ok(None);
    }
    // SAFETY: the caller borrows its descriptors for the synchronous ABI call.
    crate::content::read_nbt(unsafe { bytes.bytes() })
        .map(|nbt| Some(NbtTag::Compound(nbt)))
        .ok_or(())
}

fn parse_data(edits: &[abi::ActorDataEdit]) -> Option<Vec<DataEdit>> {
    let mut result: Vec<DataEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if edit.key.ptr.is_null() || edit.key.len > abi::MAX_ENTITY_DATA_KEY {
            return None;
        }
        // SAFETY: keys are borrowed from the caller for this call.
        let key = unsafe { edit.key.str() };
        let (namespace, path) = key.split_once(':')?;
        if namespace.is_empty()
            || path.is_empty()
            || namespace == "moddedmc"
            || !namespace
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.'))
            || !path
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'/'))
            || result.iter().any(|prior| prior.key == key)
        {
            return None;
        }
        result.push(DataEdit {
            key: key.to_owned(),
            expected: compound(edit.expected).ok()?,
            replacement: compound(edit.replacement).ok()?,
        });
    }
    Some(result)
}

fn payload_tag(bytes: Str) -> Option<NbtTag> {
    if !valid_bytes(bytes) {
        return None;
    }
    // SAFETY: the caller's payload lives through the synchronous call.
    Some(NbtTag::ByteArray(
        unsafe { bytes.bytes() }
            .iter()
            .map(|b| b.cast_signed())
            .collect(),
    ))
}

#[derive(Clone, Copy)]
enum PayloadKind<'a> {
    Actor,
    ActorRider(&'a RiderEdit<'a>),
    Mob,
    ManagedMob(managed_mob::Admission<'a>),
    ReplaceVillager(managed_mob::Admission<'a>, &'a Entity, &'a NbtCompound),
    RemoveRoot(&'a NbtCompound),
}

impl PayloadKind<'_> {
    const fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Actor | Self::ActorRider(_) => ("native_actor", "native_actor_data"),
            Self::Mob | Self::ManagedMob(_) | Self::ReplaceVillager(..) | Self::RemoveRoot(_) => {
                ("mob", "state")
            }
        }
    }

    const fn registered_kind(self) -> Option<&'static str> {
        match self {
            Self::ManagedMob(admission) | Self::ReplaceVillager(admission, ..) => {
                Some(admission.kind)
            }
            Self::Actor | Self::ActorRider(_) | Self::Mob | Self::RemoveRoot(_) => None,
        }
    }
}

struct RiderEdit<'a> {
    rider: &'a Entity,
    state: (NbtTag, NbtTag),
}

pub static ACTOR_RIDER_TRANSACTION: abi::ActorRiderTransactionV1Data =
    abi::ActorRiderTransactionV1Data {
        base: abi::ActorRiderTransactionV1 {
            size: size_of::<abi::ActorRiderTransactionV1Data>(),
            compare: compare_actor_rider,
        },
        compare_with_data: compare_actor_rider_with_data,
    };

unsafe extern "C" fn compare_actor_rider(
    world: WorldRef,
    actor: EntityRef,
    rider: EntityRef,
    expected_actor: Str,
    next_actor: Str,
    expected_rider: Str,
    next_rider: Str,
) -> bool {
    let actor_data = abi::ActorPayloadEdit {
        expected: expected_actor,
        replacement: next_actor,
    };
    let rider_data = abi::ActorPayloadEdit {
        expected: expected_rider,
        replacement: next_rider,
    };
    // SAFETY: the legacy descriptor bytes are borrowed by the caller.
    unsafe {
        compare_actor_rider_with_data(
            world,
            actor,
            rider,
            &raw const actor_data,
            &raw const rider_data,
            std::ptr::null(),
            0,
        )
    }
}

unsafe extern "C" fn compare_actor_rider_with_data(
    world: WorldRef,
    actor: EntityRef,
    rider: EntityRef,
    actor_data: *const abi::ActorPayloadEdit,
    rider_data: *const abi::ActorPayloadEdit,
    data: *const abi::ActorDataEdit,
    count: usize,
) -> bool {
    if count > 32 || (count != 0 && data.is_null()) || (actor_data.is_null() && count == 0) {
        return false;
    }
    // SAFETY: the handles remain borrowed through the synchronous call.
    let (Some(world), Some(actor), Some(rider)) = (unsafe {
        (
            crate::content::world(world),
            crate::content::entity(actor),
            crate::content::entity(rider),
        )
    }) else {
        return false;
    };
    let borrowed = if count == 0 {
        &[]
    } else {
        // SAFETY: this non-null array is borrowed from the caller.
        unsafe { std::slice::from_raw_parts(data, count) }
    };
    // SAFETY: payload descriptors are borrowed from the caller.
    let (actor_data, Some(rider_data)) = (unsafe { (actor_data.as_ref(), rider_data.as_ref()) })
    else {
        return false;
    };
    let (Some(edits), Some(rider_before), Some(rider_after)) = (
        parse_data(borrowed),
        payload_tag(rider_data.expected),
        payload_tag(rider_data.replacement),
    ) else {
        return false;
    };
    let payload = if let Some(payload) = actor_data {
        let (Some(before), Some(after)) = (
            payload_tag(payload.expected),
            payload_tag(payload.replacement),
        ) else {
            return false;
        };
        if before == after && edits.is_empty() {
            return false;
        }
        Some((before, after))
    } else {
        None
    };
    if rider_before == rider_after
        || crate::mobs::registered_kind(rider).is_none()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let edit = RiderEdit {
        rider: rider.get_entity(),
        state: (rider_before, rider_after),
    };
    durable_actor_compare(
        world,
        actor.get_entity(),
        PayloadKind::ActorRider(&edit),
        None,
        &[],
        payload,
        edits,
        None,
        None,
        None,
        Vec::new(),
    )
    .is_some()
}

/// Check every preimage before changing the single authoritative custom-data
/// compound. Ordinary actor writes and save snapshots use this same lock.
fn actor_matches(
    saved: &NbtCompound,
    kind: PayloadKind<'_>,
    payload: Option<&(NbtTag, NbtTag)>,
    edits: &[DataEdit],
) -> bool {
    if matches!(kind, PayloadKind::RemoveRoot(_)) {
        return payload.is_none() && edits.is_empty();
    }
    actor_matches_payload(saved, kind.keys(), kind.registered_kind(), payload, edits)
}

fn actor_matches_payload(
    saved: &NbtCompound,
    (marker, key): (&str, &str),
    registered_kind: Option<&str>,
    payload: Option<&(NbtTag, NbtTag)>,
    edits: &[DataEdit],
) -> bool {
    let Some(namespace) = saved.get_compound("moddedmc") else {
        return false;
    };
    let Some(NbtTag::String(name)) = namespace.get(marker) else {
        return false;
    };
    registered_kind.is_none_or(|expected| &**name == expected)
        && payload.is_none_or(|(expected, _)| {
            namespace.get(key) == Some(expected)
                || (marker == "mob"
                    && namespace.get(key).is_none()
                    && matches!(expected, NbtTag::ByteArray(bytes) if bytes.is_empty()))
        })
        && edits
            .iter()
            .all(|edit| saved.get(&edit.key) == edit.expected.as_ref())
}

/// Called only after `actor_matches` succeeds under the same custom-data guard.
fn commit_actor(
    saved: &mut NbtCompound,
    kind: PayloadKind<'_>,
    payload: Option<(NbtTag, NbtTag)>,
    edits: Vec<DataEdit>,
) {
    if let Some((_, replacement)) = payload
        && let Some(NbtTag::Compound(namespace)) = saved.child_tags.get_mut("moddedmc")
    {
        namespace.put(kind.keys().1, replacement);
    }
    for edit in edits {
        if let Some(replacement) = edit.replacement {
            saved.put(&edit.key, replacement);
        } else {
            saved.child_tags.remove(edit.key.as_str());
        }
    }
}

fn actor_record_after(
    record: &NbtCompound,
    current: &NbtCompound,
    replacement: &NbtCompound,
) -> Option<NbtCompound> {
    if record.get_compound("data") != Some(current) {
        return None;
    }
    let mut after = record.clone();
    after.put_compound("data", replacement.clone());
    Some(after)
}

fn mounted_record_after(
    record: &NbtCompound,
    primary: (&NbtCompound, &NbtCompound),
    rider: (Uuid, &NbtCompound, &NbtCompound),
) -> Option<NbtCompound> {
    if record.get_compound("data") != Some(primary.0) {
        return None;
    }
    let mut after = record.clone();
    let Some(NbtTag::List(passengers)) = after.child_tags.get_mut("Passengers") else {
        return None;
    };
    let mut matching = passengers.iter_mut().filter_map(|tag| match tag {
        NbtTag::Compound(passenger) if passenger.get_uuid("UUID") == Some(rider.0) => {
            Some(passenger)
        }
        _ => None,
    });
    let passenger = matching.next()?;
    if matching.next().is_some()
        || passenger.get_compound("data") != Some(rider.1)
        || passenger
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    passenger.put_compound("data", rider.2.clone());
    after.put_compound("data", primary.1.clone());
    Some(after)
}

fn actor_entity_edit(
    dimension: &str,
    record: &NbtCompound,
    after: &NbtCompound,
) -> Option<TransferEdit> {
    let id = record.get_uuid("UUID")?;
    Some(TransferEdit {
        target: Target::Entity(id),
        before: Some(entity::encode(dimension, id, record)?),
        after: Some(entity::encode(dimension, id, after)?),
    })
}

fn direct_player_checkpoint(
    player: &Player,
    prepared: &Prepared<'_>,
    save: &MenuSave<'_>,
    slots: &[Edit],
    path: std::path::PathBuf,
) -> Option<(ExternalCheckpoint, (i64, [u8; 32]))> {
    let mut image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
    if !prepared.matches_image(&image) || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
    {
        return None;
    }
    let (before, after) = player_slot_images(&mut image, slots)?;
    let mut nbt = save.nbt.clone();
    image.write_nbt(&mut nbt)?;
    Some((
        ExternalCheckpoint {
            path,
            player: player.gameprofile.id,
            before_order: save.before_order,
            before_nbt: save.nbt.clone(),
            before,
            after,
        },
        menu_checkpoint::metadata(&nbt)?,
    ))
}

fn player_slot_images(image: &mut Image, slots: &[Edit]) -> Option<(Vec<u8>, Vec<u8>)> {
    let before = image.encode()?;
    for edit in slots {
        let slot = image.slots.get_mut(edit.slot)?;
        if !same(slot, &edit.expected) {
            return None;
        }
        *slot = edit.replacement.clone();
    }
    image.revision = image.revision.checked_add(1)?;
    Some((before, image.encode()?))
}

struct ActorBlockEdit {
    position: BlockPos,
    before: BlockCellSnapshot,
    after: NbtCompound,
}

fn actor_block_edit(block: &abi::ContentEntityEdit) -> Option<ActorBlockEdit> {
    if block.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || block.replacement.len > abi::MAX_BLOCK_ENTITY_BYTES
        || block.expected.ptr.is_null()
        || block.replacement.ptr.is_null()
        || block.incarnation == 0
    {
        return None;
    }
    let state = BlockStateId::from_runtime_id(block.state)?;
    // SAFETY: the caller borrows both descriptor slices for this call.
    let (before, after) = unsafe { (block.expected.bytes(), block.replacement.bytes()) };
    Some(ActorBlockEdit {
        position: crate::content::block_pos(block.position),
        before: BlockCellSnapshot {
            state,
            incarnation: block.incarnation,
            entity: Some(crate::content::read_nbt(before)?),
        },
        after: crate::content::read_nbt(after)?,
    })
}

pub fn commit_actor_transfer(
    path: &std::path::Path,
    transfer: &Transfer,
    storage: &mut impl Storage,
) -> TransferOutcome {
    if transfer
        .edits
        .iter()
        .any(|edit| matches!(edit.target, Target::Archive(_)))
    {
        saved_data::commit_persisted_archive_transfer(path, transfer, storage)
    } else {
        saved_data::commit_transfer(path, transfer, storage)
    }
}

fn commit_actor_decision(
    path: &std::path::Path,
    transfer: &Transfer,
    storage: &mut impl Storage,
) -> Option<()> {
    if !transfer.edits.is_empty() {
        match commit_actor_transfer(path, transfer, storage) {
            TransferOutcome::Rejected(_) => return None,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("actor transfer requires recovery")
            }
            TransferOutcome::Applied => {}
        }
    }
    Some(())
}

pub unsafe extern "C" fn set_actor_data_journaled(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: handles and descriptors are borrowed for the synchronous call.
    unsafe { actor_archive_publish(raw, actor, uuid, payload, archive, &[]) }
}

unsafe extern "C" fn compare_actor_player(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    if slots.is_null() || !(1..=41).contains(&slot_count) {
        return false;
    }
    // SAFETY: handles and descriptors are borrowed until return.
    let (Some(world), Some(actor), Some(uuid), Some(player), Some(payload)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor)
                .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>()),
            uuid.as_ref(),
            crate::content::entity(player).and_then(EntityBase::get_player),
            payload.as_ref(),
        )
    }) else {
        return false;
    };
    let actor = &actor.entity;
    if actor.entity_uuid.as_bytes() != uuid
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller supplies slot_count initialized borrowed edits.
    let (Some(slots), Some(before), Some(after), Some(server)) = (
        parse_edits(
            unsafe { std::slice::from_raw_parts(slots, slot_count) },
            true,
        ),
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        world.server.upgrade(),
    ) else {
        return false;
    };
    if before == after {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            durable_actor_compare(
                world,
                actor,
                PayloadKind::Actor,
                Some(player),
                &slots,
                Some((before, after)),
                Vec::new(),
                Some(save),
                None,
                None,
                Vec::new(),
            )?;
            Some(slots)
        });
    sync_give(player, result)
}

unsafe extern "C" fn compare_actor_publish(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
    archive: *const abi::OutputArchiveEdit,
    outputs: *const abi::NativeEntitySpawn,
    count: usize,
) -> bool {
    if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count) || outputs.is_null() {
        return false;
    }
    // SAFETY: the caller provides count borrowed descriptors for this call.
    unsafe {
        actor_archive_publish(
            raw,
            actor,
            uuid,
            payload,
            archive,
            std::slice::from_raw_parts(outputs, count),
        )
    }
}

unsafe fn actor_archive_publish(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    payload: *const abi::ActorPayloadEdit,
    archive: *const abi::OutputArchiveEdit,
    outputs: &[abi::NativeEntitySpawn],
) -> bool {
    // SAFETY: the handles and descriptors are borrowed for the synchronous call.
    let (Some(world), Some(actor), Some(uuid), Some(payload), Some(archive)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor)
                .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>()),
            uuid.as_ref(),
            payload.as_ref(),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    let actor = &actor.entity;
    if *uuid == [0; 16]
        || actor.entity_uuid.as_bytes() != uuid
        || saved_data::external_checkpoint().is_some()
        || (!archive.expected_present && archive.expected.len != 0)
        || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
        || archive.replacement.len > abi::MAX_SAVED_DATA_BYTES
        || (archive.expected.len != 0 && archive.expected.ptr.is_null())
        || (archive.replacement.len != 0 && archive.replacement.ptr.is_null())
    {
        return false;
    }
    let (Some(before), Some(after), Some(key)) = (
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        saved_data::transfer_key_name(archive.key),
    ) else {
        return false;
    };
    // SAFETY: the bounded archive images are borrowed through the call.
    let (expected, replacement) = unsafe {
        (
            archive
                .expected_present
                .then(|| archive.expected.bytes().to_vec()),
            Some(archive.replacement.bytes().to_vec()),
        )
    };
    if before == after || expected == replacement {
        return false;
    }
    let mut publications = vec![TransferEdit {
        target: Target::Archive(key),
        before: expected,
        after: replacement,
    }];
    for settings in outputs {
        let Some((destination, _, output)) = prepare_journaled_actor(settings) else {
            return false;
        };
        if !std::ptr::eq(world, destination.as_ref())
            || settings.uuid == *uuid
            || publications.iter().any(|edit| edit.target == output.target)
        {
            return false;
        }
        publications.push(output);
    }
    durable_actor_compare(
        world,
        actor,
        PayloadKind::Actor,
        None,
        &[],
        Some((before, after)),
        Vec::new(),
        None,
        None,
        None,
        publications,
    )
    .is_some()
}

fn serialized_passengers(root: &Entity) -> Option<Vec<(Uuid, std::sync::Arc<dyn EntityBase>)>> {
    let children = |actor: &Entity| {
        crate::lock(&actor.passengers)
            .iter()
            .filter(|rider| rider.get_player().is_none() && !rider.get_entity().is_removed())
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut pending: Vec<_> = children(root)
        .into_iter()
        .map(|rider| (root.entity_uuid, rider))
        .collect();
    let mut serialized: Vec<(_, std::sync::Arc<dyn EntityBase>)> = Vec::new();
    while let Some((parent, rider)) = pending.pop() {
        let base = rider.get_entity();
        if serialized.len() >= 64
            || base.entity_uuid == root.entity_uuid
            || serialized
                .iter()
                .any(|(_, prior)| prior.get_entity().entity_uuid == base.entity_uuid)
        {
            return None;
        }
        pending.extend(
            children(base)
                .into_iter()
                .map(|child| (base.entity_uuid, child)),
        );
        serialized.push((parent, rider));
    }
    serialized.sort_unstable_by_key(|(_, rider)| rider.get_entity().entity_uuid);
    Some(serialized)
}

struct MobReplacementStorage<'a, 'g> {
    primary: LiveEntityStorage<'a, 'g>,
    secondary: Option<LiveEntityStorage<'a, 'g>>,
}

impl Storage for MobReplacementStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        match self.secondary.as_mut() {
            Some(secondary) if *target == Target::Entity(secondary.id) => secondary.read(target),
            _ => self.primary.read(target),
        }
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        match self.secondary.as_mut() {
            Some(secondary) if edit.target == Target::Entity(secondary.id) => secondary.apply(edit),
            _ => self.primary.apply(edit),
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn durable_actor_compare(
    world: &World,
    actor: &Entity,
    kind: PayloadKind<'_>,
    player: Option<&Player>,
    slots: &[Edit],
    payload: Option<(NbtTag, NbtTag)>,
    edits: Vec<DataEdit>,
    save: Option<&MenuSave<'_>>,
    external: Option<ExternalCheckpoint>,
    block: Option<ActorBlockEdit>,
    publications: Vec<TransferEdit>,
) -> Option<()> {
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let _mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || !std::ptr::eq(world, actor.world.load().as_ref())
        || actor.get_vehicle().is_some()
        || matches!(kind, PayloadKind::ManagedMob(guard) | PayloadKind::ReplaceVillager(guard, ..)
            if !guard.matches(actor))
    {
        return None;
    }
    let riders = serialized_passengers(actor)?;
    let _rider_mutations = riders
        .iter()
        .map(|(_, rider)| rider.get_entity().try_checkpoint_mutation())
        .collect::<Option<Vec<_>>>()?;
    let current_riders = serialized_passengers(actor)?;
    if riders.len() != current_riders.len()
        || !riders.iter().zip(&current_riders).all(
            |((parent, rider), (current_parent, current))| {
                parent == current_parent && std::sync::Arc::ptr_eq(rider, current)
            },
        )
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let rider = if let PayloadKind::ActorRider(edit) = kind {
        let rider = edit.rider;
        if !riders
            .iter()
            .any(|(parent, passenger)| *parent == id && std::ptr::eq(passenger.get_entity(), rider))
            || !actor.is_alive()
            || !rider.is_alive()
            || rider.is_removed()
            || rider.has_passengers()
            || !std::ptr::eq(world, rider.world.load().as_ref())
            || !actor.has_passenger(rider.entity_id)
            || !rider
                .get_vehicle()
                .is_some_and(|vehicle| std::ptr::eq(actor, vehicle.get_entity()))
        {
            return None;
        }
        Some(edit)
    } else {
        None
    };
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let secondary = match kind {
        PayloadKind::ReplaceVillager(_, source, expected) => {
            let mutation = source.try_checkpoint_mutation()?;
            if source.is_removed()
                || !source.is_alive()
                || source.has_vehicle()
                || source.has_passengers()
                || !std::ptr::eq(world, source.world.load().as_ref())
                || source.entity_uuid == id
                || block.is_some()
            {
                return None;
            }
            let source_pos = source.chunk_pos.load();
            for candidate in server
                .worlds
                .load()
                .iter()
                .filter(|candidate| candidate.level.level_folder.root_folder == *root)
            {
                let (live, dormant) = candidate.entity_uuid_locations(source.entity_uuid)?;
                if !dormant.is_empty()
                    || if std::ptr::eq(world, candidate.as_ref()) {
                        live.as_slice() != [source_pos]
                    } else {
                        !live.is_empty()
                    }
                {
                    return None;
                }
            }
            menu_checkpoint::transfer::block::wait(
                &server,
                world.flush_entity_checkpoint(&gate, source_pos),
            )
            .ok()?;
            let source_record =
                world.checkpointed_entity_record(&gate, source_pos, source.entity_uuid)?;
            if *expected != source_record || source_record.get("Passengers").is_some() {
                return None;
            }
            Some((source, source_pos, source_record, mutation))
        }
        _ => None,
    };

    let (mut saved, prepared) = prepare_actor(
        &actor.custom_data,
        kind,
        player.map(|player| player.inventory().as_ref()),
        slots,
        payload.as_ref(),
        &edits,
        || actor.is_removed(),
    )?;
    let rider_state = if let Some(edit) = rider {
        let current = edit.rider.custom_data.try_lock().ok()?;
        if !actor_matches(&current, PayloadKind::Mob, Some(&edit.state), &[]) {
            return None;
        }
        let mut next = current.clone();
        commit_actor(
            &mut next,
            PayloadKind::Mob,
            Some(edit.state.clone()),
            Vec::new(),
        );
        Some((edit.rider.entity_uuid, current, next))
    } else {
        None
    };
    let mut replacement = saved.clone();
    commit_actor(&mut replacement, kind, payload, edits);
    let dimension = menu_checkpoint::dimension_key(world)?;
    let path = saved_data::world_save_path(world);
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: Vec::new(),
    };
    if let PayloadKind::RemoveRoot(expected) = kind {
        if *expected != record || record.get("Passengers").is_some() {
            return None;
        }
        transfer.edits.push(TransferEdit {
            target: Target::Entity(id),
            before: Some(entity::encode(&dimension, id, &record)?),
            after: None,
        });
    } else {
        let mut after_record = if let Some((id, current, next)) = &rider_state {
            mounted_record_after(&record, (&saved, &replacement), (*id, current, next))?
        } else {
            actor_record_after(&record, &saved, &replacement)?
        };
        if let PayloadKind::ManagedMob(guard) = kind {
            guard.update_hands(&mut after_record)?;
        }
        // A changed managed inventory needs a changed backing record.
        if record != after_record {
            transfer
                .edits
                .push(actor_entity_edit(&dimension, &record, &after_record)?);
        } else if external.is_some() {
            return None;
        }
    }
    if let Some((source, _, record, _)) = &secondary {
        transfer.edits.push(TransferEdit {
            target: Target::Entity(source.entity_uuid),
            before: Some(entity::encode(&dimension, source.entity_uuid, record)?),
            after: None,
        });
    }
    let external_call = external.is_some();
    let (checkpoint, metadata) =
        if let (Some(player), Some(prepared), Some(save)) = (player, prepared.as_ref(), save) {
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, prepared, save, slots, path.clone())?;
            (Some(checkpoint), Some(metadata))
        } else {
            (external, None)
        };
    if let Some(checkpoint) = checkpoint {
        if checkpoint.path != path || server.player_data_storage.save_root()? != root {
            return None;
        }
        // The caller owns the inventory/cursor and save fences. Flush the exact
        // preimage before recording a decision involving either participant.
        let before = server
            .player_data_storage
            .save_menu_preimage(
                &checkpoint.player,
                checkpoint.before_order,
                checkpoint.before_nbt,
            )
            .ok()?;
        if Image::from_nbt(checkpoint.player, &before)?.encode()? != checkpoint.before {
            return None;
        }
        transfer.edits.push(TransferEdit {
            target: Target::Player(checkpoint.player),
            before: Some(checkpoint.before),
            after: Some(checkpoint.after),
        });
    }
    transfer.edits.extend(publications);
    let publish = || {
        if external_call {
            saved_data::acknowledge_external_checkpoint();
        }
        if matches!(kind, PayloadKind::RemoveRoot(_)) {
            actor
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
        } else {
            *saved = replacement;
        }
        drop(saved);
        if let PayloadKind::ManagedMob(guard) = kind {
            guard.publish_hands();
        }
        if let Some((_, mut current, next)) = rider_state {
            *current = next;
        }
        if let Some((source, _, _, _)) = &secondary {
            source
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(prepared) = prepared {
            prepared.commit(slots);
        }
        if let (Some(player), Some(metadata)) = (player, metadata) {
            player.menu_checkpoint.store(metadata);
        }
    };
    let storage = LiveEntityStorage {
        server: &server,
        world,
        gate: &gate,
        pos,
        id,
        dimension: dimension.clone(),
    };
    if let Some(block) = block {
        let position = block.position;
        let pos = [position.0.x, position.0.y, position.0.z];
        let state = block.before.state;
        let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
            let (mut storage, edit) = LiveCellStorage::prepare(
                &server,
                checkpoint,
                dimension,
                pos,
                block.before,
                state,
                Some(block.after),
                storage,
            )?;
            if let Some(edit) = edit {
                transfer.edits.push(edit);
            }
            commit_actor_decision(&path, &transfer, &mut storage)?;
            publish();
            Some(())
        })?;
        debug_assert!(change.is_none());
    } else {
        let mut storage = MobReplacementStorage {
            primary: storage,
            secondary: secondary
                .as_ref()
                .map(|(source, pos, _, _)| LiveEntityStorage {
                    server: &server,
                    world,
                    gate: &gate,
                    pos: *pos,
                    id: source.entity_uuid,
                    dimension: dimension.clone(),
                }),
        };
        let mut storage = PublicationStorage {
            world,
            server: &server,
            edits: &transfer.edits,
            inner: &mut storage,
        };
        if matches!(
            kind,
            PayloadKind::ManagedMob(_)
                | PayloadKind::ReplaceVillager(..)
                | PayloadKind::RemoveRoot(_)
        ) {
            // The archive, when present, was planned from the same live
            // snapshot as the mob. The journal flush also persists that edit.
            match saved_data::commit_transfer(&path, &transfer, &mut storage) {
                TransferOutcome::Rejected(_) => return None,
                TransferOutcome::CommittedPending(_) => {
                    saved_data::fail_stop("mob transfer requires recovery")
                }
                TransferOutcome::Applied => {}
            }
        } else {
            commit_actor_decision(&path, &transfer, &mut storage)?;
        }
        publish();
    }
    Some(())
}

type PreparedActor<'a> = (MutexGuard<'a, NbtCompound>, Option<Prepared<'a>>);

fn prepare_actor<'a>(
    saved: &'a Mutex<NbtCompound>,
    kind: PayloadKind<'_>,
    inventory: Option<&'a PlayerInventory>,
    slots: &[Edit],
    payload: Option<&(NbtTag, NbtTag)>,
    edits: &[DataEdit],
    removed: impl FnOnce() -> bool,
) -> Option<PreparedActor<'a>> {
    let prepared = match inventory {
        Some(inventory) => Some(prepare(inventory, slots)?),
        None => None,
    };
    let saved = saved.try_lock().ok()?;
    if removed() || !actor_matches(&saved, kind, payload, edits) {
        return None;
    }
    Some((saved, prepared))
}

unsafe extern "C" fn compare_actor(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    payload: *const abi::ActorPayloadEdit,
    data: *const abi::ActorDataEdit,
    data_count: usize,
) -> bool {
    // SAFETY: forward the same borrowed ABI arguments without a block participant.
    unsafe {
        compare_actor_with_block(
            raw,
            actor,
            uuid,
            player,
            slots,
            slot_count,
            payload,
            data,
            data_count,
            std::ptr::null(),
        )
    }
}

#[allow(clippy::too_many_lines)] // Keep the three-participant compare-and-commit sequence together.
unsafe extern "C" fn compare_actor_with_block(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    payload: *const abi::ActorPayloadEdit,
    data: *const abi::ActorDataEdit,
    data_count: usize,
    block: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the caller borrows the UUID array for this call.
    let Some(uuid) = (unsafe { uuid.as_ref() }) else {
        return false;
    };
    if *uuid == [0; 16]
        || slot_count > 37
        || data_count > 32
        || player.is_null() != (slot_count == 0)
        || (slot_count != 0 && slots.is_null())
        || (data_count != 0 && data.is_null())
        || (payload.is_null() && data_count == 0 && block.is_null())
    {
        return false;
    }
    // SAFETY: handles and descriptor arrays are borrowed for this call.
    let (Some(world), Some(actor)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(actor) }
            .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>()),
    ) else {
        return false;
    };
    let actor = &actor.entity;
    if actor.entity_uuid.as_bytes() != uuid
        || actor.is_removed()
        || !std::ptr::eq(world, actor.world.load().as_ref())
    {
        return false;
    }
    let slots = if slot_count == 0 {
        &[]
    } else {
        // SAFETY: the non-null slots slice is borrowed by the caller.
        unsafe { std::slice::from_raw_parts(slots, slot_count) }
    };
    let data = if data_count == 0 {
        &[]
    } else {
        // SAFETY: the non-null data slice is borrowed by the caller.
        unsafe { std::slice::from_raw_parts(data, data_count) }
    };
    let (Some(slots), Some(edits)) = (parse_edits(slots, false), parse_data(data)) else {
        return false;
    };
    // SAFETY: the optional descriptor is borrowed for this call.
    let payload = if let Some(payload) = unsafe { payload.as_ref() } {
        let (Some(expected), Some(replacement)) = (
            payload_tag(payload.expected),
            payload_tag(payload.replacement),
        ) else {
            return false;
        };
        Some((expected, replacement))
    } else {
        None
    };
    let player = if player.is_null() {
        None
    } else {
        // SAFETY: the player handle is borrowed for this call.
        let Some(player) =
            (unsafe { crate::content::entity(player) }).and_then(EntityBase::get_player)
        else {
            return false;
        };
        if !std::ptr::eq(world, player.world().as_ref())
            || crate::interaction::has_staged_hand_use(player)
        {
            return false;
        }
        Some(player)
    };
    // SAFETY: the optional block descriptor and its NBT are borrowed.
    let block = if let Some(block) = unsafe { block.as_ref() } {
        let Some(block) = actor_block_edit(block) else {
            return false;
        };
        Some(block)
    } else {
        None
    };
    let external = saved_data::external_checkpoint();
    if external
        .as_ref()
        .is_some_and(|(_, committed)| *committed || player.is_some())
    {
        return false;
    }
    let result = if let Some(player) = player {
        let Some(server) = world.server.upgrade() else {
            return false;
        };
        server
            .player_data_storage
            .with_transfer_save(player, |save| {
                durable_actor_compare(
                    world,
                    actor,
                    PayloadKind::Actor,
                    Some(player),
                    &slots,
                    payload,
                    edits,
                    Some(save),
                    None,
                    block,
                    Vec::new(),
                )
            })
    } else {
        durable_actor_compare(
            world,
            actor,
            PayloadKind::Actor,
            None,
            &slots,
            payload,
            edits,
            None,
            external.map(|(checkpoint, _)| checkpoint),
            block,
            Vec::new(),
        )
    };
    if result.is_some() {
        if let Some(player) = player {
            for edit in slots {
                if !same(&edit.expected, &edit.replacement) {
                    player.sync_hand_slot(edit.slot, edit.replacement);
                }
            }
        }
        return true;
    }
    false
}

fn player_block_transfer(
    player: Uuid,
    before: Vec<u8>,
    after: Vec<u8>,
    cell: Option<TransferEdit>,
) -> Transfer {
    let mut edits = vec![TransferEdit {
        target: Target::Player(player),
        before: Some(before),
        after: Some(after),
    }];
    edits.extend(cell);
    Transfer {
        id: Uuid::new_v4(),
        edits,
    }
}

/// A managed menu already holds the native player inventory and save fences.
/// Settle its exact player image with the complete loaded backing cell.
pub fn compare_managed_block(
    world: &World,
    position: BlockPos,
    before: BlockCellSnapshot,
    replacement: NbtCompound,
    checkpoint: ExternalCheckpoint,
) -> Option<()> {
    let server = world.server.upgrade()?;
    let path = saved_data::world_save_path(world);
    if before.incarnation == 0
        || checkpoint.path != path
        || server.player_data_storage.save_root()? != world.level.level_folder.root_folder
    {
        return None;
    }
    let gate = world.try_entity_checkpoint()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let state = before.state;
    let pos = [position.0.x, position.0.y, position.0.z];
    let ((), change) = world.with_block_checkpoint(&gate, position, |cell| {
        let (mut storage, cell_edit) = LiveCellStorage::prepare(
            &server,
            cell,
            dimension,
            pos,
            before,
            state,
            Some(replacement),
            menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
        )?;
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
        let transfer = player_block_transfer(
            checkpoint.player,
            checkpoint.before,
            checkpoint.after,
            cell_edit,
        );
        match saved_data::commit_transfer(&path, &transfer, &mut storage) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("managed block menu requires recovery")
            }
            TransferOutcome::Applied => Some(()),
        }
    })?;
    debug_assert!(change.is_none());
    saved_data::acknowledge_external_checkpoint();
    Some(())
}

#[cfg(test)]
pub fn fixture_block_compare_transfer(
    mut image: Image,
    slots: &[abi::PlayerSlotEdit],
    cell: TransferEdit,
) -> Option<Transfer> {
    let slots = parse_edits(slots, true)?;
    let (before, after) = player_slot_images(&mut image, &slots)?;
    Some(player_block_transfer(
        image.player,
        before,
        after,
        Some(cell),
    ))
}

#[cfg(test)]
pub fn fixture_multi_cell_transfer(
    mut image: Image,
    slots: &[abi::PlayerSlotEdit],
    mut edits: Vec<TransferEdit>,
) -> Option<Transfer> {
    let slots = parse_edits(slots, true)?;
    let (before, after) = player_slot_images(&mut image, &slots)?;
    edits.push(menu_checkpoint::transfer::block::player_participant(
        image.player,
        before,
        after,
    ));
    Some(Transfer {
        id: Uuid::new_v4(),
        edits,
    })
}

fn compare_block(
    world: &World,
    player: &Player,
    block: ActorBlockEdit,
    destination: BlockStateId,
    edits: &[Edit],
    staged: &crate::interaction::TransactionAccess,
    publication: Option<TransferEdit>,
) -> Option<()> {
    tracing::debug!(slots = edits.len(), "player block compare requested");
    let server = world.server.upgrade()?;
    if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
        || player.get_entity().is_removed()
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let mut stage = "player save fence";
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            stage = "world checkpoint gate";
            let gate = world.try_entity_checkpoint()?;
            stage = "player world";
            if player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            stage = "inventory preimage";
            let prepared = prepare(player.inventory(), edits)?;
            stage = "staged hand preimage";
            if edits
                .iter()
                .any(|edit| !staged.matches(player, edit.slot, &edit.expected))
            {
                return None;
            }
            let path = saved_data::world_save_path(world);
            stage = "player checkpoint image";
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, edits, path.clone())?;
            stage = "persist player preimage";
            let persisted = server
                .player_data_storage
                .save_menu_preimage(
                    &checkpoint.player,
                    checkpoint.before_order,
                    checkpoint.before_nbt,
                )
                .ok()?;
            stage = "persisted player image";
            if Image::from_nbt(checkpoint.player, &persisted)?.encode()? != checkpoint.before {
                return None;
            }
            stage = "dimension key";
            let dimension = menu_checkpoint::dimension_key(world)?;
            let position = block.position;
            let pos = [position.0.x, position.0.y, position.0.z];
            stage = "block checkpoint";
            let ((), change) = world.with_block_checkpoint(&gate, position, |cell| {
                stage = "cell preimage";
                let (mut storage, cell_edit) = LiveCellStorage::prepare(
                    &server,
                    cell,
                    dimension,
                    pos,
                    block.before,
                    destination,
                    Some(block.after),
                    menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
                )?;
                let mut transfer = player_block_transfer(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                    cell_edit,
                );
                stage = "durable transfer";
                transfer.edits.extend(publication);
                match commit_with_publications(&path, &transfer, world, &server, &mut storage) {
                    TransferOutcome::Rejected(error) => {
                        tracing::debug!(?error, "player block transfer rejected");
                        return None;
                    }
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("player block compare requires recovery")
                    }
                    TransferOutcome::Applied => {}
                }
                player.menu_checkpoint.store(metadata);
                prepared.commit(edits);
                for edit in edits {
                    if !same(&edit.expected, &edit.replacement) {
                        staged.mirror(edit.slot, &edit.replacement);
                    }
                }
                Some(())
            })?;
            Some(change)
        });
    let Some(change) = result else {
        tracing::debug!(stage, "player block compare rejected");
        return None;
    };
    if let Some(change) = change {
        change.publish(world);
    }
    tracing::debug!("player block compare applied");
    Some(())
}

fn hand_block_edit(slot: usize, expected: Str, replacement: Str) -> Option<Edit> {
    let expected = parse_stack(expected)?;
    let replacement = parse_stack(replacement)?;
    if same(&expected, &replacement)
        || (!replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size())
    {
        return None;
    }
    Some(Edit {
        slot,
        expected,
        replacement,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn compare_callback_hand(
    world: &World,
    player: &Player,
    slot: usize,
    expected: Str,
    replacement: Str,
    cell: &abi::ContentEntityEdit,
    destination: Option<BlockStateId>,
    staged: &crate::interaction::TransactionAccess,
) -> bool {
    let Some(edit) = hand_block_edit(slot, expected, replacement) else {
        return false;
    };
    let Some(block) = actor_block_edit(cell) else {
        return false;
    };
    let destination = destination.unwrap_or(block.before.state);
    if (block.before.state == destination && block.before.entity.as_ref() == Some(&block.after))
        || compare_block(
            world,
            player,
            block,
            destination,
            std::slice::from_ref(&edit),
            staged,
            None,
        )
        .is_none()
    {
        return false;
    }
    player.sync_hand_slot(edit.slot, edit.replacement);
    true
}

fn hand_entity_edits(
    slot: usize,
    expected: Str,
    replacement: Str,
    payload: &abi::ActorPayloadEdit,
) -> Option<(Edit, (NbtTag, NbtTag))> {
    let edit = hand_block_edit(slot, expected, replacement)?;
    let before = payload_tag(payload.expected)?;
    let after = payload_tag(payload.replacement)?;
    (before != after).then_some((edit, (before, after)))
}

/// Use the initiating hand's currency to plan any shortfall against the
/// exact saved player inventory. Each debit preserves stack components.
fn extend_hand_debit(image: &Image, hand: Edit, mut additional: u32) -> Option<Vec<Edit>> {
    if additional != 0 && (hand.expected.is_empty() || !hand.replacement.is_empty()) {
        return None;
    }
    let slot = hand.slot;
    let item = hand.expected.item;
    let mut edits = vec![hand];
    for index in
        (0..PlayerInventory::MAIN_SIZE).chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
    {
        if additional == 0 {
            break;
        }
        let stack = image.slots.get(index)?;
        if index == slot || stack.item != item || stack.is_empty() {
            continue;
        }
        let amount = u8::try_from(additional.min(u32::from(stack.item_count))).ok()?;
        additional -= u32::from(amount);
        edits.push(Edit {
            slot: index,
            expected: stack.clone(),
            replacement: stack.copy_with_count(stack.item_count - amount),
        });
    }
    (additional == 0).then_some(edits)
}

/// Plan the return against the inventory after the hand debit, then turn the
/// result back into exact comparisons against the original live inventory.
fn mob_hand_edits(
    world: &World,
    player: &Player,
    mut image: Image,
    hand: Edit,
    credit: &ItemStack,
) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
    let slot = image.slots.get_mut(hand.slot)?;
    if !same(slot, &hand.expected) {
        return None;
    }
    *slot = hand.replacement.clone();
    let (mut edits, publications) = if credit.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        plan_give(world, player, &image, credit, true)?
    };
    if let Some(edit) = edits.iter_mut().find(|edit| edit.slot == hand.slot) {
        edit.expected = hand.expected;
    } else {
        edits.push(hand);
    }
    Some((edits, publications))
}

#[allow(clippy::too_many_arguments)]
pub fn compare_mob_hand(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    expected: Str,
    replacement: Str,
    credit: Str,
    payload: &abi::ActorPayloadEdit,
    additional_debit: u32,
    archive: Option<TransferEdit>,
    staged: crate::interaction::TransactionHand,
    equipment: Option<&abi::MobHandEquipmentEdit>,
) -> bool {
    let (
        Some(kind),
        Some(living),
        Some(expected),
        Some(replacement),
        Some(credit),
        Some(before),
        Some(after),
        Some(server),
    ) = (
        crate::mobs::registered_kind(target),
        target.get_living_entity(),
        parse_stack(expected),
        parse_stack(replacement),
        parse_stack(credit),
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        world.server.upgrade(),
    )
    else {
        return false;
    };
    let equipment = match equipment.map(managed_mob::HandEdit::parse) {
        Some(Some(edit)) if target.get_mob().is_some() => Some(edit),
        Some(_) => return false,
        None => None,
    };
    if (before == after
        && !equipment
            .as_ref()
            .is_some_and(managed_mob::HandEdit::changes_stack))
        || (additional_debit != 0 && !credit.is_empty())
        || replacement.item_count > replacement.get_max_stack_size()
        || credit.item_count > credit.get_max_stack_size()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let actor = target.get_entity();
    let guard =
        managed_mob::Admission::new(kind, living, actor.pos.load()).with_hand(equipment.as_ref());
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
                || !staged.matches(player, staged.slot, &expected)
            {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let hand = Edit {
                slot: staged.slot,
                expected,
                replacement,
            };
            let (edits, mut publications) = if additional_debit == 0 {
                mob_hand_edits(world, player, image, hand, &credit)?
            } else {
                (
                    extend_hand_debit(&image, hand, additional_debit)?,
                    Vec::new(),
                )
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
            for edit in &edits {
                staged.mirror(edit.slot, &edit.replacement);
            }
            Some(edits)
        });
    sync_give(player, result)
}

#[allow(clippy::too_many_arguments)]
pub fn compare_callback_entity(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    slot: usize,
    expected: Str,
    replacement: Str,
    payload: &abi::ActorPayloadEdit,
    staged: crate::interaction::TransactionHand,
) -> bool {
    let kind = if crate::mobs::registered_kind(target).is_some() {
        PayloadKind::Mob
    } else if target.cast_any().is::<InteractionEntity>()
        && crate::native_entity::use_callback(target).is_some()
    {
        PayloadKind::Actor
    } else {
        return false;
    };
    let (Some((edit, payload)), Some(server)) = (
        hand_entity_edits(slot, expected, replacement, payload),
        world.server.upgrade(),
    ) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some() {
        return false;
    }
    let actor = target.get_entity();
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
                Some(payload),
                Vec::new(),
                Some(save),
                None,
                None,
                Vec::new(),
            )?;
            staged.mirror(edit.slot, &edit.replacement);
            Some(())
        });
    if result.is_none() {
        return false;
    }
    player.sync_hand_slot(edit.slot, edit.replacement);
    true
}

fn capture_slot(slots: &[ItemStack], selected: usize) -> Option<usize> {
    let main = slots.get(..PlayerInventory::MAIN_SIZE)?;
    if main.get(selected)?.is_empty() {
        Some(selected)
    } else {
        main.iter().position(ItemStack::is_empty)
    }
}

pub fn capture_transfer(
    record: &NbtCompound,
    dimension: &str,
    player: TransferEdit,
) -> Option<Transfer> {
    let id = record.get_uuid("UUID")?;
    let mut transfer =
        crate::entities::death_drop_transfer(id, entity::encode(dimension, id, record)?, &[])?;
    transfer.edits.push(player);
    Some(transfer)
}

pub fn capture_callback_mob(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    staged: Option<crate::interaction::TransactionHand>,
    encode: impl FnOnce(&[u8]) -> Option<ItemStack>,
) -> bool {
    let actor = target.get_entity();
    let Some(living) = target.get_living_entity() else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if server.player_data_storage.save_root()
        != Some(world.level.level_folder.root_folder.as_path())
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let selected = usize::from(image.selected);
            let selected_stack = image.slots.get(selected)?;
            if staged.is_some_and(|hand| !hand.matches(player, selected, selected_stack)) {
                return None;
            }
            let slot = capture_slot(&image.slots, selected)?;
            let mutation = actor.try_checkpoint_mutation()?;
            if !living.is_alive()
                || actor.removed.load(std::sync::atomic::Ordering::Acquire)
                || actor.get_vehicle().is_some()
                || actor.has_passengers()
                || actor.pose.load() == pumpkin_data::entity::EntityPose::Sleeping
                || !std::ptr::eq(world, actor.world.load().as_ref())
            {
                return None;
            }
            let (mut storage, record) = entity::checkpoint_root(&server, world, &gate, actor)?;
            // The planner receives the same root record as the journal, minus an empty passenger list.
            let mut snapshot = record.clone();
            snapshot.child_tags.remove("Passengers");
            let bytes = pumpkin_nbt::Nbt::from(snapshot).write_canonical();
            if bytes.len() > abi::MAX_STACK_BYTES {
                return None;
            }
            let replacement = encode(&bytes).filter(|stack| stack.item_count == 1)?;
            let edit = Edit {
                slot,
                expected: ItemStack::EMPTY.clone(),
                replacement,
            };
            let edits = std::slice::from_ref(&edit);
            let prepared = prepare(player.inventory(), edits)?;
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, edits, path.clone())?;
            let before = server
                .player_data_storage
                .save_menu_preimage(
                    &checkpoint.player,
                    checkpoint.before_order,
                    checkpoint.before_nbt,
                )
                .ok()?;
            if Image::from_nbt(checkpoint.player, &before)?.encode()? != checkpoint.before {
                return None;
            }
            let transfer = capture_transfer(
                &record,
                &storage.dimension,
                menu_checkpoint::transfer::block::player_participant(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                ),
            )?;
            commit_actor_decision(&path, &transfer, &mut storage)?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(edits);
            if let Some(hand) = staged {
                hand.mirror(edit.slot, &edit.replacement);
            }
            actor
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
            drop(mutation);
            Some(edit)
        });
    if let Some(edit) = result {
        actor.remove();
        player.sync_hand_slot(edit.slot, edit.replacement);
        true
    } else {
        false
    }
}

#[cfg(test)]
pub fn fixture_managed_mob_transfer(
    before: &Image,
    after: &Image,
    record: &NbtCompound,
    payload: &abi::ManagedMobStateEdit,
    kind: &str,
) -> Option<Transfer> {
    let saved = record.get_compound("data")?;
    let payload = (
        payload_tag(payload.expected)?,
        payload_tag(payload.replacement)?,
    );
    if !actor_matches_payload(saved, ("mob", "state"), Some(kind), Some(&payload), &[]) {
        return None;
    }
    let mut replacement = saved.clone();
    commit_actor(
        &mut replacement,
        PayloadKind::Mob,
        Some(payload),
        Vec::new(),
    );
    let after_record = actor_record_after(record, saved, &replacement)?;
    Some(Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            actor_entity_edit("world", record, &after_record)?,
            TransferEdit {
                target: Target::Player(before.player),
                before: Some(before.encode()?),
                after: Some(after.encode()?),
            },
        ],
    })
}

#[cfg(test)]
pub fn fixture_hand_entity_transfer(
    mut image: Image,
    slot: usize,
    expected: Str,
    replacement: Str,
    payload: &abi::ActorPayloadEdit,
    record: &NbtCompound,
    mob: bool,
) -> Option<Transfer> {
    let kind = if mob {
        PayloadKind::Mob
    } else {
        PayloadKind::Actor
    };
    let (edit, payload) = hand_entity_edits(slot, expected, replacement, payload)?;
    let saved = record.get_compound("data")?;
    if !actor_matches(saved, kind, Some(&payload), &[]) {
        return None;
    }
    let mut replacement = saved.clone();
    commit_actor(&mut replacement, kind, Some(payload), Vec::new());
    let after_record = actor_record_after(record, saved, &replacement)?;
    let actor = record.get_uuid("UUID")?;
    let (before, after) = player_slot_images(&mut image, &[edit])?;
    Some(Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Entity(actor),
                before: Some(entity::encode("world", actor, record)?),
                after: Some(entity::encode("world", actor, &after_record)?),
            },
            TransferEdit {
                target: Target::Player(image.player),
                before: Some(before),
                after: Some(after),
            },
        ],
    })
}

#[cfg(test)]
pub fn fixture_hand_block_transfer(
    mut image: Image,
    slot: usize,
    expected: Str,
    replacement: Str,
    cell: TransferEdit,
) -> Option<Transfer> {
    let edit = hand_block_edit(slot, expected, replacement)?;
    let (before, after) = player_slot_images(&mut image, &[edit])?;
    Some(player_block_transfer(
        image.player,
        before,
        after,
        Some(cell),
    ))
}

unsafe extern "C" fn compare(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
) -> bool {
    compare_impl(raw, player, slots, count, entity, false, None)
}

unsafe extern "C" fn compare_block_drop(
    raw: WorldRef,
    player: EntityRef,
    slot: *const abi::PlayerSlotEdit,
    entity: *const abi::ContentEntityEdit,
    drop: Str,
) -> bool {
    if entity.is_null() {
        return false;
    }
    compare_impl(raw, player, slot, 1, entity, false, Some(drop))
}

unsafe extern "C" fn compare_equipped(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
) -> bool {
    compare_impl(raw, player, slots, count, entity, true, None)
}

unsafe extern "C" fn compare_plain_archive(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if !(1..=37).contains(&count) || slots.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the archive descriptor and bounded slots for this call.
    let Some(archive) = (unsafe { archive.as_ref() }) else {
        return false;
    };
    // SAFETY: the caller borrows count entries for this call.
    let slots_slice = unsafe { std::slice::from_raw_parts(slots, count) };
    if slots_slice
        .iter()
        .any(|edit| (36..=39).contains(&edit.slot))
    {
        return false;
    }
    let edit = abi::ArchiveItemEdit {
        key: archive.key,
        expected_present: archive.expected_present,
        expected: archive.expected,
        replacement: archive.replacement,
        slots,
        slot_count: count,
        selected: -1,
        selected_after: -1,
        cursor: std::ptr::null(),
        item: std::ptr::null(),
    };
    compare_archive_impl(raw, player, &raw const edit, None, false)
}

pub unsafe extern "C" fn compare_multi_cells(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::ContentEntityEdit,
    cell_count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if !(1..=41).contains(&slot_count)
        || slots.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count)
        || cells.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: handles and bounded descriptor arrays are borrowed for this call.
    let (Some(world), Some(player), Some(edits), Some(cells)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(player).and_then(EntityBase::get_player),
            parse_edits(std::slice::from_raw_parts(slots, slot_count), true),
            std::slice::from_raw_parts(cells, cell_count)
                .iter()
                .map(menu_checkpoint::transfer::block::decode_participant)
                .collect::<Option<Vec<_>>>(),
        )
    }) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    // SAFETY: a non-null archive descriptor is borrowed for this call.
    settle_player_cells(
        world,
        player,
        edits,
        PlayerCellPlan::Existing(cells),
        unsafe { archive.as_ref() },
    )
}

pub fn place_hotbar_from_click(
    player: &Arc<Player>,
    hands: crate::interaction::ItemHands,
    hand_slot: usize,
    hit: &pumpkin_protocol::java::server::play::SUseItemOn,
    face: pumpkin_data::BlockDirection,
    placement: &abi::HotbarPlacementEdit,
) -> bool {
    let slot = placement.source_slot as usize;
    if slot == hand_slot
        || !PlayerInventory::is_valid_hotbar_index(slot)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let (Some(source), Some(hand_expected), Some(hand_replacement)) = (
        parse_stack(placement.source_expected),
        parse_stack(placement.hand_expected),
        parse_stack(placement.hand_replacement),
    ) else {
        return false;
    };
    if source.is_empty()
        || hand_expected.is_empty()
        || (!hand_replacement.is_empty()
            && hand_replacement.item_count > hand_replacement.get_max_stack_size())
        || !same(&player.inventory().get_slot(slot), &source)
        || !hands.matches(player, hand_slot, &hand_expected)
    {
        return false;
    }
    let mut source_replacement = source.clone();
    if !player.is_creative() {
        source_replacement.decrement(1);
    }
    let mut edits = Some(vec![
        Edit {
            slot,
            expected: source.clone(),
            replacement: source_replacement,
        },
        Edit {
            slot: hand_slot,
            expected: hand_expected,
            replacement: hand_replacement,
        },
    ]);
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    server
        .block_registry
        .place_player_block_journaled(player, &source, hit, face, &mut |cells| {
            let Some(edits) = edits.take() else {
                return false;
            };
            let plan = cells
                .iter()
                .map(
                    |cell| pumpkin_core::block::registry::JournaledPlacementCell {
                        position: cell.position,
                        before: cell.before,
                        after: cell.after,
                        entity: cell.entity.clone(),
                    },
                )
                .collect();
            settle_player_cells_with_access(
                &world,
                player,
                edits,
                PlayerCellPlan::Placement(plan),
                None,
                &crate::interaction::TransactionAccess::Item(hands),
            )
        })
        .is_some()
}

enum PlayerCellPlan {
    Existing(Vec<menu_checkpoint::transfer::block::ContentEntitySettlement>),
    Placement(Vec<pumpkin_core::block::registry::JournaledPlacementCell>),
    Replacement(Vec<menu_checkpoint::transfer::block::CellSettlement>),
    Output(
        Vec<menu_checkpoint::transfer::block::CellSettlement>,
        Vec<TransferEdit>,
    ),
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
    if optional_output {
        if let Some(hands) = crate::interaction::transaction_ordinary_item_hands(player) {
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
    if !archive.is_null()
        || cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count)
    {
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
    if !std::ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || cells.iter().any(|cell| {
            let position = crate::content::block_pos(cell.position);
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
            decode_player_removal,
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
    decode: fn(&[abi::OutputCellEdit]) -> Option<PlayerCellPlan>,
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

fn settle_player_cells(
    world: &World,
    player: &Player,
    edits: Vec<Edit>,
    plan: PlayerCellPlan,
    archive: Option<&abi::OutputArchiveEdit>,
) -> bool {
    let Ok(staged) = crate::interaction::transaction_hand(player) else {
        return false;
    };
    settle_player_cells_with_access(world, player, edits, plan, archive, &staged)
}

fn settle_player_cells_with_access(
    world: &World,
    player: &Player,
    edits: Vec<Edit>,
    plan: PlayerCellPlan,
    archive: Option<&abi::OutputArchiveEdit>,
    staged: &crate::interaction::TransactionAccess,
) -> bool {
    use menu_checkpoint::transfer::block::{
        settle_content_entities_with_player, settle_placement_with_player,
        settle_replacements_with_player,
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
                    world, &cells, archive, player, checkpoint, publish,
                ),
                PlayerCellPlan::Replacement(cells) => settle_replacements_with_player(
                    world,
                    &cells,
                    archive.into_iter().collect(),
                    player,
                    checkpoint,
                    publish,
                ),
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

unsafe extern "C" fn compare_item_use(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
) -> bool {
    if !(1..=37).contains(&count) || slots.is_null() {
        return false;
    }
    // SAFETY: these handles and the bounded array are borrowed for this call.
    let (Some(world), Some(player), Some(edits)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(player).and_then(EntityBase::get_player),
            parse_edits(std::slice::from_raw_parts(slots, count), false),
        )
    }) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    if !changes_staged_hand(&edits, |slot| hands.contains(slot)) {
        return false;
    }
    let staged = crate::interaction::TransactionAccess::Item(hands);
    if !commit_live_slots(player, &edits, &staged) {
        return false;
    }
    sync_slot_edits(player, edits);
    true
}

fn commit_live_slots(
    player: &Player,
    edits: &[Edit],
    staged: &crate::interaction::TransactionAccess,
) -> bool {
    let Some(prepared) = prepare(player.inventory(), edits) else {
        return false;
    };
    if edits
        .iter()
        .any(|edit| !staged.matches(player, edit.slot, &edit.expected))
    {
        return false;
    }
    prepared.commit(edits);
    for edit in edits {
        if !same(&edit.expected, &edit.replacement) {
            staged.mirror(edit.slot, &edit.replacement);
        }
    }
    true
}

fn sync_slot_edits(player: &Player, edits: Vec<Edit>) {
    for edit in edits {
        if !same(&edit.expected, &edit.replacement) {
            player.sync_hand_slot(edit.slot, edit.replacement);
        }
    }
}

fn compare_impl(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
    armor: bool,
    drop: Option<Str>,
) -> bool {
    if !(1..=if armor { 41 } else { 37 }).contains(&count) || slots.is_null() {
        return false;
    }
    // SAFETY: handles and array are borrowed by the caller for this call.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    let Ok(staged) = crate::interaction::transaction_hand(player) else {
        return false;
    };
    // SAFETY: the caller borrows count entries for this call.
    let Some(edits) = parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, armor)
    else {
        return false;
    };
    // SAFETY: a non-null optional participant is borrowed for this call.
    if let Some(entity) = unsafe { entity.as_ref() } {
        let Some(block) = actor_block_edit(entity) else {
            return false;
        };
        let publication = if let Some(drop) = drop {
            let Some(publication) =
                parse_stack(drop).and_then(|stack| player_drop(world, player, stack))
            else {
                return false;
            };
            if block.before.entity.as_ref() == Some(&block.after)
                || edits
                    .iter()
                    .all(|edit| same(&edit.expected, &edit.replacement))
            {
                return false;
            }
            Some(publication)
        } else {
            None
        };
        let state = block.before.state;
        if compare_block(world, player, block, state, &edits, &staged, publication).is_none() {
            return false;
        }
    } else if !commit_live_slots(player, &edits, &staged) {
        return false;
    }
    sync_slot_edits(player, edits);
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;
    use pumpkin_nbt::Nbt;
    use std::sync::{Arc, Mutex};

    fn stack(count: u8) -> ItemStack {
        ItemStack::new(count, &Item::DIAMOND)
    }

    #[test]
    fn capture_uses_selected_then_first_empty_main_slot() {
        let occupied = ItemStack::new(64, &pumpkin_data::item::Item::STONE);
        let mut slots = vec![occupied; 41];
        assert_eq!(capture_slot(&slots, 7), None);
        slots[40] = ItemStack::EMPTY.clone();
        assert_eq!(capture_slot(&slots, 7), None);
        slots[2] = ItemStack::EMPTY.clone();
        assert_eq!(capture_slot(&slots, 7), Some(2));
        slots[7] = ItemStack::EMPTY.clone();
        assert_eq!(capture_slot(&slots, 7), Some(7));
    }

    #[test]
    fn actor_pair_accepts_last_durability_and_unbreaking_outcomes() {
        let mut pickaxe = ItemStack::new(1, &Item::DIAMOND_PICKAXE);
        let fresh = Nbt::from(pickaxe.to_nbt().unwrap()).write_canonical();
        pickaxe.set_damage(pickaxe.get_max_damage().unwrap() - 1);
        let worn = Nbt::from(pickaxe.to_nbt().unwrap()).write_canonical();
        let empty = Str::new(&[]);

        assert!(staged_spawn_edit(0, Str::new(&fresh), empty, false, true).is_none());
        assert!(staged_spawn_edit(0, Str::new(&worn), empty, true, true).is_none());
        assert!(staged_spawn_edit(0, Str::new(&worn), empty, false, false).is_none());
        let edit = staged_spawn_edit(0, Str::new(&worn), empty, false, true).unwrap();
        assert!(edit.replacement.is_empty());
        assert!(staged_spawn_edit(0, Str::new(&worn), Str::new(&worn), false, true).is_some());
    }

    #[test]
    fn finite_pickup_delay_requires_opt_in_and_infinite_is_never_allowed() {
        let id = Uuid::new_v4();
        let before = stack(5);
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".to_owned());
        record.put_compound("Item", before.to_nbt().unwrap());
        for (delay, opt_in, accepted) in [
            (0, false, true),
            (40, false, false),
            (40, true, true),
            (300, true, true),
            (i16::MAX, false, false),
            (i16::MAX, true, false),
        ] {
            record.put_short("PickupDelay", delay);
            let result = debit_record(&record, id, &before, &stack(2), opt_in);
            assert_eq!(result.is_ok(), accepted);
            if let Ok(Some(after)) = result {
                assert_eq!(after.get_numeric_short("PickupDelay"), Some(delay));
                assert_eq!(after.get_compound("Item"), stack(2).to_nbt().as_ref());
            }
        }
    }

    #[test]
    fn dropped_debit_preserves_identity_and_other_record_fields() {
        let id = Uuid::new_v4();
        let before = stack(5);
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".to_owned());
        record.put_int("Age", 37);
        record.put_short("PickupDelay", 0);
        record.put_compound("Item", before.to_nbt().unwrap());
        let after = debit_record(&record, id, &before, &stack(2), false)
            .unwrap()
            .unwrap();
        assert_eq!(after.get_uuid("UUID"), Some(id));
        assert_eq!(after.get_int("Age"), Some(37));
        assert_eq!(after.get_compound("Item"), stack(2).to_nbt().as_ref());
        assert!(
            debit_record(&record, id, &before, ItemStack::EMPTY, false)
                .unwrap()
                .is_none()
        );
        assert!(debit_record(&record, id, &stack(4), &stack(2), false).is_err());
        assert!(debit_record(&record, id, &before, &stack(6), false).is_err());
        assert!(
            debit_record(
                &record,
                id,
                &before,
                &ItemStack::new(2, &Item::STONE),
                false
            )
            .is_err()
        );
    }

    fn actor_data() -> NbtCompound {
        let mut namespace = NbtCompound::new();
        namespace.put("native_actor", NbtTag::from("test"));
        namespace.put("native_actor_data", NbtTag::ByteArray(Box::new([1])));
        let mut actor = NbtCompound::new();
        actor.put_compound("moddedmc", namespace);
        actor
    }

    fn page(count: i32) -> NbtTag {
        let mut nbt = NbtCompound::new();
        nbt.put("count", NbtTag::Int(count));
        NbtTag::Compound(nbt)
    }

    #[test]
    fn actor_record_replaces_only_exact_custom_data() {
        let current = actor_data();
        let mut replacement = current.clone();
        replacement.put("test:hold/0", page(7));
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", Uuid::new_v4());
        record.put_int("Unrelated", 42);
        record.put_compound("data", current.clone());
        let mut rider = NbtCompound::new();
        rider.put_uuid("UUID", Uuid::new_v4());
        rider.put_string("id", "minecraft:pig".into());
        record.put_list("Passengers", vec![NbtTag::Compound(rider)]);
        let after = actor_record_after(&record, &current, &replacement).unwrap();
        assert_eq!(after.get_compound("data"), Some(&replacement));
        assert_eq!(after.get_int("Unrelated"), Some(42));
        assert_eq!(after.get("Passengers"), record.get("Passengers"));
        assert!(actor_record_after(&record, &replacement, &current).is_none());
        assert_eq!(record.get_compound("data"), Some(&current));
    }

    #[test]
    fn managed_mob_state_rejects_stale_payload_and_kind() {
        let mut namespace = NbtCompound::new();
        namespace.put_string("mob", "fixture:recruit".into());
        namespace.put("state", NbtTag::ByteArray(Box::new([1, 2, 3])));
        let mut saved = NbtCompound::new();
        saved.put_compound("moddedmc", namespace);
        let original = saved.clone();
        let payload = (
            NbtTag::ByteArray(Box::new([1, 2, 3])),
            NbtTag::ByteArray(Box::new([4, 5])),
        );
        let matches = |saved: &NbtCompound, kind| {
            actor_matches_payload(saved, ("mob", "state"), Some(kind), Some(&payload), &[])
        };
        assert!(!matches(&saved, "fixture:other"));
        assert_eq!(saved, original);
        assert!(matches(&saved, "fixture:recruit"));
        commit_actor(
            &mut saved,
            PayloadKind::Mob,
            Some(payload.clone()),
            Vec::new(),
        );
        assert!(!matches(&saved, "fixture:recruit"));
        assert_eq!(
            saved.get_compound("moddedmc").unwrap().get("state"),
            Some(&payload.1)
        );
    }

    #[test]
    fn actor_cas_all_preimages_or_no_changes() {
        let mut actor = actor_data();
        actor.put("test:hold/0", page(5));
        actor.put("test:hold/1", page(7));
        let initial = actor.clone();
        let payload = || {
            Some((
                NbtTag::ByteArray(Box::new([1])),
                NbtTag::ByteArray(Box::new([2])),
            ))
        };
        let edits = |second| {
            vec![
                DataEdit {
                    key: "test:hold/0".into(),
                    expected: Some(page(5)),
                    replacement: Some(page(4)),
                },
                DataEdit {
                    key: "test:hold/1".into(),
                    expected: Some(page(second)),
                    replacement: None,
                },
            ]
        };
        assert!(!actor_matches(
            &actor,
            PayloadKind::Actor,
            payload().as_ref(),
            &edits(6)
        ));
        assert_eq!(actor, initial);
        assert!(actor_matches(
            &actor,
            PayloadKind::Actor,
            payload().as_ref(),
            &edits(7)
        ));
        commit_actor(&mut actor, PayloadKind::Actor, payload(), edits(7));
        assert_eq!(actor.get("test:hold/0"), Some(&page(4)));
        assert!(actor.get("test:hold/1").is_none());
        let committed = actor.clone();
        assert!(!actor_matches(
            &actor,
            PayloadKind::Actor,
            payload().as_ref(),
            &edits(7)
        ));
        assert_eq!(actor, committed);
    }

    #[test]
    fn actor_cas_rejects_reserved_duplicate_and_malformed_keys() {
        let edit = |key: &'static str| abi::ActorDataEdit {
            key: Str::from(key),
            expected: Str::EMPTY,
            replacement: Str::EMPTY,
        };
        assert!(parse_data(&[edit("test:hold/0"), edit("test:hold/0")]).is_none());
        assert!(parse_data(&[edit("moddedmc:native_actor")]).is_none());
        assert!(parse_data(&[edit("moddedmc")]).is_none());
        assert!(parse_data(&[edit("test:")]).is_none());
        assert!(parse_data(&[edit("test:hold/0"), edit("test:hold/1")]).is_some());
        let actor = NbtCompound::new();
        assert!(!actor_matches(&actor, PayloadKind::Actor, None, &[]));
    }

    #[test]
    fn block_actor_player_commit_rejects_any_stale_participant() {
        use pumpkin_core::block::entities::{BlockEntity, content::ContentBlockEntity};
        use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

        let block = ContentBlockEntity::new("test:dock", BlockPos(Vector3::new(1, 2, 3)));
        let mut before = NbtCompound::new();
        block.write_internal(&mut before);
        let mut after = before.clone();
        after.put_int("Paid", 1);
        let actor = Mutex::new(actor_data());
        let inv = inventory();
        inv.main_inventory.write().unwrap()[0] = stack(5);
        let payload = (
            NbtTag::ByteArray(Box::new([1])),
            NbtTag::ByteArray(Box::new([2])),
        );
        let mut slots = [Edit {
            slot: 0,
            expected: stack(4),
            replacement: stack(3),
        }];
        let attempt = |expected_block: &NbtCompound, slots: &[Edit], payload: &(NbtTag, NbtTag)| {
            block.compare_data_with(expected_block, &after, || {
                prepare_actor(
                    &actor,
                    PayloadKind::Actor,
                    Some(&inv),
                    slots,
                    Some(payload),
                    &[],
                    || false,
                )
            })
        };
        assert!(attempt(&before, &slots, &payload).is_none());
        slots[0].expected = stack(5);
        assert!(attempt(&after, &slots, &payload).is_none());
        let stale = (NbtTag::ByteArray(Box::new([9])), payload.1.clone());
        assert!(attempt(&before, &slots, &stale).is_none());
        assert!(block.data_matches(&before));
        assert_eq!(*actor.lock().unwrap(), actor_data());
        assert!(same(&inv.main_inventory.read().unwrap()[0], &stack(5)));
        let (_, (mut saved, prepared)) = attempt(&before, &slots, &payload).unwrap();
        assert!(actor.try_lock().is_err());
        assert!(inv.main_inventory.try_read().is_err());
        commit_actor(&mut saved, PayloadKind::Actor, Some(payload), vec![]);
        prepared.unwrap().commit(&slots);
        drop(saved);
        assert!(block.data_matches(&after));
        assert_eq!(
            actor
                .lock()
                .unwrap()
                .get_compound("moddedmc")
                .unwrap()
                .get("native_actor_data"),
            Some(&NbtTag::ByteArray(Box::new([2])))
        );
        assert!(same(&inv.main_inventory.read().unwrap()[0], &stack(3)));
    }

    fn saved(stack: &ItemStack) -> Vec<u8> {
        stack
            .to_nbt()
            .map_or_else(Vec::new, |nbt| Nbt::from(nbt).write_canonical().to_vec())
    }

    #[test]
    fn native_cursor_credit_checks_components_and_stack_limits() {
        let mut named = ItemStack::new(4, &Item::DIAMOND);
        named.set_custom_data("fixture", "id", NbtTag::Int(7));
        let full = native_cursor_credit(&named.copy_with_count(60), &named);
        assert!(full.is_some_and(|stack| same(&stack, &named.copy_with_count(64))));
        assert!(native_cursor_credit(&named.copy_with_count(61), &named).is_none());
        assert!(native_cursor_credit(&ItemStack::new(2, &Item::DIAMOND), &named).is_none());
        let empty = native_cursor_credit(ItemStack::EMPTY, &named);
        assert!(empty.is_some_and(|stack| same(&stack, &named)));
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn same_compares_enchantment_maps_without_order() {
        use pumpkin_data::Enchantment;
        use std::borrow::Cow;

        for stored in [false, true] {
            let make_stack = |levels: Vec<_>| {
                if stored {
                    let mut stack = ItemStack::new(1, &Item::ENCHANTED_BOOK);
                    stack.set_data_component(StoredEnchantmentsImpl {
                        enchantment: Cow::Owned(levels),
                    });
                    stack
                } else {
                    let mut stack = ItemStack::new(1, &Item::DIAMOND_PICKAXE);
                    stack.set_data_component(EnchantmentsImpl {
                        enchantment: Cow::Owned(levels),
                    });
                    stack
                }
            };
            let efficiency = &Enchantment::EFFICIENCY;
            let silk_touch = &Enchantment::SILK_TOUCH;
            let a = make_stack(vec![(efficiency, 4), (silk_touch, 1)]);
            let b = make_stack(vec![(silk_touch, 1), (efficiency, 4)]);
            let changed = make_stack(vec![(silk_touch, 1), (efficiency, 3)]);
            let missing = make_stack(vec![(efficiency, 4)]);
            assert!(!a.are_equal(&b));
            assert!(same(&a, &b));
            assert!(same(&b, &a));
            assert!(!same(&a, &changed));
            assert!(!same(&a, &missing));
            assert!(!same(&a, &b.copy_with_count(2)));

            let parsed = parse_stack(Str::new(&saved(&a))).unwrap();
            assert!(same(&a, &parsed));
            assert!(same(&b, &parsed));
            let mut marked_a = a;
            let mut marked_b = b;
            marked_a.set_custom_data("test", "marker", NbtTag::Int(1));
            marked_b.set_custom_data("test", "marker", NbtTag::Int(2));
            assert!(!same(&marked_a, &marked_b));
        }
    }

    fn inventory() -> PlayerInventory {
        PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::new(pumpkin_inventory::build_equipment_slots()),
        )
    }

    #[test]
    fn atomic_give_does_not_commit_a_partial_insert() {
        let inv = inventory();
        let mut main = inv.main_inventory.write().unwrap();
        main.fill(ItemStack::new(64, &Item::STONE));
        main[0] = stack(63);
        drop(main);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, stack(63));
        assert!(give_inventory(&inv, &stack(3)).is_none());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 63);
        assert_eq!(inv.off_hand_item().item_count, 63);
        assert!(give_inventory(&inv, &stack(2)).is_some());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 64);
        assert_eq!(inv.off_hand_item().item_count, 64);
        assert!(give_inventory(&inv, &stack(1)).is_none());
    }

    #[test]
    fn atomic_give_uses_native_limits_and_occupied_slot_priority() {
        let inv = inventory();
        let pearl = |count| ItemStack::new(count, &Item::ENDER_PEARL);
        inv.main_inventory.write().unwrap()[0] = pearl(15);
        inv.main_inventory.write().unwrap()[5] = pearl(15);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, pearl(15));
        inv.set_selected_slot(5);
        assert_eq!(give_inventory(&inv, &pearl(1)).unwrap()[0].0, 5);
        assert_eq!(give_inventory(&inv, &pearl(1)).unwrap()[0].0, 40);
        let changed = give_inventory(&inv, &pearl(18)).unwrap();
        assert_eq!(changed.len(), 3);
        let main = inv.main_inventory.read().unwrap();
        assert_eq!(main[0].item_count, 16);
        assert_eq!(main[5].item_count, 16);
        assert_eq!(main[1].item_count, 16);
        assert_eq!(main[2].item_count, 1);
        assert_eq!(inv.off_hand_item().item_count, 16);
        drop(main);
        let busy = inv.main_inventory.write().unwrap();
        assert!(give_inventory(&inv, &pearl(1)).is_none());
        drop(busy);
        assert!(give_inventory(&inv, ItemStack::EMPTY).is_none());
    }

    #[test]
    fn atomic_give_preserves_components_and_does_not_fill_empty_offhand() {
        use pumpkin_data::data_component_impl::CustomDataImpl;
        use pumpkin_nbt::compound::NbtCompound;

        let marked = |count, marker| {
            let mut item = stack(count);
            let mut data = NbtCompound::new();
            data.put_int("Marker", marker);
            item.set_data_component(CustomDataImpl::new(data));
            item
        };
        let inv = inventory();
        let mut main = inv.main_inventory.write().unwrap();
        main.fill(ItemStack::new(64, &Item::STONE));
        main[0] = marked(63, 1);
        main[1] = marked(63, 2);
        drop(main);
        assert!(give_inventory(&inv, &marked(2, 1)).is_none());
        assert!(same(&inv.main_inventory.read().unwrap()[0], &marked(63, 1)));
        assert!(same(&inv.main_inventory.read().unwrap()[1], &marked(63, 2)));
        assert!(give_inventory(&inv, &marked(1, 1)).is_some());
        assert!(same(&inv.main_inventory.read().unwrap()[0], &marked(64, 1)));
        assert!(same(&inv.main_inventory.read().unwrap()[1], &marked(63, 2)));
        assert!(inv.off_hand_item().is_empty());
    }

    #[test]
    fn rejects_duplicate_invalid_and_oversize_slots() {
        let expected = saved(&stack(7));
        let oversized = saved(&stack(65));
        let mut edit = abi::PlayerSlotEdit {
            slot: 0,
            expected: Str::new(&expected),
            replacement: Str::EMPTY,
        };
        assert!(parse_edits(&[edit, edit], false).is_none());
        edit.slot = 36;
        assert!(parse_edits(&[edit], false).is_none());
        assert!(parse_edits(&[edit], true).is_some());
        edit.slot = 0;
        edit.replacement = Str::new(&oversized);
        assert!(parse_edits(&[edit], false).is_none());
        edit.replacement = Str::new(b"not nbt");
        assert!(parse_edits(&[edit], false).is_none());
    }

    #[test]
    fn batch_is_read_only_until_all_slots_match_and_locks_are_held() {
        let inv = inventory();
        inv.main_inventory.write().unwrap()[0] = stack(7);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, stack(5));
        let mut edits = [
            Edit {
                slot: 0,
                expected: stack(7),
                replacement: stack(2),
            },
            Edit {
                slot: 40,
                expected: stack(4),
                replacement: ItemStack::EMPTY.clone(),
            },
        ];
        assert!(prepare(&inv, &edits).is_none());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 7);
        assert_eq!(inv.off_hand_item().item_count, 5);
        edits[1].expected = stack(5);
        let busy = inv.main_inventory.write().unwrap();
        assert!(prepare(&inv, &edits).is_none());
        drop(busy);
        let prepared = prepare(&inv, &edits).unwrap();
        assert!(inv.main_inventory.try_read().is_err());
        assert!(inv.entity_equipment.try_lock().is_err());
        prepared.commit(&edits);
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 2);
        assert!(inv.off_hand_item().is_empty());
    }

    #[test]
    fn equipped_compare_validates_preimage_and_armor_slot() {
        let inv = inventory();
        let chest = ItemStack::new(1, &Item::IRON_CHESTPLATE);
        inv.entity_equipment
            .lock()
            .unwrap()
            .put(&inv.equipment_slots[&38], chest.clone());
        let mut edits = [
            Edit {
                slot: 0,
                expected: ItemStack::EMPTY.clone(),
                replacement: stack(1),
            },
            Edit {
                slot: 38,
                expected: ItemStack::EMPTY.clone(),
                replacement: ItemStack::EMPTY.clone(),
            },
        ];
        assert!(prepare(&inv, &edits).is_none());
        edits[1].expected = chest;
        edits[1].replacement = stack(1);
        assert!(prepare(&inv, &edits).is_none());
        assert!(inv.main_inventory.read().unwrap()[0].is_empty());
        edits[1].replacement = ItemStack::new(1, &Item::DIAMOND_CHESTPLATE);
        prepare(&inv, &edits).unwrap().commit(&edits);
        assert!(same(&inv.main_inventory.read().unwrap()[0], &stack(1)));
        assert!(same(
            &inv.entity_equipment
                .lock()
                .unwrap()
                .get(&inv.equipment_slots[&38]),
            &edits[1].replacement
        ));
    }
}
