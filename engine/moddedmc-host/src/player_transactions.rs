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
    entity::{EntityBase, decoration::display::ItemDisplayEntity, interaction::InteractionEntity},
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
    entity_equipment::EntityEquipment, inventory::Inventory,
    player::player_inventory::PlayerInventory, screen_handler::InventoryPlayer,
};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer, java::client::play::CSetCursorItem,
};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

pub mod custody;
pub mod linked_managed_slots;
pub mod managed_mob;
pub mod menu_cells;
pub mod mob_replacement;
mod mounted_hand;
pub mod paid_crafting;
pub mod portable_cart;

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

static PICKUP: crate::native::HookList<(&'static str, PickupHook)> = crate::native::HookList::new();

#[derive(Clone, Copy)]
struct ActivePickup {
    owner: &'static str,
    world: WorldRef,
    entity: EntityRef,
}

thread_local! {
    static ACTIVE_PICKUP: std::cell::Cell<Option<ActivePickup>> = const { std::cell::Cell::new(None) };
}

pub fn pickup_owner(world: WorldRef, entity: EntityRef) -> Option<&'static str> {
    ACTIVE_PICKUP
        .get()
        .filter(|active| active.world == world && active.entity == entity)
        .map(|active| active.owner)
}
static BLOCK_PICK: crate::native::HookList<BlockPickHook> = crate::native::HookList::new();

pub static PLAYER_SLOT_OUTPUTS: abi::PlayerSlotOutputsV1 = abi::PlayerSlotOutputsV1 {
    size: size_of::<abi::PlayerSlotOutputsV1>(),
    replace: replace_player_slot_outputs,
};

unsafe extern "C" fn replace_player_slot_outputs(
    raw: WorldRef,
    actor: EntityRef,
    slot: *const abi::PlayerSlotEdit,
    drops: *const abi::GroundItemDrop,
    count: usize,
) -> bool {
    if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count)
        || drops.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: all handles and descriptors are borrowed during the bounded call.
    let (Some(world), Some(player), Some(slot)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            slot.as_ref(),
        )
    }) else {
        return false;
    };
    if crate::interaction::has_staged_hand_use(player) {
        return false;
    }
    // SAFETY: the caller borrows count initialized descriptors.
    let drops = unsafe { std::slice::from_raw_parts(drops, count) };
    settle_player_slot_outputs(world, player, slot, drops).is_some()
}

fn settle_player_slot_outputs(
    world: &World,
    player: &Player,
    slot: &abi::PlayerSlotEdit,
    drops: &[abi::GroundItemDrop],
) -> Option<()> {
    // Exact recursive native images are required; unknown fields must not be
    // silently stripped before the durable player/output comparison.
    crate::stacks::read_exact_stack(slot.expected)?;
    if slot.replacement.len != 0 {
        crate::stacks::read_exact_stack(slot.replacement)?;
    }
    let edits = parse_edits(std::slice::from_ref(slot), true)?;
    let edit = edits.first()?;
    if edit.expected.is_empty() || same(&edit.expected, &edit.replacement) {
        return None;
    }
    spawn_from_player(
        world,
        player,
        &edits,
        || {
            let at = player.get_entity().pos.load();
            let position = abi::Vec3([at.x, at.y, at.z]);
            drops
                .iter()
                .map(|drop| {
                    let stack = crate::stacks::read_exact_stack(drop.stack)?;
                    let plan =
                        crate::stacks::item_publication(world, position, drop.motion, stack)?;
                    publication(&plan)
                })
                .collect()
        },
        None,
        None,
    )
}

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

pub struct ManagedCustody {
    world: WorldRef,
    player: Uuid,
    before: bytes::Bytes,
    after: bytes::Bytes,
}

impl ManagedCustody {
    pub(super) fn from_pending(world: WorldRef, pending: &menu_checkpoint::Pending) -> Self {
        Self {
            world,
            player: pending.player,
            before: pending.before.clone(),
            after: pending.after.clone(),
        }
    }
}

thread_local! {
    static MANAGED_CUSTODY: std::cell::RefCell<Option<ManagedCustody>> =
        const { std::cell::RefCell::new(None) };
}

struct ManagedCustodyScope;

impl Drop for ManagedCustodyScope {
    fn drop(&mut self) {
        MANAGED_CUSTODY.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

/// Only the native managed runner can lend its validated viewer images while
/// the viewer inventory is fenced. No mod-provided inventory is accepted.
pub fn with_managed_custody(viewer: Option<ManagedCustody>, callback: impl FnOnce()) {
    if MANAGED_CUSTODY.with(|slot| slot.borrow().is_some()) {
        return;
    }
    let _scope = viewer.map(|viewer| {
        MANAGED_CUSTODY.with(|slot| *slot.borrow_mut() = Some(viewer));
        ManagedCustodyScope
    });
    callback();
}

fn scan_managed_custody(
    world: WorldRef,
    player: Uuid,
    scan: &impl Fn(&Image) -> bool,
) -> Option<bool> {
    let (before, after) = MANAGED_CUSTODY.with(|slot| {
        let slot = slot.borrow();
        let managed = slot.as_ref()?;
        (managed.world == world && managed.player == player)
            .then(|| (managed.before.clone(), managed.after.clone()))
    })?;
    // Scan both images, including the cursor. The current click may itself
    // move an item into or out of one of these slots before it is published.
    Some(
        Image::decode(player, &before).as_ref().is_some_and(scan)
            && Image::decode(player, &after).as_ref().is_some_and(scan),
    )
}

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
            if let Some(clear) = scan_managed_custody(raw, id, &scan) {
                if !clear {
                    return false;
                }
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
    debit_record_with_policy(
        record,
        id,
        before,
        replacement,
        if allow_finite_delay {
            PickupDelayPolicy::Finite
        } else {
            PickupDelayPolicy::Ready
        },
    )
}

#[derive(Clone, Copy)]
pub enum PickupDelayPolicy {
    Ready,
    Finite,
    Contact,
}

impl PickupDelayPolicy {
    const fn accepts(self, delay: i16) -> bool {
        match self {
            Self::Ready => pickup_delay_allowed(delay, false),
            Self::Finite => pickup_delay_allowed(delay, true),
            Self::Contact => true,
        }
    }
}

pub fn debit_record_with_policy(
    record: &NbtCompound,
    id: Uuid,
    before: &ItemStack,
    replacement: &ItemStack,
    policy: PickupDelayPolicy,
) -> Result<Option<NbtCompound>, ()> {
    if !valid_debit(before, replacement)
        || record.get_uuid("UUID") != Some(id)
        || record.get_string("id") != Some("minecraft:item")
        || record.get_compound("Item") != before.to_nbt().as_ref()
        || !record
            .get_numeric_short("PickupDelay")
            .is_some_and(|delay| policy.accepts(delay))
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
    inventories: &[TransferEdit],
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
) -> Option<(Transfer, Image)> {
    if (drops.is_empty() && inventories.is_empty())
        || before.slots.len() != 41
        || expected.as_ref() == Some(&replacement)
    {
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
        paid_grid: before.paid_grid.clone(),
    };
    let mut transfer = Transfer {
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
    transfer.edits.extend_from_slice(inventories);
    Some((transfer, after))
}

/// Commit a claim while the full death inventory is still owned by the player.
/// The native hook must suppress its normal removal and drops on success.
pub fn commit_death_claim(
    world: &World,
    player: &Player,
    drops: &[pumpkin_core::entity::player::PlayerInventoryDrop],
    inventories: &[TransferEdit],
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
                death_claim_transfer(&before, drops, inventories, key, expected, replacement)?;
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

pub struct ArchivePair {
    pub key: String,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
    pub cursor: ItemStack,
    pub slot: ItemStack,
    pub outputs: [Option<ItemStack>; 2],
}

pub struct SecondaryArchiveCommit {
    /// Added equipment projections not already synchronized by the native click.
    pub delivery_equipment_slots: Vec<usize>,
}

/// The fork lends the actual, checked ordinary inventory gesture with its cursor/save locked.
/// Use the same player+archive decision and cold recovery as the other paid inventory moves.
pub fn settle_secondary_pair(
    world: &World,
    player: &Player,
    press: &mut pumpkin_core::entity::player::secondary_inventory::SecondaryInventoryPress<
        '_,
        '_,
        '_,
    >,
    pair: ArchivePair,
) -> Option<SecondaryArchiveCommit> {
    let cursor = Some((press.cursor.clone(), pair.cursor));
    let clicked = Edit::new(press.physical_slot, press.clicked.clone(), pair.slot);
    let (slots, publications, delivery_equipment_slots) =
        if pair.outputs.iter().any(Option::is_some) {
            let mut projected = Image::from_nbt(player.gameprofile.id, &press.save.nbt)?;
            let slot = projected.slots.get_mut(clicked.slot)?;
            if !same(slot, &clicked.expected) {
                return None;
            }
            // In the released gesture the source participants pay before ordinary add/drop.
            // A singleton payer in this physical slot can therefore free its own destination.
            *slot = clicked.replacement.clone();
            let mut publications = Vec::new();
            let mut edits = give_batch(
                &projected,
                pair.outputs.iter().flatten(),
                |output, remaining| {
                    publications.push(player_drop(
                        world,
                        player,
                        output.copy_with_count(remaining),
                    )?);
                    Some(())
                },
            )?;
            let delivery_equipment_slots = edits
                .iter()
                .map(|edit| edit.slot)
                .filter(|&slot| {
                    slot != clicked.slot && (slot < 9 || slot == PlayerInventory::OFF_HAND_SLOT)
                })
                .collect();
            if let Some(filled) = edits.iter_mut().find(|edit| edit.slot == clicked.slot) {
                filled.expected = clicked.expected;
            } else {
                edits.push(clicked);
            }
            (edits, publications, delivery_equipment_slots)
        } else {
            (vec![clicked], Vec::new(), Vec::new())
        };
    commit_archive_items(
        world,
        player,
        press.save,
        press.cursor,
        pair.key,
        pair.before,
        pair.after,
        &slots,
        None,
        None,
        press.selection,
        cursor,
        None,
        None,
        publications,
        None,
    )?;
    Some(SecondaryArchiveCommit {
        delivery_equipment_slots,
    })
}

/// The native screen already sends the full slot update. Broadcast only the separate
/// held/equipment projection, after its menu and save guards are released.
pub fn sync_delivered_equipment(player: &Player, slot: usize) {
    let raw = if slot < 9 {
        36 + slot
    } else if slot == PlayerInventory::OFF_HAND_SLOT {
        45
    } else {
        return;
    };
    let stack = player.inventory().get_stack(slot);
    player.sync_screen_slot_equipment(raw, &stack);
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

fn changes_staged_hand(slots: &[Edit], contains: impl Fn(usize) -> bool) -> bool {
    slots
        .iter()
        .any(|edit| contains(edit.slot) && !same(&edit.expected, &edit.replacement))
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
    owner: &'static str,
    pickup: Option<PickupHook>,
    pick: Option<abi::BlockPickFn>,
    journaled_pick: Option<abi::JournaledBlockPickFn>,
) {
    if let Some(callback) = pickup {
        PICKUP.push((owner, callback));
        let _ = pumpkin_core::entity::item::install_item_pickup_hook(dispatch_pickup);
    }
    if let Some(callback) = pick {
        BLOCK_PICK.push(BlockPickHook::Legacy(callback));
        let _ = pumpkin_core::net::java::play::pick_item::install_block_pick_hook(dispatch_pick);
    }
    if let Some(callback) = journaled_pick {
        BLOCK_PICK.push(BlockPickHook::Journaled(callback));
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
    let Some(callbacks) = PICKUP.snapshot() else {
        return false;
    };
    let world = player.world();
    let live_player = player.as_ref();
    let player: &dyn EntityBase = live_player;
    let entity: &dyn EntityBase = item;
    for &(owner, callback) in callbacks.iter() {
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
                let active = ActivePickup {
                    owner,
                    world: Arc::as_ptr(&world).cast(),
                    entity: (&raw const entity).cast(),
                };
                let previous = ACTIVE_PICKUP.replace(Some(active));
                // SAFETY: all borrowed handles and stack bytes remain live during dispatch.
                let result = unsafe {
                    callback(
                        active.world,
                        (&raw const player).cast(),
                        active.entity,
                        Str::new(&bytes),
                    )
                };
                ACTIVE_PICKUP.set(previous);
                result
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
                .is_none_or(|current| pumpkin_nbt::Nbt::from(current).write_canonical() != bytes)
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
    let Some(callbacks) = BLOCK_PICK.snapshot() else {
        return false;
    };
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
    let world = player.world();
    let player: &dyn EntityBase = player.as_ref();
    let raw_world = std::sync::Arc::as_ptr(&world).cast();
    let raw_player = (&raw const player).cast();
    for &callback in callbacks.iter() {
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

pub static ACTOR_ITEM_RETURN: abi::ActorItemReturnV1 = abi::ActorItemReturnV1 {
    size: size_of::<abi::ActorItemReturnV1>(),
    settle: settle_actor_item,
    retire_to_ground: retire_actor_to_ground,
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

impl Edit {
    pub const fn new(slot: usize, expected: ItemStack, replacement: ItemStack) -> Self {
        Self {
            slot,
            expected,
            replacement,
        }
    }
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
                player_slot_images(&mut image, edits, None)?;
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
    let mut remaining = 0;
    let edits = give_batch(image, [source], |_, count| {
        remaining = count;
        Some(())
    })?;
    Some((edits, remaining))
}

// Stage every insertion against the preceding one's image. A slot touched by
// several outputs still has exactly one preimage and one final replacement.
fn give_batch<'a>(
    image: &Image,
    sources: impl IntoIterator<Item = &'a ItemStack>,
    mut spill: impl FnMut(&ItemStack, u8) -> Option<()>,
) -> Option<Vec<Edit>> {
    let main: &[ItemStack; PlayerInventory::MAIN_SIZE] = image
        .slots
        .get(..PlayerInventory::MAIN_SIZE)?
        .try_into()
        .ok()?;
    let mut main = main.clone();
    let mut offhand = image.slots.get(PlayerInventory::OFF_HAND_SLOT)?.clone();
    for source in sources {
        let remaining =
            give_remainder(&mut main, &mut offhand, usize::from(image.selected), source)?;
        if remaining != 0 {
            spill(source, remaining)?;
        }
    }
    Some(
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
    )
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

/// Only the screen's private native proposal is returned; no separate cargo
/// archive is saved. The wrapper projects its real ordered grid/cargo/cursor
/// and publishes deferred effects after this successful durable decision.
pub struct WornCargoCommit {
    pub player: pumpkin_inventory::native_menu::PlayerSnapshot,
    pub grid: Vec<ItemStack>,
    pub cargo: Vec<ItemStack>,
    pub cursor: ItemStack,
    pub effects: Vec<pumpkin_inventory::screen_handler::SlotClickEffect>,
    pub exited: bool,
}

pub fn commit_worn_cargo_trial(
    player: &Player,
    save: &MenuSave<'_>,
    before: &menu_checkpoint::WornCargoBefore<'_>,
    proposal: pumpkin_inventory::native_menu::WornCargoProposal,
) -> Option<WornCargoCommit> {
    use pumpkin_inventory::{
        crafting::recipe_provider::RecipeProvider, native_menu::WornCargoProposal,
    };
    let WornCargoProposal {
        player: projected,
        grid,
        cargo,
        cursor,
        effects,
        crafts,
    } = proposal;
    let world = player.world();
    let server = world.server.upgrade()?;
    // Ordinary native selection packets otherwise update the atomic hotbar
    // index between the snapshot check and the durable player write.
    // Use the existing exact native selection gate (save -> selection ->
    // equipment/main), just as other guarded physical player transfers do.
    let _selection = player.inventory().try_selection_gate()?;
    let mut committed = None;
    let published = projected.commit_with_inventory_event_edit(
        player.inventory(),
        before.player,
        player,
        |after_player| {
            let Some(result) = (|| {
                let mut after = menu_checkpoint::WornCargoAfter {
                    player: after_player, grid: &grid, cargo: &cargo,
                    cursor: &cursor, effects: &effects, crafts: &crafts,
                };
                let prepared = menu_checkpoint::prepare_worn_cargo(player, save, before, &mut after)?;
                // Keep the exact live native handler pointer through the
                // durable acceptance. This runs under that screen's lock;
                // try-lock avoids deadlocking a concurrent closing packet.
                let exact_view = before.active_view?;
                let active = player.current_screen_handler.try_lock().ok()?;
                if !Arc::ptr_eq(exact_view, &active) {
                    return None;
                }
                let _gate = world.try_entity_checkpoint()?;
                // The native tag admission came from the acknowledged exact
                // loaded generation. Refuse a reload racing the private
                // proposal before any real player or cargo publication.
                if before.tag_generation == 0
                    || server.datapack_manager.generation() != before.tag_generation
                    || before.recipe_revision.is_none()
                    || server.recipe_manager.recipe_revision() != before.recipe_revision
                    || player.get_entity().is_removed() || !player.living_entity.is_alive()
                    || player.is_creative() || player.is_spectator()
                    || !std::ptr::eq(world.as_ref(), player.world().as_ref())
                    || *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
                {
                    return None;
                }
                if let Some((next, nbt)) = prepared.after {
                    if !prepared.drops.is_empty()
                        && server.plugin_manager.has_handlers::<pumpkin_core::plugin::api::events::entity::item_spawn::ItemSpawnEvent>()
                    {
                        return None;
                    }
                    let flushed = server.player_data_storage.save_menu_preimage(
                        &player.gameprofile.id, save.before_order, save.nbt.clone(),
                    ).ok()?;
                    if Image::from_nbt(player.gameprofile.id, &flushed)?.encode()? != prepared.before {
                        return None;
                    }
                    let outputs = prepared.drops.iter().map(publication).collect::<Option<Vec<_>>>()?;
                    let transfer = player_spawn_transfer(player.gameprofile.id, prepared.before, next, outputs);
                    let metadata = menu_checkpoint::metadata(&nbt)?;
                    let mut storage = menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
                    complete_archive(commit_with_publications(
                        &saved_data::world_save_path(&world), &transfer, &world, &server, &mut storage,
                    ))?;
                    player.menu_checkpoint.store(metadata);
                }
                Some((after.player.clone(), prepared.exited))
            })() else {
                return false;
            };
            committed = Some(result);
            true
        },
    );
    if !published {
        return None;
    }
    let (player, exited) = committed?;
    Some(WornCargoCommit {
        player,
        grid,
        cargo,
        cursor,
        effects,
        exited,
    })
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

/// Take off one live mod-owned actor with the exact native terrain cells as
/// its only material source. No vanilla or content block entity is eligible.
pub unsafe extern "C" fn capture_terrain(
    raw_source: EntityRef,
    settings: *const abi::NativeEntitySpawn,
    cells: *const abi::NativeTerrainCell,
    count: usize,
    require_mob_griefing: bool,
) -> bool {
    use pumpkin_core::plugin::api::events::entity::entity_change_block::EntityChangeBlockEvent;

    if cells.is_null() || !(1..=abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS).contains(&count) {
        return false;
    }
    // SAFETY: the host call borrows three validated descriptors for its duration.
    let (Some(source), Some(settings), cells) = (unsafe {
        (
            crate::content::entity(raw_source),
            settings.as_ref(),
            std::slice::from_raw_parts(cells, count),
        )
    }) else {
        return false;
    };
    if !crate::content::in_world_tick(settings.world) {
        return false;
    }
    let Some(source_kind) = crate::mobs::registered_kind(source) else {
        return false;
    };
    if source_kind.split_once(':').map(|(namespace, _)| namespace)
        != crate::native_entity::kind_owner(settings.kind).map(|kind| {
            kind.split_once(':')
                .map_or(kind, |(namespace, _)| namespace)
        })
    {
        return false;
    }

    let Some((world, server, publication)) = prepare_journaled_actor_with_capture(settings, true)
    else {
        return false;
    };
    let actor = source.get_entity();
    if !actor.is_alive()
        || !Arc::ptr_eq(&world, &actor.world.load())
        || (require_mob_griefing && !world.level_info.load().game_rules.mob_griefing)
    {
        return false;
    }

    let origin = actor.block_pos.load();
    let mut plan = Vec::with_capacity(cells.len());
    for cell in cells {
        let position = crate::content::block_pos(cell.position);
        let Some(expected) = BlockStateId::from_runtime_id(cell.state) else {
            return false;
        };
        if !world.is_in_build_limit(position)
            || position.0.x.abs_diff(origin.0.x) > 32
            || position.0.z.abs_diff(origin.0.z) > 32
            || world.get_block_state_id_if_loaded(&position) != Some(expected)
            || !crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z)
        {
            return false;
        }
        let Some(cell) = menu_checkpoint::transfer::block::terrain_capture_cell(position, expected)
        else {
            return false;
        };
        let event = server.plugin_manager.fire_blocking(
            &server,
            EntityChangeBlockEvent::new(actor.entity_id, position, "minecraft:air".to_owned()),
        );
        if event.cancelled {
            return false;
        }
        plan.push(cell);
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    // Cell snapshots are checked again under the same fences used by
    // settlement. A protection callback must not invalidate the donor actor.
    if !actor.is_alive()
        || !Arc::ptr_eq(&world, &actor.world.load())
        || (require_mob_griefing && !world.level_info.load().game_rules.mob_griefing)
    {
        return false;
    }
    let Ok(changes) =
        menu_checkpoint::transfer::block::settle_terrain_capture(&world, &gate, &plan, publication)
    else {
        return false;
    };
    drop(gate);
    for change in changes {
        change.publish(&world);
    }
    true
}

/// Finish one already-paid terrain actor using actual vanilla item loot
/// tables for the stored states, resolved against the native landing world.
pub unsafe extern "C" fn settle_terrain_loot(
    raw: WorldRef,
    raw_actor: EntityRef,
    uuid: *const [u8; 16],
    expected: Str,
    cells: *const abi::NativeTerrainCell,
    count: usize,
) -> bool {
    if !crate::content::in_world_tick(raw)
        || expected.len == 0
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || expected.ptr.is_null()
        || count > abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS
        || (count != 0 && cells.is_null())
    {
        return false;
    }
    // SAFETY: native_actor_source checks the borrowed live actor, source UUID and world.
    let Some((world, actor)) = (unsafe { actor_item_source(raw, raw_actor, uuid) }) else {
        return false;
    };
    let cells = if count == 0 {
        &[]
    } else {
        // SAFETY: the bounded cell descriptors are borrowed for this call.
        unsafe { std::slice::from_raw_parts(cells, count) }
    };
    let origin = actor.block_pos.load();
    let plan = cells
        .iter()
        .map(|entry| {
            let position = crate::content::block_pos(entry.position);
            let state = BlockStateId::from_runtime_id(entry.state)?;
            menu_checkpoint::transfer::block::terrain_capture_cell(position, state)?;
            (position.0.x.abs_diff(origin.0.x) <= 32
                && position.0.z.abs_diff(origin.0.z) <= 32
                && world.get_block_state_id_if_loaded(&position).is_some()
                && crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z))
            .then_some((position, state))
        })
        .collect::<Option<Vec<_>>>();
    // SAFETY: the validated exact payload remains borrowed for the call.
    let expected = unsafe { expected.bytes() };
    plan.is_some_and(|plan| crate::entities::journal_terrain_loot(world, actor, expected, &plan))
}

type PreparedActorPublication = (
    std::sync::Arc<World>,
    std::sync::Arc<pumpkin_core::server::Server>,
    TransferEdit,
);

fn prepare_journaled_actor(settings: &abi::NativeEntitySpawn) -> Option<PreparedActorPublication> {
    prepare_journaled_actor_with_capture(settings, false)
}

fn prepare_journaled_actor_with_capture(
    settings: &abi::NativeEntitySpawn,
    capture: bool,
) -> Option<PreparedActorPublication> {
    if settings.data.len == 0 || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let (world, carrier) = crate::native_entity::prepare_spawn(settings)?;
    if capture {
        crate::native_entity::mark_terrain_capture(&carrier.entity);
    }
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

pub fn publish_mob_from_hand(
    world: &World,
    player: &Player,
    hands: crate::interaction::ItemHands,
    slot: usize,
    expected: ItemStack,
    mob: &dyn EntityBase,
) -> bool {
    if expected.is_empty() {
        return false;
    }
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
    publish_mob_with_hand_edit(world, player, hands, edit, mob)
}

pub fn publish_mob_with_hand_edit(
    world: &World,
    player: &Player,
    hands: crate::interaction::ItemHands,
    edit: Edit,
    mob: &dyn EntityBase,
) -> bool {
    let Some(output) = mob_publication(world, mob) else {
        return false;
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
    spawn_from_player_at(world, player, edits, plan, staged, selected, None)
}

#[allow(clippy::too_many_arguments)]
fn spawn_from_player_at(
    world: &World,
    player: &Player,
    edits: &[Edit],
    plan: impl FnOnce() -> Option<Vec<TransferEdit>>,
    staged: Option<crate::interaction::ItemHands>,
    selected: Option<usize>,
    rail: Option<(BlockPos, BlockStateId, bool)>,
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
            let gate = world.try_entity_checkpoint()?;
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
            if let Some((position, state, creative)) = rail {
                if player.is_creative() != creative
                    || player.is_spectator()
                    || !player.living_entity.is_alive()
                    || !player.can_interact_with_block_at(&position, 0.0)
                    || world.is_in_spawn_protection(player, &position)
                {
                    return None;
                }
                world.with_block_checkpoint(&gate, position, |checkpoint| {
                    if checkpoint.snapshot()?.state != state
                        || !crate::lock(&world.worldborder)
                            .contains_block(position.0.x, position.0.z)
                    {
                        return None;
                    }
                    commit_actor_decision(&path, &transfer, &mut storage)
                })?;
            } else {
                commit_actor_decision(&path, &transfer, &mut storage)?;
            }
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

/// Reuse the physical hand + exact cell decision for ordinary wet growth and
/// native positioned drops. The caller cannot choose a second destination.
pub fn settle_growth(
    world: &World,
    player: &Player,
    slot: usize,
    pos: BlockPos,
    at: pumpkin_util::math::vector3::Vector3<f64>,
    edit: &abi::UseRayGrowth,
) -> bool {
    if !matches!(
        crate::interaction::transaction_hand(player),
        Ok(crate::interaction::TransactionAccess::Live)
    ) {
        return false;
    }
    let Some(hand_stack) = rewarded_growth_stack(player, slot, edit.expected_hand) else {
        return false;
    };
    let cell = abi::OutputCellEdit {
        position: abi::Pos {
            x: pos.0.x,
            y: pos.0.y,
            z: pos.0.z,
        },
        state: edit.state,
        replacement_state: edit.replacement_state,
        incarnation: 0,
        expected: abi::Str::new(&[]),
        replacement: abi::Str::new(&[]),
    };
    let Some(cell) = menu_checkpoint::transfer::block::decode_growth_cell(world, player, &cell)
    else {
        return false;
    };
    let drops = if edit.output.len == 0 {
        Vec::new()
    } else {
        let Some(drop) =
            parse_stack(edit.output).and_then(|stack| growth_drop(world, player, at, stack))
        else {
            return false;
        };
        vec![drop]
    };
    settle_player_cells_with_access(
        world,
        player,
        vec![hand_stack],
        PlayerCellPlan::Growth(cell, drops),
        None,
        &crate::interaction::TransactionAccess::PinnedRay(slot),
    )
}

fn rewarded_growth_stack(player: &Player, slot: usize, raw: Str) -> Option<Edit> {
    let expected = parse_stack(raw)?;
    if expected.is_empty() || expected.item_count > expected.get_max_stack_size() {
        return None;
    }
    let replacement = if player.is_creative() {
        expected.clone()
    } else {
        expected.copy_with_count(expected.item_count - 1)
    };
    Some(Edit {
        slot,
        expected,
        replacement,
    })
}

fn growth_drop(
    world: &World,
    player: &Player,
    at: pumpkin_util::math::vector3::Vector3<f64>,
    stack: ItemStack,
) -> Option<TransferEdit> {
    use pumpkin_core::{
        entity::item::ItemEntity,
        plugin::api::events::entity::{entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent},
    };
    let server = world.server.upgrade()?;
    if stack.is_empty()
        || stack.item_count > stack.get_max_stack_size()
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        || server.plugin_manager.has_handlers::<ItemSpawnEvent>()
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let entity = Entity::from_uuid(
        Uuid::new_v4(),
        player.world(),
        at,
        &pumpkin_data::entity::EntityType::ITEM,
    );
    let entity = ItemEntity::new(entity, stack);
    let mut record = NbtCompound::new();
    entity.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan { dimension, record })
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
        paid_grid: Vec::new(),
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

enum FoodSource {
    Archive(TransferEdit),
    Placed(menu_checkpoint::transfer::block::ConsumableSource),
}

pub unsafe extern "C" fn finish_food_archive(
    raw: WorldRef,
    player: EntityRef,
    food: Str,
    key: u64,
    expected: Str,
    context: *mut std::ffi::c_void,
    plan: abi::FoodArchivePlanFn,
) -> i32 {
    // SAFETY: the world, player and food are borrowed for this call.
    let (Some(world), Some(player), Some(stack)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        parse_stack(food),
    ) else {
        return 0;
    };
    if expected.len == 0
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || expected.ptr.is_null()
        || context.is_null()
    {
        return -2;
    }
    finish_food(world, player, &stack, |remainder| {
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
        let replacement = replacement.filter(|_| matches!(result, 1 | 2))?;
        let archive = crate::block_output::archive_edit(&abi::OutputArchiveEdit {
            key,
            expected_present: true,
            expected,
            replacement: Str::new(&replacement),
        })?;
        Some((FoodSource::Archive(archive), result == 2))
    })
}

pub fn finish_placed_food(
    world: &World,
    player: &Player,
    stack: &ItemStack,
    source: menu_checkpoint::transfer::block::ConsumableSource,
) -> bool {
    finish_food(world, player, stack, |remainder| {
        (!remainder.is_empty()).then_some((FoodSource::Placed(source), true))
    }) == 1
}

fn finish_food(
    world: &World,
    player: &Player,
    stack: &ItemStack,
    plan: impl FnOnce(&ItemStack) -> Option<(FoodSource, bool)>,
) -> i32 {
    use pumpkin_core::entity::living::LivingEntity;
    use pumpkin_data::data_component_impl::{
        ConsumableImpl, FoodImpl, OminousBottleAmplifierImpl, PotionContentsImpl,
        SuspiciousStewEffectsImpl,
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
    .then_some(stack);
    if crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return -2;
    }
    let prepared = if pending.is_some() {
        let Some(prepared) = player.living_entity.prepare_consumption(player, stack) else {
            return -1;
        };
        Some(prepared)
    } else {
        None
    };
    let creative = player.is_creative();
    let remainder = LivingEntity::detached_use_remainder(stack, creative);
    let Some((source, give)) = plan(&remainder) else {
        return -2;
    };
    let Some((edits, feedback)) = commit_food(
        world,
        player,
        source,
        (nutrition, food.saturation, food.can_always_eat),
        (give && !remainder.is_empty()).then_some(&remainder),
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
        .publish_checkpointed_food(player, stack);
    1
}

#[expect(
    clippy::too_many_lines,
    reason = "compare and publish all participants under the same fences"
)]
fn commit_food(
    world: &World,
    player: &Player,
    source: FoodSource,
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
        let gate = if publications.is_empty() && matches!(source, FoodSource::Archive(_)) {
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
            let commit = |mut participants: Vec<TransferEdit>, target: &mut dyn Storage| {
                participants.push(TransferEdit {
                    target: if living.is_some() {
                        Target::PlayerMeal(id)
                    } else {
                        Target::PlayerFood(id)
                    },
                    before: Some(before),
                    after: Some(after),
                });
                participants.extend(publications);
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits: participants,
                };
                complete_archive(commit_with_publications(
                    &saved_data::world_save_path(world),
                    &transfer,
                    world,
                    &server,
                    target,
                ))
                .is_some()
            };
            match source {
                FoodSource::Archive(archive) => commit(vec![archive], &mut PlayerStorage(storage)),
                FoodSource::Placed(source) => {
                    source.with_fenced(world, gate.as_ref()?, |_, participants, target| {
                        commit(participants, target)
                    })
                }
            }
            .then_some(())?;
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

unsafe extern "C" fn settle_actor_item(
    raw: WorldRef,
    raw_actor: EntityRef,
    uuid: *const [u8; 16],
    raw_recipient: EntityRef,
    source: Str,
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    // SAFETY: both the source handles and payload are borrowed for this call.
    let (Some((world, actor)), Some(payload)) =
        (unsafe { (actor_item_source(raw, raw_actor, uuid), payload.as_ref()) })
    else {
        return false;
    };
    let (Some(before), Some(after), Some(stack)) = (
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        parse_stack(source),
    ) else {
        return false;
    };
    if before == after || payload.expected.len == 0 || stack.is_empty() {
        return false;
    }
    if raw_recipient.is_null() {
        return commit_actor_item_return(world, actor, (before, after), &stack, None).is_some();
    }
    // SAFETY: this is the non-null borrowed recipient supplied by the mod.
    let Some(player) =
        (unsafe { crate::content::entity(raw_recipient) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || player.get_entity().is_removed()
        || !player.get_entity().is_alive()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            commit_actor_item_return(world, actor, (before, after), &stack, Some((player, save)))
        });
    sync_give(player, result)
}

unsafe fn actor_item_source<'a>(
    raw: WorldRef,
    raw_actor: EntityRef,
    raw_uuid: *const [u8; 16],
) -> Option<(&'a World, &'a Entity)> {
    // SAFETY: the caller lends the world, native actor and UUID through its operation.
    let (world, actor, uuid) = unsafe {
        (
            crate::content::world(raw)?,
            crate::content::entity(raw_actor)?
                .cast_any()
                .downcast_ref::<InteractionEntity>()?,
            raw_uuid.as_ref()?,
        )
    };
    let actor = &actor.entity;
    (*uuid != [0; 16]
        && actor.entity_uuid.as_bytes() == uuid
        && !actor.is_removed()
        && std::ptr::eq(world, actor.world.load().as_ref())
        && saved_data::external_checkpoint().is_none())
    .then_some((world, actor))
}

unsafe extern "C" fn retire_actor_to_ground(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    expected: Str,
    sources: *const Str,
    count: usize,
) -> bool {
    if expected.len == 0
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count)
        || sources.is_null()
    {
        return false;
    }
    // SAFETY: the source handles and bounded stack array are borrowed for this call.
    let Some((world, actor)) = (unsafe { actor_item_source(raw, actor, uuid) }) else {
        return false;
    };
    // SAFETY: the bounded payload and source descriptors are borrowed for this call.
    let (expected, sources) =
        unsafe { (expected.bytes(), std::slice::from_raw_parts(sources, count)) };
    let stacks = sources
        .iter()
        .map(|source| {
            if source.len == 0 || source.len > abi::MAX_STACK_BYTES || source.ptr.is_null() {
                return None;
            }
            // SAFETY: the source's borrowed length and pointer were just validated.
            Some(unsafe { source.bytes() }.to_vec())
        })
        .collect::<Option<Vec<_>>>();
    stacks.is_some_and(|stacks| {
        crate::entities::journal_actor_item_drops(world, actor, expected, stacks)
    })
}

fn actor_return_publication(
    world: &World,
    at: abi::Vec3,
    stack: ItemStack,
) -> Option<TransferEdit> {
    publication(&crate::stacks::ordinary_item_publication(world, at, stack)?)
}

fn commit_actor_item_return(
    world: &World,
    actor: &Entity,
    payload: (NbtTag, NbtTag),
    stack: &ItemStack,
    recipient: Option<(&Player, &MenuSave<'_>)>,
) -> Option<Vec<Edit>> {
    let (player, save, edits, remaining) = if let Some((player, save)) = recipient {
        let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
        let (edits, remaining) = give_split(&image, stack)?;
        (Some(player), Some(save), edits, remaining)
    } else {
        (None, None, Vec::new(), stack.item_count)
    };
    let output = if remaining == 0 {
        Vec::new()
    } else {
        let at = actor.pos.load();
        vec![actor_return_publication(
            world,
            abi::Vec3([at.x, at.y, at.z]),
            stack.copy_with_count(remaining),
        )?]
    };
    durable_actor_compare(
        world,
        actor,
        PayloadKind::Actor,
        player,
        &edits,
        Some(payload),
        Vec::new(),
        save,
        None,
        None,
        output,
    )?;
    Some(edits)
}

/// Settlement of a previously paid live-mob output; no inventory or mod archive participant.
pub unsafe extern "C" fn drop_paid_mob_stack(
    raw: WorldRef,
    raw_mob: EntityRef,
    uuid: *const [u8; 16],
    raw_payload: *const abi::ActorPayloadEdit,
    source: Str,
    height: f32,
) -> bool {
    if !(0.0..=4.0).contains(&height) || saved_data::external_checkpoint().is_some() {
        return false;
    }
    // SAFETY: the caller borrows the world, mob, UUID and edit for this operation.
    let (Some(world), Some(mob), Some(uuid), Some(payload)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(raw_mob),
            uuid.as_ref(),
            raw_payload.as_ref(),
        )
    }) else {
        return false;
    };
    let actor = mob.get_entity();
    let (Some(kind), Some(living), Some(before), Some(after)) = (
        crate::mobs::registered_kind(mob),
        mob.get_living_entity(),
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
    ) else {
        return false;
    };
    if actor.entity_uuid.as_bytes() != uuid || before == after || payload.expected.len == 0 {
        return false;
    }
    let pos = actor.pos.load();
    let guard = managed_mob::Admission::new(kind, living, pos);
    let mut at = pos;
    at.y += f64::from(height);
    let Some(output) = crate::block_output::ground_drop_plans(world, at, &[source])
        .and_then(|mut plans| plans.pop())
        .and_then(|plan| publication(&plan))
    else {
        return false;
    };
    durable_actor_compare(
        world,
        actor,
        PayloadKind::ManagedMob(guard),
        None,
        &[],
        Some((before, after)),
        Vec::new(),
        None,
        None,
        None,
        vec![output],
    )
    .is_some()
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

/// Journal a sided native slot edit with the player's inventory or menu cursor.
pub fn transfer_native<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    change: &crate::containers::NativeMenuTransfer,
) -> bool {
    transfer_menu::<REMOTE>(
        world,
        player,
        menu,
        &change.moved,
        &change.player_end,
        crate::containers::MenuTarget::Native(change),
        None,
    )
}

/// Native slots and custom cells share the exact same player and open-view checks.
pub fn transfer_menu<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    let linked_device = target.charged_cells().is_some();
    if crate::interaction::has_staged_hand_use(player)
        || (menu.is_none() && !matches!(player_end, crate::containers::PlayerEnd::Inventory))
        || (linked_device && (device.is_none() || menu.is_none()))
    {
        return false;
    }
    settle_inventory::<REMOTE>(world, player, menu, moved, player_end, target, device)
}

/// Inventory-only transfers can pay a device cost without a second save decision.
pub fn transfer_inventory(
    world: &World,
    player: &Player,
    change: &crate::containers::NativeMenuTransfer,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    use crate::containers::PlayerEnd;
    if !matches!(
        change.player_end,
        PlayerEnd::Inventory | PlayerEnd::Deposit { slot: Some(_), .. }
    ) {
        return false;
    }
    settle_inventory::<false>(
        world,
        player,
        None,
        &change.moved,
        &change.player_end,
        crate::containers::MenuTarget::Native(change),
        device,
    )
}

/// Reuse the existing player/destination settlement for an explicit carried
/// slot debit with no open menu. The destination must share the player's save.
pub fn transfer_carried_deposit(
    world: &World,
    player: &Player,
    moved: &ItemStack,
    end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
) -> bool {
    matches!(
        end,
        crate::containers::PlayerEnd::Deposit { slot: Some(_), .. }
    ) && settle_inventory::<true>(world, player, None, moved, end, target, None)
}

/// Settle a real front interaction, separate from managed catalogue clicks.
pub fn transfer_player_bucket(
    world: &World,
    player: &Player,
    filled: &ItemStack,
    end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
) -> bool {
    use crate::containers::{MenuTarget, PlayerEnd};
    matches!(end, PlayerEnd::PlayerBucket { .. })
        && matches!(
            target,
            MenuTarget::Bucket(..) | MenuTarget::Cells(_) | MenuTarget::LinkedProvider { .. }
        )
        && !crate::interaction::has_staged_hand_use(player)
        && !player.is_spectator()
        && player.living_entity.is_alive()
        && settle_inventory::<false>(world, player, None, filled, end, target, None)
}

fn append_device(slots: &mut Vec<Edit>, device: Edit) -> Option<()> {
    if device.expected.is_empty()
        || device.expected.item != device.replacement.item
        || device.expected.item_count != device.replacement.item_count
        || slots.iter().any(|edit| edit.slot == device.slot)
    {
        return None;
    }
    slots.push(device);
    Some(())
}

fn prepare_transfer_slots<'a>(
    player: &'a Player,
    image: &Image,
    slots: &mut Vec<Edit>,
    device: Option<&abi::PlayerSlotEdit>,
    staged: &crate::interaction::TransactionAccess,
) -> Option<Prepared<'a>> {
    if let Some(device) = device {
        let edit = parse_edits(std::slice::from_ref(device), false)?.pop()?;
        append_device(slots, edit)?;
    }
    let prepared = prepare(player.inventory(), slots)?;
    (prepared.matches_image(image)
        && slots
            .iter()
            .all(|edit| staged.matches(player, edit.slot, &edit.expected)))
    .then_some(prepared)
}

fn authorized_linked_bucket_view(
    player: &Player,
    menu: (u64, u64),
    player_end: &crate::containers::PlayerEnd,
    target: &crate::containers::MenuTarget<'_>,
) -> Option<crate::inventory_menu::ScreenView> {
    use crate::containers::{MenuTarget, PlayerEnd};
    if let PlayerEnd::LinkedBucketResult { quick, carried } = player_end {
        let charged = matches!(
            target,
            MenuTarget::LinkedDeviceCohort { .. } | MenuTarget::LinkedDeviceSplit { .. }
        );
        return crate::inventory_menu::linked_bucket_result_view(
            player,
            menu,
            *quick,
            charged,
            |owner| {
                let owned = |cell: &menu_checkpoint::transfer::block::ContentEntitySettlement| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                };
                match target {
                    MenuTarget::Cells(cells) => cells.iter().all(owned),
                    MenuTarget::LinkedRegisteredBucket {
                        local,
                        remote,
                        payer,
                    } => payer.owner != owner && local.iter().chain(*remote).all(owned),
                    MenuTarget::LinkedDeviceCohort { local, remote }
                    | MenuTarget::LinkedDeviceSplit { local, remote }
                    | MenuTarget::LinkedBucketCohort { local, remote }
                        if *carried =>
                    {
                        local.iter().chain(*remote).all(owned)
                    }
                    _ => false,
                }
            },
        );
    }
    if let PlayerEnd::LinkedCarriedDeposit { slot, filled } = *player_end {
        let (local, remote, charged) = match target {
            MenuTarget::Cells(cells) => ([].as_slice(), *cells, false),
            MenuTarget::LinkedDeviceCohort { local, remote }
            | MenuTarget::LinkedDeviceSplit { local, remote } => (*local, *remote, true),
            MenuTarget::LinkedBucketCohort { local, remote } => (*local, *remote, false),
            _ => return None,
        };
        return crate::inventory_menu::linked_bucket_deposit_view(
            player,
            menu,
            slot,
            filled,
            charged,
            |owner| {
                local.iter().chain(remote).all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    None
}

fn authorized_menu_transfer_view(
    player: &Player,
    menu: (u64, u64),
    source: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: &crate::containers::MenuTarget<'_>,
) -> Option<crate::inventory_menu::ScreenView> {
    use crate::containers::{MenuTarget, PlayerEnd};
    if matches!(
        player_end,
        PlayerEnd::LinkedBucketResult { .. } | PlayerEnd::LinkedCarriedDeposit { .. }
    ) {
        return authorized_linked_bucket_view(player, menu, player_end, target);
    }
    if let PlayerEnd::LinkedFluidContainer { slot, fill, .. } = player_end {
        let (cells, provider) = match target {
            MenuTarget::Cells(cells) => (*cells, None),
            MenuTarget::LinkedProvider { owned, group } => (*owned, Some(group.owner)),
            _ => return None,
        };
        return crate::inventory_menu::linked_fluid_container_view(
            player,
            menu,
            *slot,
            source.item,
            *fill,
            |owner| {
                provider != Some(owner)
                    && cells.iter().all(|cell| {
                        crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                    })
            },
        );
    }
    if let MenuTarget::Bucket(_, cells) = target {
        return crate::inventory_menu::bucket_result_view(
            player,
            menu,
            matches!(player_end, crate::containers::PlayerEnd::ExactInventory),
            |owner| {
                cells.iter().all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    let owned_gesture_cells = match target {
        MenuTarget::RelayedCatalogue { local, transit } => Some((*local, *transit)),
        _ => target.charged_cells(),
    };
    if let Some((local, remote)) = owned_gesture_cells {
        use crate::inventory_menu::CatalogueDeviceGesture::{
            Cursor, CursorInsert, QuickPlayer, QuickResult,
        };
        let gesture = match *player_end {
            PlayerEnd::Cursor => Cursor,
            PlayerEnd::ExactInventory => QuickResult,
            PlayerEnd::Deposit { slot: None, .. } => CursorInsert,
            PlayerEnd::Deposit {
                slot: Some(slot), ..
            } => QuickPlayer(slot),
            _ => return None,
        };
        return crate::inventory_menu::linked_catalogue_device_view(
            player,
            menu,
            gesture,
            |owner| {
                local.iter().chain(remote).all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    let result = matches!(player_end, crate::containers::PlayerEnd::Result { .. });
    crate::inventory_menu::withdrawal_view(player, menu, result)
}

fn catalogue_uses_carried_bucket(
    menu: bool,
    target: &crate::containers::MenuTarget<'_>,
    image: &Image,
) -> bool {
    if !menu || !matches!(target, crate::containers::MenuTarget::Bucket(..)) {
        return false;
    }
    let plain = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
    image.slots[..PlayerInventory::MAIN_SIZE]
        .iter()
        .any(|stack| !stack.is_empty() && stack.are_items_and_components_equal(&plain))
}

fn inventory_transfer_actor_current(
    player: &Player,
    destination: &World,
    remote: bool,
    player_end: &crate::containers::PlayerEnd,
    requires_active_survival: bool,
) -> bool {
    std::ptr::eq(destination, player.world().as_ref())
        && !player.get_entity().is_removed()
        && (!(requires_active_survival
            || matches!(
                player_end,
                crate::containers::PlayerEnd::LinkedBucketResult { .. }
                    | crate::containers::PlayerEnd::LinkedCarriedDeposit { .. }
                    | crate::containers::PlayerEnd::LinkedFluidContainer { .. }
            ))
            || (remote
                && player.gamemode.load() == pumpkin_util::GameMode::Survival
                && player.living_entity.is_alive()))
}

fn commit_inventory_transfer(
    path: &std::path::Path,
    transfer: &Transfer,
    world: &World,
    server: &pumpkin_core::server::Server,
    storage: &mut dyn Storage,
) -> bool {
    let outcome = if transfer
        .edits
        .iter()
        .any(|edit| matches!(edit.target, Target::Archive(_)))
    {
        saved_data::commit_persisted_archive_transfer(
            path,
            transfer,
            &mut PublicationStorage {
                world,
                server,
                edits: &transfer.edits,
                inner: storage,
            },
        )
    } else {
        commit_with_publications(path, transfer, world, server, storage)
    };
    match outcome {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("catalogue transfer requires recovery")
        }
    }
}

fn settle_inventory<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    use crate::interaction::TransactionAccess;
    let Some((server, destination, remote)) = withdrawal_worlds::<REMOTE>(world, player) else {
        return false;
    };
    let requires_active_survival = target.charged_cells().is_some()
        || matches!(
            target,
            crate::containers::MenuTarget::RelayedCatalogue { .. }
        );
    // A block use lends a detached hand. Compare it before committing and
    // mirror the debit so the caller cannot restore the pre-transfer stack.
    let Ok(staged @ (TransactionAccess::Live | TransactionAccess::Block(_))) =
        crate::interaction::transaction_hand(player)
    else {
        return false;
    };
    let view = menu.and_then(|(menu, cursor)| {
        authorized_menu_transfer_view(player, menu, moved, player_end, &target)
            .map(|view| (view, cursor))
    });
    if menu.is_some() && view.is_none() {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_cursor(player, |save, live_cursor, _| {
            if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
                || !inventory_transfer_actor_current(
                    player,
                    &destination,
                    remote,
                    player_end,
                    requires_active_survival,
                )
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
            let destination_gate = if remote {
                Some(destination.try_entity_checkpoint()?)
            } else {
                None
            };
            let id = player.gameprofile.id;
            let mut image = Image::from_nbt(id, &save.nbt)?;
            if !same(live_cursor, &image.cursor)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            if catalogue_uses_carried_bucket(menu.is_some(), &target, &image) {
                return None;
            }
            let (mut slots, publications, cursor) =
                plan_menu_transfer(&destination, player, &image, moved, player_end)?;
            let prepared = prepare_transfer_slots(player, &image, &mut slots, device, &staged)?;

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

            if !commit_catalogue_peer(
                world,
                &server,
                &gate,
                (&destination, destination_gate.as_ref()),
                target,
                player_block_transfer(id, before, after, None),
                publications,
            ) {
                return None;
            }
            player.menu_checkpoint.store(metadata);
            *live_cursor = image.cursor;
            prepared.commit(&slots);
            for edit in &slots {
                staged.mirror(edit.slot, &edit.replacement);
            }
            Some(slots)
        });
    sync_give(player, result)
}

type WorldFence<'a, 'g> = (&'a World, Option<&'a tokio::sync::MutexGuard<'g, ()>>);

struct SplitCatalogueStorage<'a> {
    local_dimension: &'a str,
    remote_dimension: &'a str,
    local: &'a mut dyn Storage,
    remote: &'a mut dyn Storage,
}

impl SplitCatalogueStorage<'_> {
    fn for_target(&mut self, target: &Target) -> Result<&mut dyn Storage, ReplayError> {
        if matches!(target, Target::Player(_)) {
            return Ok(&mut *self.local);
        }
        let Target::Cell { dimension, .. } = target else {
            return Err(ReplayError::Unavailable);
        };
        if dimension == self.local_dimension {
            Ok(&mut *self.local)
        } else if dimension == self.remote_dimension {
            Ok(&mut *self.remote)
        } else {
            Err(ReplayError::Unavailable)
        }
    }
}

impl Storage for SplitCatalogueStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.for_target(target)?.read(target)
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        self.for_target(&edit.target)?.apply(edit)
    }

    fn finish(&mut self) -> Result<(), ReplayError> {
        let local = self.local.finish();
        local.and(self.remote.finish())
    }
}

fn commit_split_catalogue(
    (remote, remote_gate): (&World, &tokio::sync::MutexGuard<'_, ()>),
    (local, local_gate): WorldFence<'_, '_>,
    local_cells: &[menu_checkpoint::transfer::block::ContentEntitySettlement],
    remote_cells: menu_checkpoint::transfer::block::MixedDestination<'_>,
    mut transfer: Transfer,
) -> bool {
    use menu_checkpoint::transfer::block::{with_fenced_content, with_fenced_destination};
    let Some(local_gate) = local_gate else {
        return false;
    };
    with_fenced_content(
        local,
        local_gate,
        &[],
        local_cells,
        |server, local_dimension, _, _, here, local_storage| {
            with_fenced_destination(
                remote,
                remote_gate,
                &[],
                remote_cells,
                |_, remote_dimension, _, _, there, remote_storage| {
                    if local_dimension == remote_dimension {
                        return false;
                    }
                    transfer.edits.extend(here);
                    transfer.edits.extend(there);
                    commit_inventory_transfer(
                        &saved_data::world_save_path(remote),
                        &transfer,
                        remote,
                        server,
                        &mut SplitCatalogueStorage {
                            local_dimension,
                            remote_dimension,
                            local: local_storage,
                            remote: remote_storage,
                        },
                    )
                },
            )
            .is_some_and(|(paid, changes)| {
                debug_assert!(changes.is_empty());
                paid
            })
        },
    )
}

fn commit_catalogue_peer(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    destination: WorldFence<'_, '_>,
    target: crate::containers::MenuTarget<'_>,
    mut transfer: Transfer,
    publications: Vec<TransferEdit>,
) -> bool {
    use crate::containers::MenuTarget;
    use menu_checkpoint::transfer::block::{MixedDestination, with_fenced_destination};
    let split = match &target {
        MenuTarget::RelayedCatalogue { local, transit } => {
            Some((*local, MixedDestination::GuardedEntities(transit)))
        }
        MenuTarget::LinkedBucketCohort { local, remote } => {
            Some((*local, MixedDestination::Entities(remote)))
        }
        MenuTarget::LinkedDeviceSplit { local, remote } => {
            // The v18 boundary requires exactly two unchanged cells on each side.
            let peer = if remote.len() == 2 {
                MixedDestination::GuardedEntities(remote)
            } else {
                MixedDestination::Entities(remote)
            };
            Some((*local, peer))
        }
        _ => None,
    };
    if let Some((local, remote)) = split {
        return publications.is_empty()
            && commit_split_catalogue((world, gate), destination, local, remote, transfer);
    }
    let path = saved_data::world_save_path(world);
    let player_data = menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
    let local_guards = match &target {
        crate::containers::MenuTarget::LinkedDeviceCohort { local, .. }
        | crate::containers::MenuTarget::LinkedRegisteredBucket { local, .. } => Some(*local),
        _ => None,
    };
    let settle = || {
        crate::containers::settle_menu_transfer(
            world,
            server,
            gate,
            target,
            player_data,
            |cells, storage| {
                transfer.edits.extend(cells);
                transfer.edits.extend(publications);
                commit_inventory_transfer(&path, &transfer, world, server, storage)
            },
        )
    };
    let Some(local) = local_guards else {
        return settle();
    };
    let (destination, Some(gate)) = destination else {
        return false;
    };
    with_fenced_destination(
        destination,
        gate,
        &[],
        MixedDestination::GuardedEntities(local),
        |_, _, _, _, _, _| settle(),
    )
    .is_some_and(|(paid, changes)| {
        debug_assert!(changes.is_empty());
        paid
    })
}

fn replace_linked_paid_container(
    image: &Image,
    slot: Option<usize>,
    expected: &ItemStack,
    replacement: &ItemStack,
) -> Option<(Vec<Edit>, Vec<TransferEdit>, ItemStack)> {
    if let Some(slot) = slot {
        if !image.cursor.is_empty() || !same(image.slots.get(slot)?, expected) {
            return None;
        }
        Some((
            vec![Edit::new(slot, expected.clone(), replacement.clone())],
            Vec::new(),
            image.cursor.clone(),
        ))
    } else {
        same(&image.cursor, expected).then(|| (Vec::new(), Vec::new(), replacement.clone()))
    }
}

fn plan_menu_transfer(
    world: &World,
    player: &Player,
    image: &Image,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
) -> Option<(Vec<Edit>, Vec<TransferEdit>, ItemStack)> {
    use crate::containers::PlayerEnd;
    match player_end {
        PlayerEnd::Inventory | PlayerEnd::ExactInventory => {
            let overflow = matches!(player_end, PlayerEnd::Inventory);
            let (slots, publications) = plan_give(world, player, image, moved, overflow)?;
            Some((slots, publications, image.cursor.clone()))
        }
        PlayerEnd::PlayerBucket { carried } => {
            let (slots, publications) = plan_player_bucket(world, player, image, moved, *carried)?;
            Some((slots, publications, image.cursor.clone()))
        }
        PlayerEnd::LinkedBucketResult { quick, carried } => {
            let (slots, cursor) = plan_linked_bucket_result(image, moved, *quick, *carried)?;
            Some((slots, Vec::new(), cursor))
        }
        PlayerEnd::LinkedCarriedDeposit { slot, .. } => replace_linked_paid_container(
            image,
            *slot,
            moved,
            &ItemStack::new(1, &pumpkin_data::item::Item::BUCKET),
        ),
        PlayerEnd::LinkedFluidContainer {
            slot, replacement, ..
        } => replace_linked_paid_container(image, *slot, moved, replacement),
        PlayerEnd::Cursor => Some((
            Vec::new(),
            Vec::new(),
            native_cursor_credit(&image.cursor, moved)?,
        )),
        PlayerEnd::Result {
            into_inventory,
            remainders,
        } => {
            let cursor = if *into_inventory {
                image.cursor.clone()
            } else {
                native_cursor_credit(&image.cursor, moved)?
            };
            if remainders.is_empty() && !into_inventory {
                return Some((Vec::new(), Vec::new(), cursor));
            }
            let mut publications = Vec::new();
            let sources = remainders.iter().chain(into_inventory.then_some(moved));
            let slots = give_batch(image, sources, |source, count| {
                publications.push(player_drop(world, player, source.copy_with_count(count))?);
                Some(())
            })?;
            Some((slots, publications, cursor))
        }
        PlayerEnd::Deposit { slot, source } => {
            let remainder = match source.item_count.checked_sub(moved.item_count)? {
                0 => ItemStack::EMPTY.clone(),
                count => source.copy_with_count(count),
            };
            if let Some(slot) = slot {
                let edit = Edit::new(*slot, source.clone(), remainder);
                Some((vec![edit], Vec::new(), image.cursor.clone()))
            } else {
                same(&image.cursor, source).then_some((Vec::new(), Vec::new(), remainder))
            }
        }
    }
}

fn plan_linked_bucket_result(
    image: &Image,
    output: &ItemStack,
    quick: bool,
    carried: bool,
) -> Option<(Vec<Edit>, ItemStack)> {
    if !image.cursor.is_empty() || output.item_count != 1 {
        return None;
    }
    let plain = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
    let payer = (0..PlayerInventory::MAIN_SIZE)
        .chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
        .find(|&slot| {
            image.slots.get(slot).is_some_and(|stack| {
                !stack.is_empty() && stack.are_items_and_components_equal(&plain)
            })
        });
    if payer.is_some() != carried {
        return None;
    }
    let Some(payer) = payer else {
        if !quick {
            return Some((Vec::new(), output.clone()));
        }
        let target = image.slots[..PlayerInventory::MAIN_SIZE]
            .iter()
            .position(ItemStack::is_empty)?;
        return Some((
            vec![Edit::new(target, ItemStack::EMPTY.clone(), output.clone())],
            image.cursor.clone(),
        ));
    };
    let expected = image.slots.get(payer)?;
    let remaining = expected.item_count.checked_sub(1)?;
    let remainder = if remaining == 0 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(remaining)
    };
    if !quick {
        return Some((
            vec![Edit::new(payer, expected.clone(), remainder)],
            output.clone(),
        ));
    }
    // The one paid bucket frees its main slot before the first-empty search.
    // Never spill a Shift result or replace unrelated inventory on refusal.
    let target = image.slots[..PlayerInventory::MAIN_SIZE]
        .iter()
        .enumerate()
        .position(|(slot, stack)| stack.is_empty() || (slot == payer && remaining == 0))?;
    let edits = if target == payer {
        vec![Edit::new(payer, expected.clone(), output.clone())]
    } else {
        vec![
            Edit::new(payer, expected.clone(), remainder),
            Edit::new(target, image.slots[target].clone(), output.clone()),
        ]
    };
    Some((edits, ItemStack::EMPTY.clone()))
}

fn first_carried_bucket(image: &Image) -> Option<usize> {
    (0..PlayerInventory::MAIN_SIZE)
        .chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
        .find(|&slot| {
            image.slots.get(slot).is_some_and(|stack| {
                !stack.is_empty() && stack.item == &pumpkin_data::item::Item::BUCKET
            })
        })
}

fn plan_player_bucket(
    world: &World,
    player: &Player,
    image: &Image,
    output: &ItemStack,
    carried: bool,
) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
    match (carried, first_carried_bucket(image)) {
        (false, None) => plan_give(world, player, image, output, true),
        (true, Some(slot)) => {
            // The same placement order as native Item.use, with the paid slot
            // already debited. Do not mutate the transaction's original image.
            let expected = &image.slots[slot];
            let mut trial = Image {
                player: image.player,
                revision: image.revision,
                selected: image.selected,
                slots: image.slots.clone(),
                cursor: image.cursor.clone(),
                paid_grid: image.paid_grid.clone(),
            };
            let (edits, remaining) =
                plan_ordinary_hand_exchange(&mut trial, slot, expected, output, false)?;
            let publications = if remaining == 0 {
                Vec::new()
            } else {
                vec![player_drop(
                    world,
                    player,
                    output.copy_with_count(remaining),
                )?]
            };
            Some((edits, publications))
        }
        _ => None,
    }
}

fn withdrawal_worlds<const REMOTE: bool>(
    source: &World,
    player: &Player,
) -> Option<(
    std::sync::Arc<pumpkin_core::server::Server>,
    std::sync::Arc<World>,
    bool,
)> {
    if player.get_entity().is_removed() || saved_data::external_checkpoint().is_some() {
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
    SeatedActor(&'a RiderEdit<'a>),
    MountedHand(&'a mounted_hand::Witness),
    Mob,
    ManagedMob(managed_mob::Admission<'a>),
    ReplaceVillager(managed_mob::Admission<'a>, &'a Entity, &'a NbtCompound),
    RemoveRoot(&'a NbtCompound),
}

impl<'a> PayloadKind<'a> {
    const fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Actor | Self::ActorRider(_) | Self::SeatedActor(_) => {
                ("native_actor", "native_actor_data")
            }
            Self::Mob
            | Self::MountedHand(_)
            | Self::ManagedMob(_)
            | Self::ReplaceVillager(..)
            | Self::RemoveRoot(_) => ("mob", "state"),
        }
    }

    const fn registered_kind(self) -> Option<&'static str> {
        match self {
            Self::MountedHand(witness) => Some(witness.kind),
            Self::ManagedMob(admission) | Self::ReplaceVillager(admission, ..) => {
                Some(admission.kind)
            }
            Self::Actor
            | Self::ActorRider(_)
            | Self::SeatedActor(_)
            | Self::Mob
            | Self::RemoveRoot(_) => None,
        }
    }

    const fn rider(self) -> Option<(&'a RiderEdit<'a>, Self)> {
        match self {
            Self::ActorRider(edit) => Some((edit, Self::Mob)),
            Self::SeatedActor(edit) => Some((edit, Self::Actor)),
            _ => None,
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
    if matches!(kind, PayloadKind::SeatedActor(_)) {
        // The display is the persisted root, not an actor or an inventory
        // provider. It opts into this exact bound-hand leaf operation only.
        return payload.is_none()
            && edits.is_empty()
            && saved
                .get_compound("moddedmc:stationary_seat")
                .is_some_and(|seat| {
                    seat.get_string("support_tag").is_some()
                        && seat.get_bool("allow_actor_pickup") == Some(true)
                });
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
    projected_player_checkpoint(player, prepared, save, slots, path, None)
}

fn projected_player_checkpoint(
    player: &Player,
    prepared: &Prepared<'_>,
    save: &MenuSave<'_>,
    slots: &[Edit],
    path: std::path::PathBuf,
    cursor: Option<(&ItemStack, &ItemStack)>,
) -> Option<(ExternalCheckpoint, (i64, [u8; 32]))> {
    let mut image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
    if !prepared.matches_image(&image) || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
    {
        return None;
    }
    let (before, after) = player_slot_images(&mut image, slots, cursor)?;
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

fn player_slot_images(
    image: &mut Image,
    slots: &[Edit],
    cursor: Option<(&ItemStack, &ItemStack)>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    if cursor.is_some_and(|(expected, _)| !same(&image.cursor, expected)) {
        return None;
    }
    let before = image.encode()?;
    apply_archive_slot_edits(image, slots)?;
    if let Some((_, replacement)) = cursor {
        image.cursor = replacement.clone();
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
        crate::lock(actor.passengers())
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
    let owner = match kind {
        PayloadKind::MountedHand(witness) => witness.root(),
        _ => actor,
    };
    let _mutation = owner.try_checkpoint_mutation()?;
    if owner.is_removed()
        || !std::ptr::eq(world, owner.world.load().as_ref())
        || owner.get_vehicle().is_some()
        || matches!(kind, PayloadKind::ManagedMob(guard) | PayloadKind::ReplaceVillager(guard, ..)
            if !guard.matches(actor))
    {
        return None;
    }
    let riders = serialized_passengers(owner)?;
    let _rider_mutations = riders
        .iter()
        .map(|(_, rider)| rider.get_entity().try_checkpoint_mutation())
        .collect::<Option<Vec<_>>>()?;
    let current_riders = serialized_passengers(owner)?;
    if riders.len() != current_riders.len()
        || !riders.iter().zip(&current_riders).all(
            |((parent, rider), (current_parent, current))| {
                parent == current_parent && std::sync::Arc::ptr_eq(rider, current)
            },
        )
    {
        return None;
    }
    if let PayloadKind::MountedHand(witness) = kind
        && !witness.unchanged(world)
    {
        return None;
    }
    let id = owner.entity_uuid;
    let pos = owner.chunk_pos.load();
    let rider = if let Some((edit, rider_kind)) = kind.rider() {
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
        Some((edit, rider_kind))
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
        let unique = |entity: &Entity| -> Option<()> {
            let (live, dormant) = candidate.entity_uuid_locations(entity.entity_uuid)?;
            (dormant.is_empty()
                && if std::ptr::eq(world, candidate.as_ref()) {
                    live.as_slice() == [entity.chunk_pos.load()]
                } else {
                    live.is_empty()
                })
            .then_some(())
        };
        unique(owner)?;
        if matches!(kind, PayloadKind::MountedHand(_)) {
            for (_, object) in &riders {
                unique(object.get_entity())?;
            }
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let mounted_leaf = if let PayloadKind::MountedHand(witness) = kind {
        Some(witness.leaf_path(world, &record)?)
    } else {
        None
    };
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
        actor.custom_data(),
        kind,
        player.map(|player| player.inventory().as_ref()),
        slots,
        payload.as_ref(),
        &edits,
        || actor.is_removed(),
    )?;
    let rider_state = if let Some((edit, rider_kind)) = rider {
        let current = edit.rider.custom_data().try_lock().ok()?;
        if !actor_matches(&current, rider_kind, Some(&edit.state), &[]) {
            return None;
        }
        let mut next = current.clone();
        commit_actor(&mut next, rider_kind, Some(edit.state.clone()), Vec::new());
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
    let retire = matches!(kind, PayloadKind::RemoveRoot(_));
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
        let mut after_record = if let Some(leaf) = &mounted_leaf {
            mounted_hand::edit_record(&record, leaf, actor.entity_uuid, &saved, &replacement)?
        } else if let Some((id, current, next)) = &rider_state {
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
        if retire {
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
/// Only complete, native-canonical count-one chest equipment (or empty).
fn stand_chest_preimage(raw: Str) -> Option<ItemStack> {
    if raw.len == 0 {
        Some(ItemStack::EMPTY.clone())
    } else {
        crate::stacks::read_exact_stack(raw)
            .filter(|stack| !stack.is_empty() && stack.item_count == 1)
    }
}

/// Require the entire flushed native equipment compound to agree with the
/// locked live equipment. Then alter only the selected physical chest field.
fn stand_chest_record_after(
    record: &NbtCompound,
    equipment: &EntityEquipment,
    expected: &ItemStack,
    replacement: &ItemStack,
) -> Option<NbtCompound> {
    use pumpkin_data::data_component_impl::EquipmentSlot;
    if record.get_string("id") != Some("minecraft:armor_stand")
        || !same(&equipment.get(&EquipmentSlot::CHEST), expected)
    {
        return None;
    }
    let mut current = NbtCompound::new();
    for (slot, stack) in &equipment.equipment {
        if let Some(stack) = stack.to_nbt() {
            current.put_compound(slot.to_name(), stack);
        }
    }
    let saved = record.get_compound("equipment");
    if (record.get("equipment").is_some() && saved.is_none())
        || saved.map_or(!current.child_tags.is_empty(), |saved| *saved != current)
    {
        return None;
    }
    let chest = EquipmentSlot::CHEST.to_name();
    if let Some(stack) = replacement.to_nbt() {
        current.put_compound(chest, stack);
    } else {
        current.child_tags.remove(chest.as_ref());
    }
    let mut after = record.clone();
    if current.child_tags.is_empty() {
        after.child_tags.remove("equipment");
    } else {
        after.put_compound("equipment", current);
    }
    Some(after)
}

fn stand_chest_exchange_live(
    world: &World,
    player: &Player,
    stand: &pumpkin_core::entity::decoration::armor_stand::ArmorStandEntity,
    hand: crate::interaction::TransactionHand,
) -> bool {
    use pumpkin_data::entity::EntityPose;
    let actor = stand.get_entity();
    !player.is_spectator()
        && player.get_entity().is_alive()
        && !player.get_entity().is_removed()
        && player.get_entity().pose.load() != EntityPose::Crouching
        && std::ptr::eq(world, player.world().as_ref())
        && std::ptr::eq(world, actor.world.load().as_ref())
        && actor.is_alive()
        && !actor.is_removed()
        && !stand.is_marker()
        && !actor.has_vehicle()
        && !actor.has_passengers()
        && PlayerInventory::is_valid_hotbar_index(hand.slot)
        && hand.matches(player, hand.slot, ItemStack::EMPTY)
}

/// Exact registered-owner chest exchange. The actual hand frame and player
/// selection are checked again inside the same save fence. The two inverse
/// physical afterimages are derived here, not supplied by mod code.
pub fn armor_stand_chest_swap(
    world: &World,
    player: &Player,
    stand: &pumpkin_core::entity::decoration::armor_stand::ArmorStandEntity,
    owner: usize,
    hand: crate::interaction::TransactionHand,
    expected_player: Str,
    expected_stand: Str,
) -> bool {
    use pumpkin_data::data_component_impl::EquipmentSlot;
    let (Some(wearer), Some(other), Some(server), Some(living)) = (
        stand_chest_preimage(expected_player),
        stand_chest_preimage(expected_stand),
        world.server.upgrade(),
        stand.get_living_entity(),
    ) else {
        return false;
    };
    if same(&wearer, &other)
        || ![&wearer, &other].iter().any(|stack| {
            !stack.is_empty() && crate::content::owns_content_item(owner, stack.item.id)
        })
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let actor = stand.get_entity();
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let gate = world.try_entity_checkpoint()?;
            let _mutation = actor.try_checkpoint_mutation()?;
            if !stand_chest_exchange_live(world, player, stand, hand) {
                return None;
            }
            let (mut storage, record) = entity::checkpoint_root(&server, world, &gate, actor)?;
            let chest = player
                .inventory()
                .equipment_slot_index(&EquipmentSlot::CHEST)?;
            let edits = [
                Edit {
                    slot: chest,
                    expected: wearer.clone(),
                    replacement: other.clone(),
                },
                Edit {
                    slot: hand.slot,
                    expected: ItemStack::EMPTY.clone(),
                    replacement: ItemStack::EMPTY.clone(),
                },
                Edit {
                    slot: PlayerInventory::OFF_HAND_SLOT,
                    expected: ItemStack::EMPTY.clone(),
                    replacement: ItemStack::EMPTY.clone(),
                },
            ];
            let prepared = prepare(player.inventory(), &edits)?;
            // Hold the native stand gear across the decision: ordinary stand
            // equipment clicks also take this same lock.
            let mut gear = living.entity_equipment.try_lock().ok()?;
            let after_record = stand_chest_record_after(&record, &gear, &other, &wearer)?;
            let path = saved_data::world_save_path(world);
            let root = &world.level.level_folder.root_folder;
            if server.player_data_storage.save_root()? != root {
                return None;
            }
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, &edits, path.clone())?;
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
            let transfer = Transfer {
                id: Uuid::new_v4(),
                edits: vec![
                    actor_entity_edit(&storage.dimension, &record, &after_record)?,
                    TransferEdit {
                        target: Target::Player(checkpoint.player),
                        before: Some(checkpoint.before),
                        after: Some(checkpoint.after),
                    },
                ],
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            // Publication is only after one durable decision. Both live
            // afterimages are the exact inverse of their verified preimages.
            gear.put(&EquipmentSlot::CHEST, wearer.clone());
            drop(gear);
            prepared.commit(&edits);
            player.menu_checkpoint.store(metadata);
            hand.mirror(hand.slot, ItemStack::EMPTY);
            Some(chest)
        });
    let Some(chest) = result else {
        return false;
    };
    living.send_equipment_changes(&[(EquipmentSlot::CHEST, wearer)]);
    player.sync_hand_slot(chest, other);
    true
}

#[test]
fn stand_chest_record_replaces_only_exact_native_equipment() -> Result<(), &'static str> {
    use pumpkin_data::{data_component_impl::EquipmentSlot, item::Item};
    let mut gear = EntityEquipment::new();
    let old = ItemStack::new(1, &Item::IRON_CHESTPLATE);
    let next = ItemStack::new(1, &Item::DIAMOND_CHESTPLATE);
    let boots = ItemStack::new(1, &Item::IRON_BOOTS);
    gear.put(&EquipmentSlot::CHEST, old.clone());
    gear.put(&EquipmentSlot::FEET, boots.clone());
    let mut record = NbtCompound::new();
    record.put_string("id", "minecraft:armor_stand".to_owned());
    record.put_int("DisabledSlots", 31);
    let mut equipped = NbtCompound::new();
    equipped.put_compound(
        EquipmentSlot::CHEST.to_name(),
        old.to_nbt().ok_or("old chest image")?,
    );
    equipped.put_compound(
        EquipmentSlot::FEET.to_name(),
        boots.to_nbt().ok_or("old boots image")?,
    );
    record.put_compound("equipment", equipped);
    let after =
        stand_chest_record_after(&record, &gear, &old, &next).ok_or("exact stand replacement")?;
    assert_eq!(after.get_int("DisabledSlots"), Some(31));
    let equipped = after
        .get_compound("equipment")
        .ok_or("stand equipment image")?;
    assert_eq!(
        equipped.get_compound(EquipmentSlot::CHEST.to_name()),
        next.to_nbt().as_ref()
    );
    assert_eq!(
        equipped.get_compound(EquipmentSlot::FEET.to_name()),
        boots.to_nbt().as_ref()
    );
    assert!(stand_chest_record_after(&record, &gear, &next, &old).is_none());
    gear.put(&EquipmentSlot::FEET, ItemStack::EMPTY.clone());
    assert!(stand_chest_record_after(&record, &gear, &old, &next).is_none());
    Ok(())
}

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
    let mounted = if matches!(kind, PayloadKind::Mob) && actor.has_vehicle() {
        let Some(witness) = mounted_hand::Witness::capture(world, target) else {
            return false;
        };
        Some(witness)
    } else {
        None
    };
    let kind = mounted.as_ref().map_or(kind, PayloadKind::MountedHand);
    let seated_pickup = matches!(kind, PayloadKind::Actor)
        && edit.expected.is_empty()
        && !edit.replacement.is_empty()
        && edit.replacement.item_count == 1;
    let carrier = seated_pickup
        .then(|| actor.get_vehicle())
        .flatten()
        .filter(|vehicle| vehicle.cast_any().is::<ItemDisplayEntity>());
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
                || !staged.matches(player, edit.slot, &edit.expected)
            {
                return None;
            }
            let nested = carrier.as_ref().map(|_| RiderEdit {
                rider: actor,
                state: payload.clone(),
            });
            // A seated native actor is still part of its display's saved
            // Passengers tree. Compare that exact leaf and the paid hand in
            // one decision; a rejected click does not dismount it first.
            let (root, mode, root_payload) = match (carrier.as_ref(), nested.as_ref()) {
                (Some(carrier), Some(nested)) => {
                    (carrier.get_entity(), PayloadKind::SeatedActor(nested), None)
                }
                _ => (actor, kind, Some(payload)),
            };
            durable_actor_compare(
                world,
                root,
                mode,
                Some(player),
                std::slice::from_ref(&edit),
                root_payload,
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

#[derive(Clone, Copy)]
pub enum CaptureDestination {
    Inventory(Option<crate::interaction::TransactionHand>),
    Container(crate::interaction::TransactionHand),
}

impl CaptureDestination {
    const fn hand(self) -> Option<crate::interaction::TransactionHand> {
        match self {
            Self::Inventory(hand) => hand,
            Self::Container(hand) => Some(hand),
        }
    }

    fn plan(
        self,
        world: &World,
        player: &Player,
        image: Image,
        filled: ItemStack,
    ) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
        let slot = match self {
            Self::Inventory(_) => capture_slot(&image.slots, usize::from(image.selected))?,
            Self::Container(hand) => hand.slot,
        };
        let expected = image.slots.get(slot)?.clone();
        if matches!(self, Self::Container(_)) {
            if expected.is_empty() {
                return None;
            }
            if expected.item_count > 1 {
                let replacement = expected.copy_with_count(expected.item_count - 1);
                let edit = Edit {
                    slot,
                    expected,
                    replacement,
                };
                return mob_hand_edits(world, player, image, edit, &filled);
            }
        }
        Some((
            vec![Edit {
                slot,
                expected,
                replacement: filled,
            }],
            Vec::new(),
        ))
    }
}

pub fn capture_callback_mob(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    destination: CaptureDestination,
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
            if let Some(hand) = destination.hand()
                && !hand.matches(player, hand.slot, image.slots.get(hand.slot)?)
            {
                return None;
            }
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
            let filled =
                encode(&bytes).filter(|stack| stack.item_count == 1 && !stack.is_empty())?;
            let (edits, publications) = destination.plan(world, player, image, filled)?;
            let prepared = prepare(player.inventory(), &edits)?;
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, &edits, path.clone())?;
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
            let mut transfer = capture_transfer(
                &record,
                &storage.dimension,
                menu_checkpoint::transfer::block::player_participant(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                ),
            )?;
            transfer.edits.extend(publications);
            let mut storage = PublicationStorage {
                world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            if let Some(hand) = destination.hand() {
                for edit in &edits {
                    hand.mirror(edit.slot, &edit.replacement);
                }
            }
            actor
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
            drop(mutation);
            Some(edits)
        });
    if result.is_some() {
        actor.remove();
    }
    sync_give(player, result)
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
    let edits = vec![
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
    ];
    place_from_click(player, hands, hit, face, &source, edits)
}

pub fn deposit_from_hand(
    world: &World,
    player: &Player,
    hands: crate::interaction::ItemHands,
    position: abi::Pos,
    face: u8,
    deposit: &abi::StoredItemInsert,
    hand: Edit,
) -> bool {
    let (Some(server), Some(expected), Some(offered)) = (
        world.server.upgrade(),
        parse_stack(deposit.expected),
        crate::stacks::read_exact_stack(deposit.offered),
    ) else {
        return false;
    };
    if offered.is_empty() || offered.item_count > offered.get_max_stack_size() {
        return false;
    }
    let storage = &server.player_data_storage;
    let slots = [hand];
    let result = storage.with_transfer_save(player, |save| {
        let gate = world.try_entity_checkpoint()?;
        let prepared = prepare(player.inventory(), &slots)?;
        let (checkpoint, marker) = direct_player_checkpoint(
            player,
            &prepared,
            save,
            &slots,
            saved_data::world_save_path(world),
        )?;
        storage
            .save_menu_preimage(
                &checkpoint.player,
                checkpoint.before_order,
                checkpoint.before_nbt,
            )
            .ok()?;
        let source = TransferEdit {
            target: Target::Player(checkpoint.player),
            before: Some(checkpoint.before),
            after: Some(checkpoint.after),
        };
        if !crate::containers::insert_from(
            world,
            &server,
            &gate,
            position,
            face,
            Some((deposit.slot, expected)),
            &offered,
            source,
            &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
        ) {
            return None;
        }
        player.menu_checkpoint.store(marker);
        prepared.commit(&slots);
        hands.mirror(slots[0].slot, &slots[0].replacement);
        Some(())
    });
    result.is_some()
}

pub fn place_from_click(
    player: &Arc<Player>,
    hands: crate::interaction::ItemHands,
    hit: &pumpkin_protocol::java::server::play::SUseItemOn,
    face: pumpkin_data::BlockDirection,
    source: &ItemStack,
    edits: Vec<Edit>,
) -> bool {
    let mut edits = Some(edits);
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    server
        .block_registry
        .place_player_block_journaled(player, source, hit, face, &mut |cells| {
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

fn settle_player_cells(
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

fn settle_player_cells_with_access(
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

/// Match both physical hands and derive the one-unit counterpart debit under the
/// existing inventory locks. Creative still compares the exact both-hand image.
pub fn consume_other_mob_hand(
    player: &Player,
    clicked_slot: usize,
    clicked: &ItemStack,
    opposite_slot: usize,
    expected: Str,
    creative: bool,
) -> Option<ItemStack> {
    let before = parse_stack(expected)?;
    if before.is_empty() || clicked_slot == opposite_slot {
        return None;
    }
    let mut replacement = before.clone();
    replacement.decrement(1);
    let clicks = [
        Edit {
            slot: clicked_slot,
            expected: clicked.clone(),
            replacement: clicked.clone(),
        },
        Edit {
            slot: opposite_slot,
            expected: before,
            replacement: replacement.clone(),
        },
    ];
    let prepared = prepare(player.inventory(), &clicks)?;
    if creative {
        return Some(clicks[1].expected.clone());
    }
    prepared.commit(&clicks[1..]);
    Some(replacement)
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
    // The exact ordinary accepted single equipped-slot compare is the only
    // renewal authority while the same registered carried-item tick is live.
    // Neither an archive/block transaction nor another thread's observed
    // before/after diff may replace the paid WornCargo owner.
    if armor
        && entity.is_null()
        && drop.is_none()
        && matches!(&staged, crate::interaction::TransactionAccess::Live)
        && let [edit] = edits.as_slice()
        && edit.slot == 38
        && !same(&edit.expected, &edit.replacement)
    {
        crate::inventory_menu::worn_cargo_session::accepted_owner_tick_edit(
            player,
            &edit.expected,
            &edit.replacement,
        );
    }
    sync_slot_edits(player, edits);
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod contact_tests {
    use super::*;
    use pumpkin_data::item::Item;

    fn stack(count: u8) -> ItemStack {
        ItemStack::new(count, &Item::DIAMOND)
    }

    #[test]
    fn menu_journal_compares_both_preimages_and_advances_one_revision() {
        let mut image = Image {
            player: Uuid::new_v4(),
            selected: 1,
            revision: 11,
            cursor: stack(3),
            slots: vec![ItemStack::EMPTY.clone(); 41],
            paid_grid: Vec::new(),
        };
        image.slots[1] = stack(5);
        let slots = [Edit::new(1, stack(5), stack(4))];
        let cursor = Some((&stack(3), &stack(4)));
        assert!(player_slot_images(&mut image, &slots, Some((&stack(2), &stack(4)))).is_none());
        assert!(
            player_slot_images(&mut image, &[Edit::new(1, stack(6), stack(4))], cursor).is_none()
        );
        let (before, after) = player_slot_images(&mut image, &slots, cursor).unwrap();
        let before = Image::decode(image.player, &before).unwrap();
        let after = Image::decode(image.player, &after).unwrap();
        assert_eq!(
            (
                before.revision,
                before.cursor.item_count,
                before.slots[1].item_count
            ),
            (11, 3, 5)
        );
        assert_eq!(
            (
                after.revision,
                after.cursor.item_count,
                after.slots[1].item_count
            ),
            (12, 4, 4)
        );
    }

    #[test]
    fn result_batch_coalesces_shared_slots_and_spills_only_the_unpaid_remainder() {
        let mut image = Image {
            player: Uuid::new_v4(),
            selected: 1,
            revision: 0,
            cursor: ItemStack::EMPTY.clone(),
            slots: vec![ItemStack::new(64, &Item::PAPER); 41],
            paid_grid: Vec::new(),
        };
        image.slots[1] = stack(61);
        image.slots[PlayerInventory::OFF_HAND_SLOT] = stack(63);
        let inputs = [stack(2), stack(4)];
        let mut excess = Vec::new();
        let edits = give_batch(&image, &inputs, |_, count| {
            excess.push(count);
            Some(())
        })
        .unwrap();
        assert_eq!(excess, [2]);
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].slot, 1);
        assert_eq!(edits[0].expected.item_count, 61);
        assert_eq!(edits[0].replacement.item_count, 64);
        assert_eq!(edits[1].slot, PlayerInventory::OFF_HAND_SLOT);
        assert_eq!(edits[1].replacement.item_count, 64);
        assert!(give_batch(&image, &inputs, |_, _| None).is_none());
        assert_eq!(image.slots[1].item_count, 61);
        assert!(native_cursor_credit(&stack(61), &stack(4)).is_none());
        assert!(native_cursor_credit(&image.slots[0], &stack(1)).is_none());
    }

    #[test]
    fn linked_bucket_requires_room_after_payment_and_keeps_the_other_hand() {
        let plain = |count| ItemStack::new(count, &Item::BUCKET);
        let filled = ItemStack::new(1, &Item::WATER_BUCKET);
        let offhand = PlayerInventory::OFF_HAND_SLOT;
        let mut image = Image {
            player: Uuid::new_v4(),
            selected: 0,
            revision: 0,
            cursor: ItemStack::EMPTY.clone(),
            slots: vec![stack(1); 41],
            paid_grid: Vec::new(),
        };
        image.slots[1] = plain(2);
        image.slots[offhand] = plain(1);

        assert!(plan_linked_bucket_result(&image, &filled, true, true).is_none());
        let (edits, cursor) = plan_linked_bucket_result(&image, &filled, false, true).unwrap();
        assert_eq!(edits.len(), 1);
        let paid = &edits[0];
        assert_eq!(paid.slot, 1);
        assert_eq!(paid.expected.item_count, 2);
        assert_eq!(paid.replacement.item_count, 1);
        assert!(same(&cursor, &filled));

        image.slots[1] = plain(1);
        let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, true).unwrap();
        assert_eq!(edits.len(), 1);
        let paid_and_replaced = &edits[0];
        assert_eq!(paid_and_replaced.slot, 1);
        assert!(same(&paid_and_replaced.replacement, &filled));
        assert!(cursor.is_empty());

        image.slots[1] = stack(1);
        image.slots[17] = ItemStack::EMPTY.clone();
        let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, true).unwrap();
        assert_eq!(
            edits.iter().map(|edit| edit.slot).collect::<Vec<_>>(),
            [offhand, 17]
        );
        assert!(edits[0].replacement.is_empty());
        assert!(same(&edits[1].replacement, &filled));
        assert!(cursor.is_empty());
        image.cursor = stack(1);
        assert!(plan_linked_bucket_result(&image, &filled, false, true).is_none());
    }

    #[test]
    fn linked_network_bucket_never_displaces_carried_payment_or_spills() {
        let filled = ItemStack::new(1, &Item::WATER_BUCKET);
        let empty = ItemStack::new(1, &Item::BUCKET);
        let offhand = PlayerInventory::OFF_HAND_SLOT;
        let mut image = Image {
            player: Uuid::new_v4(),
            selected: 0,
            revision: 0,
            cursor: ItemStack::EMPTY.clone(),
            slots: vec![stack(1); 41],
            paid_grid: Vec::new(),
        };
        assert!(plan_linked_bucket_result(&image, &filled, true, false).is_none());
        let (edits, cursor) = plan_linked_bucket_result(&image, &filled, false, false).unwrap();
        assert!(edits.is_empty());
        assert!(same(&cursor, &filled));

        image.slots[7] = ItemStack::EMPTY.clone();
        let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, false).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].slot, 7);
        assert!(edits[0].expected.is_empty());
        assert!(same(&edits[0].replacement, &filled));
        assert!(cursor.is_empty());

        image.slots[offhand] = empty;
        assert!(plan_linked_bucket_result(&image, &filled, true, false).is_none());
        assert!(plan_linked_bucket_result(&image, &filled, false, false).is_none());
        assert!(plan_linked_bucket_result(&image, &filled, false, true).is_some());
        image.slots[offhand] = ItemStack::EMPTY.clone();
        image.cursor = stack(1);
        assert!(plan_linked_bucket_result(&image, &filled, false, false).is_none());
    }

    #[test]
    fn transfer_device_cannot_overwrite_delivery_or_change_stack_identity() {
        let mut slots = vec![Edit::new(2, stack(1), stack(5))];
        assert!(append_device(&mut slots, Edit::new(2, stack(1), stack(1))).is_none());
        assert!(append_device(&mut slots, Edit::new(3, stack(2), stack(1))).is_none());
        let other = ItemStack::new(1, &Item::EMERALD);
        assert!(append_device(&mut slots, Edit::new(3, stack(1), other)).is_none());
        assert!(append_device(&mut slots, Edit::new(3, stack(1), stack(1))).is_some());
        assert_eq!(slots.len(), 2);
    }

    #[test]
    fn contact_debit_keeps_exact_never_pickup_record_and_rejects_stale_input() {
        let id = Uuid::new_v4();
        let before = stack(5);
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".to_owned());
        record.put_short("PickupDelay", i16::MAX);
        record.put_int("Age", 37);
        record.put_compound("Item", before.to_nbt().unwrap());
        assert!(debit_record(&record, id, &before, &stack(2), false).is_err());
        assert!(debit_record(&record, id, &before, &stack(2), true).is_err());
        let debit = |expected: &ItemStack, remaining: &ItemStack| {
            debit_record_with_policy(&record, id, expected, remaining, PickupDelayPolicy::Contact)
        };
        let mut expected = record.clone();
        expected.put_compound("Item", stack(2).to_nbt().unwrap());
        assert_eq!(debit(&before, &stack(2)), Ok(Some(expected)));
        assert_eq!(debit(&before, ItemStack::EMPTY), Ok(None));
        assert!(debit(&stack(4), &stack(2)).is_err());
        assert!(debit(&before, &stack(6)).is_err());
        assert!(
            debit_record_with_policy(
                &record,
                Uuid::new_v4(),
                &before,
                &stack(2),
                PickupDelayPolicy::Contact,
            )
            .is_err()
        );
        record.child_tags.remove("PickupDelay");
        assert!(
            debit_record_with_policy(&record, id, &before, &stack(2), PickupDelayPolicy::Contact,)
                .is_err()
        );
    }
}
