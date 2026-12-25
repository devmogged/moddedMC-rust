//! Exact native inventory deltas paired with registered content entity edits.
use super::{
    Handler,
    archive_insert::{self, NativeStorage, insert_delta, insert_trial, items, supported},
};
use crate::{
    content::{block_pos, world},
    menu_checkpoint::transfer::{
        Edit, ReplayError, Storage, Target, Transfer,
        block::{
            ContentEntitySettlement, MixedDestination, decode_guard, decode_participant, wait,
            with_mixed_content, with_mixed_destination,
        },
        entity::{self as records, LiveEntityStorage},
    },
    saved_data::{self, TransferOutcome},
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, NO_FACE, Pos, Str, WorldRef};
use pumpkin_core::{
    block::{HopperTransferArgs, entities::BlockEntity, registry::JournaledPlacementCell},
    entity::EntityBase,
    server::Server,
    world::{BlockCellCheckpoint, World},
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId,
    block_properties::{BlockProperties, ChestLikeProperties},
    item_stack::ItemStack,
};
use pumpkin_inventory::player::player_inventory::PlayerInventory;
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::level::SyncChunk;
use std::sync::Arc;

pub mod adjacent;
pub mod batch;
mod linked;
pub use linked::shared_server as linked_world_server;
pub use linked::{
    LINKED_ITEM_ACTIONS, LINKED_ITEM_ACTIONS_V2, LINKED_ITEM_TRANSFER, LINKED_OVERFLOW_DEBIT,
};

pub static MIXED_ITEM_TRANSFER: abi::MixedItemTransferV1 = abi::MixedItemTransferV1 {
    size: size_of::<abi::MixedItemTransferV1>(),
    compare: compare::<1, false>,
};

// Version 2 extends admission and has the same table layout as version 1.
pub static MIXED_ITEM_TRANSFER_V2: abi::MixedItemTransferV2 = abi::MixedItemTransferV2 {
    size: size_of::<abi::MixedItemTransferV2>(),
    compare: compare::<2, false>,
};

pub static MIXED_ITEM_TRANSFER_V3: abi::MixedItemTransferV3 = abi::MixedItemTransferV3 {
    size: size_of::<abi::MixedItemTransferV3>(),
    compare: compare::<3, false>,
};

pub static GUARDED_ARCHIVE_DEBIT: abi::GuardedItemDebitV2 = abi::GuardedItemDebitV2 {
    base: abi::GuardedItemDebitV1 {
        size: size_of::<abi::GuardedItemDebitV2>(),
        compare: compare::<2, true>,
    },
    compare_archive: compare_archive_debit,
};

pub static GUARDED_ITEM_DEBIT: abi::GuardedItemDebitV1 = abi::GuardedItemDebitV1 {
    size: size_of::<abi::GuardedItemDebitV1>(),
    compare: compare::<2, true>,
};

pub static GUARDED_ARCHIVE_TRANSFER: abi::GuardedArchiveTransferV1 =
    abi::GuardedArchiveTransferV1 {
        size: size_of::<abi::GuardedArchiveTransferV1>(),
        compare: compare_archive,
    };

pub static GUARDED_ARCHIVE_TRANSFER_V2: abi::GuardedArchiveTransferV2 =
    abi::GuardedArchiveTransferV2 {
        base: abi::GuardedArchiveTransferV1 {
            size: size_of::<abi::GuardedArchiveTransferV2>(),
            compare: compare_archive,
        },
        compare_pair: compare_archive_pair,
    };

pub static GUARDED_ARCHIVE_TRANSFER_V3: abi::GuardedArchiveTransferV3 =
    abi::GuardedArchiveTransferV3 {
        base: abi::GuardedArchiveTransferV2 {
            base: abi::GuardedArchiveTransferV1 {
                size: size_of::<abi::GuardedArchiveTransferV3>(),
                compare: compare_archive,
            },
            compare_pair: compare_archive_pair,
        },
        can_wear: can_wear_raw_tool,
        wear: compare_archive_wear,
    };

struct EntityContentStorage<'a, 'w, 'g> {
    entity: LiveEntityStorage<'w, 'g>,
    content: &'a mut dyn Storage,
}

impl Storage for EntityContentStorage<'_, '_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if *target == Target::Entity(self.entity.id) {
            self.entity.read(target)
        } else {
            self.content.read(target)
        }
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target == Target::Entity(self.entity.id) {
            self.entity.apply(edit)
        } else {
            self.content.apply(edit)
        }
    }
}

pub fn into_hopper_entity(
    args: &HopperTransferArgs<'_>,
    destination: &dyn EntityBase,
    source: ContentEntitySettlement,
) -> bool {
    let actor = destination.get_entity();
    let world = args.world;
    let Some(inventory) = destination.checkpoint_container_inventory() else {
        return false;
    };
    let handler = Handler {
        container: inventory,
        side: None,
    };
    let committed = with_mixed_content(
        world,
        &[],
        &[source],
        |server, dimension, gate, _, edits, content| {
            let Some(_mutation) = actor.try_checkpoint_mutation() else {
                return false;
            };
            let pos = actor.pos.load();
            if actor.is_removed()
                || actor.has_vehicle()
                || BlockPos::floored(pos.x, pos.y + 1.5, pos.z) != args.position
                || !std::ptr::eq(world, actor.world.load().as_ref())
                || actor.entity_type.id != pumpkin_data::entity::EntityType::HOPPER_MINECART.id
            {
                return false;
            }
            let Some((entity, record)) = records::checkpoint_root(server, world, gate, actor)
            else {
                return false;
            };
            let Some(saved_items) = record.get_list("Items") else {
                return false;
            };
            let Some(before) = records::encode(dimension, entity.id, &record) else {
                return false;
            };
            let mut storage = EntityContentStorage { entity, content };
            handler
                .container
                .try_update_inventory(&mut |current, trial| {
                    if saved_items != items(current).as_slice()
                        || !insert_delta(
                            &handler,
                            args.hopper_slot,
                            args.expected,
                            args.item,
                            current,
                            trial,
                            false,
                        )
                    {
                        return false;
                    }
                    let mut next = record.clone();
                    next.put("Items", NbtTag::List(items(trial)));
                    let id = storage.entity.id;
                    let Some(after) = records::encode(dimension, id, &next) else {
                        return false;
                    };
                    let mut edits = edits.clone();
                    edits.push(Edit {
                        target: Target::Entity(id),
                        before: Some(before.clone()),
                        after: Some(after),
                    });
                    let transfer = Transfer {
                        id: uuid::Uuid::new_v4(),
                        edits,
                    };
                    match saved_data::commit_transfer(
                        &saved_data::world_save_path(world),
                        &transfer,
                        &mut storage,
                    ) {
                        TransferOutcome::Rejected(_) => false,
                        TransferOutcome::Applied => true,
                        TransferOutcome::CommittedPending(_) => {
                            saved_data::fail_stop("hopper minecart transfer requires recovery")
                        }
                    }
                })
        },
    );
    if committed {
        handler.container.mark_dirty();
    }
    committed
}

pub static NATIVE_CONTAINER_WITHDRAW: abi::NativeContainerWithdrawV1 =
    abi::NativeContainerWithdrawV1 {
        size: size_of::<abi::NativeContainerWithdrawV1>(),
        withdraw: withdraw::<false>,
    };

pub static NATIVE_CONTAINER_WITHDRAW_V2: abi::NativeContainerWithdrawV2 =
    abi::NativeContainerWithdrawV2 {
        base: abi::NativeContainerWithdrawV1 {
            size: size_of::<abi::NativeContainerWithdrawV2>(),
            withdraw: withdraw::<false>,
        },
        withdraw_to_inventory,
    };

pub static NATIVE_CONTAINER_WITHDRAW_V3: abi::NativeContainerWithdrawV3 =
    native_withdraw_v3(size_of::<abi::NativeContainerWithdrawV3>());

pub static NATIVE_CONTAINER_WITHDRAW_V4: abi::NativeContainerWithdrawV4 =
    abi::NativeContainerWithdrawV4 {
        base: native_withdraw_v3(size_of::<abi::NativeContainerWithdrawV4>()),
        withdraw_to_remote_inventory,
        place_from_container,
    };

const fn native_withdraw_v3(size: usize) -> abi::NativeContainerWithdrawV3 {
    abi::NativeContainerWithdrawV3 {
        base: abi::NativeContainerWithdrawV2 {
            base: abi::NativeContainerWithdrawV1 {
                size,
                withdraw: withdraw::<false>,
            },
            withdraw_to_inventory,
        },
        withdraw_to_cell,
    }
}

pub static NATIVE_CONTAINER_DEPOSIT: abi::NativeContainerDepositV1 =
    abi::NativeContainerDepositV1 {
        size: size_of::<abi::NativeContainerDepositV1>(),
        deposit: deposit::<false>,
    };

pub static CONTENT_INVENTORY_TRANSFER: abi::ContentInventoryTransferV2 =
    abi::ContentInventoryTransferV2 {
        base: abi::ContentInventoryTransferV1 {
            size: size_of::<abi::ContentInventoryTransferV2>(),
            deposit: deposit_cell::<false>,
            withdraw: withdraw_cell_items::<false>,
            to_inventory: deliver_cell_items,
            place: place_from_cell,
        },
        withdraw_result,
    };

pub static LINKED_INVENTORY_TRANSFER: abi::LinkedInventoryTransferV1 =
    abi::LinkedInventoryTransferV1 {
        size: size_of::<abi::LinkedInventoryTransferV1>(),
        deposit: abi::NativeContainerDepositV1 {
            size: size_of::<abi::NativeContainerDepositV1>(),
            deposit: deposit::<true>,
        },
        withdraw: abi::NativeContainerWithdrawV1 {
            size: size_of::<abi::NativeContainerWithdrawV1>(),
            withdraw: withdraw::<true>,
        },
        content: abi::ContentInventoryTransferV1 {
            size: size_of::<abi::ContentInventoryTransferV1>(),
            deposit: deposit_cell::<true>,
            withdraw: withdraw_cell_items::<true>,
            to_inventory: deliver_cell_items,
            place: place_from_cell,
        },
        archive: archive_insert::linked_table(),
    };

pub enum MenuTarget<'a> {
    Native(&'a NativeMenuTransfer),
    Cell(ContentEntitySettlement),
    LinkedDevice(ContentEntitySettlement),
    LinkedDeviceCohort {
        local: &'a [ContentEntitySettlement],
        remote: &'a [ContentEntitySettlement],
    },
    LinkedDeviceSplit {
        local: &'a [ContentEntitySettlement],
        remote: &'a [ContentEntitySettlement],
    },
    LinkedBucketCohort {
        local: &'a [ContentEntitySettlement],
        remote: &'a [ContentEntitySettlement],
    },
    RelayedCatalogue {
        local: &'a [ContentEntitySettlement],
        transit: &'a [ContentEntitySettlement],
    },
    Cells(&'a [ContentEntitySettlement]),
    LinkedRegisteredBucket {
        local: &'a [ContentEntitySettlement],
        remote: &'a [ContentEntitySettlement],
        payer: registered_bucket::RegisteredPayer,
    },
    LinkedProvider {
        owned: &'a [ContentEntitySettlement],
        group: crate::fluid_world::live_provider::ProviderGroup,
    },
    Bucket(&'a NativeMenuTransfer, &'a [ContentEntitySettlement]),
}

impl MenuTarget<'_> {
    pub const fn charged_cells(
        &self,
    ) -> Option<(&[ContentEntitySettlement], &[ContentEntitySettlement])> {
        match self {
            Self::LinkedDevice(cell) => Some((&[], std::slice::from_ref(cell))),
            Self::LinkedDeviceCohort { local, remote }
            | Self::LinkedDeviceSplit { local, remote } => Some((local, remote)),
            _ => None,
        }
    }
}

pub enum PlayerEnd {
    Inventory,
    ExactInventory,
    PlayerBucket {
        carried: bool,
    },
    LinkedBucketResult {
        quick: bool,
        carried: bool,
    },
    LinkedCarriedDeposit {
        slot: Option<usize>,
        filled: &'static pumpkin_data::item::Item,
    },
    LinkedFluidContainer {
        slot: Option<usize>,
        fill: bool,
        replacement: ItemStack,
    },
    Cursor,
    Result {
        into_inventory: bool,
        remainders: Vec<ItemStack>,
    },
    Deposit {
        slot: Option<usize>,
        source: ItemStack,
    },
}

pub struct NativeMenuTransfer {
    position: Pos,
    state: u32,
    slot: u32,
    face: u8,
    pub expected: ItemStack,
    pub moved: ItemStack,
    pub player_end: PlayerEnd,
}

fn decode_withdrawal(
    debit: &abi::NativeContainerDebit,
    into_inventory: bool,
) -> Option<NativeMenuTransfer> {
    let expected = read_exact_stack(debit.expected)?;
    (!expected.is_empty() && (1..=expected.item_count).contains(&debit.count)).then(|| {
        NativeMenuTransfer {
            position: debit.position,
            state: debit.state,
            slot: debit.slot,
            face: debit.face,
            moved: expected.copy_with_count(debit.count),
            expected,
            player_end: if into_inventory {
                PlayerEnd::Inventory
            } else {
                PlayerEnd::Cursor
            },
        }
    })
}

fn stack_or_empty(bytes: Str) -> Option<ItemStack> {
    if bytes.len == 0 {
        Some(ItemStack::EMPTY.clone())
    } else {
        read_exact_stack(bytes).filter(|stack| !stack.is_empty())
    }
}

fn deposit_source(
    cursor: &ItemStack,
    player_slot: i32,
    expected_slot: Str,
    count: u8,
) -> Option<(PlayerEnd, ItemStack)> {
    let (slot, source) = match player_slot {
        -1 if expected_slot.len == 0 => (None, cursor.clone()),
        0..=35 => (Some(player_slot as usize), read_exact_stack(expected_slot)?),
        _ => return None,
    };
    if source.is_empty() || !(1..=source.item_count).contains(&count) {
        return None;
    }
    let moved = source.copy_with_count(count);
    Some((PlayerEnd::Deposit { slot, source }, moved))
}

unsafe extern "C" fn deposit_cell<const REMOTE: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cell: *const abi::ContentEntityEdit,
    cursor: Str,
    player_slot: i32,
    expected_slot: Str,
    count: u8,
) -> bool {
    // SAFETY: the caller borrows the world, player and edit only for this call.
    let (Some(world), Some(player), Some(cell), Some(cursor)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
        stack_or_empty(cursor),
    ) else {
        return false;
    };
    let Some((end, moved)) = deposit_source(&cursor, player_slot, expected_slot, count) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<REMOTE>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &end,
        MenuTarget::Cell(cell),
        None,
    )
}

unsafe extern "C" fn withdraw_cell_items<const REMOTE: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cell: *const abi::ContentEntityEdit,
    cursor: Str,
    moved: Str,
    into_inventory: bool,
) -> bool {
    // SAFETY: the caller borrows the world, player and edit only for this call.
    let (Some(world), Some(player), Some(cell), Some(cursor), Some(moved)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
        stack_or_empty(cursor),
        read_exact_stack(moved),
    ) else {
        return false;
    };
    if moved.is_empty() || moved.item_count > moved.get_max_stack_size() {
        return false;
    }
    let end = if into_inventory {
        PlayerEnd::Inventory
    } else {
        PlayerEnd::Cursor
    };
    crate::player_transactions::transfer_menu::<REMOTE>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &end,
        MenuTarget::Cell(cell),
        None,
    )
}

unsafe extern "C" fn withdraw_result(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cell: *const abi::ContentEntityEdit,
    cursor: Str,
    result: Str,
    into_inventory: bool,
    remainders: *const Str,
    remainder_count: usize,
) -> bool {
    if remainder_count > abi::MAX_RESULT_REMAINDERS
        || (remainder_count != 0 && remainders.is_null())
    {
        return false;
    }
    let remainders = if remainder_count == 0 {
        &[]
    } else {
        // SAFETY: the caller lends this bounded descriptor array for the call.
        unsafe { std::slice::from_raw_parts(remainders, remainder_count) }
    };
    let legal = |raw| {
        read_exact_stack(raw).filter(|s| !s.is_empty() && s.item_count <= s.get_max_stack_size())
    };
    // SAFETY: all three handles are borrowed for this call.
    let (Some(world), Some(player), Some(cell), Some(cursor), Some(result), Some(remainders)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
        stack_or_empty(cursor),
        legal(result),
        remainders
            .iter()
            .copied()
            .map(legal)
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<false>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &result,
        &PlayerEnd::Result {
            into_inventory,
            remainders,
        },
        MenuTarget::Cell(cell),
        None,
    )
}

unsafe extern "C" fn deliver_cell_items(
    raw: WorldRef,
    player: abi::PlayerRef,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
) -> bool {
    // SAFETY: the caller lends the world, player and edit until this call returns.
    let (Some(world), Some(player), Some(cell), Some(moved)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
        read_exact_stack(moved),
    ) else {
        return false;
    };
    if moved.is_empty() || moved.item_count > moved.get_max_stack_size() {
        return false;
    }
    crate::player_transactions::transfer_menu::<true>(
        world,
        player,
        None,
        &moved,
        &PlayerEnd::Inventory,
        MenuTarget::Cell(cell),
        None,
    )
}

unsafe extern "C" fn place_from_cell(
    raw: WorldRef,
    player: abi::PlayerRef,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
    position: Pos,
    before: u32,
    after: u32,
) -> bool {
    // SAFETY: the caller lends the world, player and edit until this call returns.
    let (Some(world), Some(player), Some(cell), Some(moved), Some(before), Some(after)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
        read_exact_stack(moved),
        BlockStateId::from_runtime_id(before),
        BlockStateId::from_runtime_id(after),
    ) else {
        return false;
    };
    if crate::content::block_owner(cell.expected.state.to_block()).is_none()
        || saved_data::external_checkpoint().is_some()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(placement) = player_placement(world, player, &moved, position, before, after) else {
        return false;
    };
    let Ok(changes) = crate::menu_checkpoint::transfer::block::settle_placement_plan(
        world,
        &[cell],
        &[placement],
    ) else {
        return false;
    };
    for change in changes {
        change.publish(world);
    }
    true
}

fn decode_deposit(
    credit: &abi::NativeContainerCredit,
    cursor: &ItemStack,
    player_slot: i32,
    expected_slot: Str,
) -> Option<NativeMenuTransfer> {
    let expected = stack_or_empty(credit.expected)?;
    let (player_end, moved) = deposit_source(cursor, player_slot, expected_slot, credit.count)?;
    Some(NativeMenuTransfer {
        position: credit.position,
        state: credit.state,
        slot: credit.slot,
        face: credit.face,
        expected,
        moved,
        player_end,
    })
}

pub static NATIVE_INVENTORY_TRANSFER: abi::NativeInventoryTransferV4 =
    native_inventory_transfer_v4(size_of::<abi::NativeInventoryTransferV4>());

pub static NATIVE_INVENTORY_TRANSFER_V5: abi::NativeInventoryTransferV5 =
    abi::NativeInventoryTransferV5 {
        base: native_inventory_transfer_v4(size_of::<abi::NativeInventoryTransferV5>()),
        fill_player_bucket,
    };

pub static NATIVE_INVENTORY_TRANSFER_V6: abi::NativeInventoryTransferV6 =
    native_inventory_transfer_v6(size_of::<abi::NativeInventoryTransferV6>());

pub static NATIVE_INVENTORY_TRANSFER_V7: abi::NativeInventoryTransferV7 =
    native_inventory_transfer_v7(size_of::<abi::NativeInventoryTransferV7>());

pub static NATIVE_INVENTORY_TRANSFER_V8: abi::NativeInventoryTransferV8 =
    native_inventory_transfer_v8(size_of::<abi::NativeInventoryTransferV8>());

pub static NATIVE_INVENTORY_TRANSFER_V9: abi::NativeInventoryTransferV9 =
    native_inventory_transfer_v9(size_of::<abi::NativeInventoryTransferV9>());

pub static NATIVE_INVENTORY_TRANSFER_V10: abi::NativeInventoryTransferV10 =
    native_inventory_transfer_v10(size_of::<abi::NativeInventoryTransferV10>());

pub static NATIVE_INVENTORY_TRANSFER_V11: abi::NativeInventoryTransferV11 =
    native_inventory_transfer_v11(size_of::<abi::NativeInventoryTransferV11>());

pub static NATIVE_INVENTORY_TRANSFER_V12: abi::NativeInventoryTransferV12 =
    native_inventory_transfer_v12(size_of::<abi::NativeInventoryTransferV12>());

mod catalogue_bucket_cohort;
mod catalogue_bucket_device;
mod catalogue_cohort;
mod catalogue_device_split;
mod catalogue_relay;
mod player_bucket_provider;
mod registered_bucket;

pub static NATIVE_INVENTORY_TRANSFER_V13: abi::NativeInventoryTransferV13 =
    native_inventory_transfer_v13(size_of::<abi::NativeInventoryTransferV13>());

pub static NATIVE_INVENTORY_TRANSFER_V14: abi::NativeInventoryTransferV14 =
    native_inventory_transfer_v14(size_of::<abi::NativeInventoryTransferV14>());

pub static NATIVE_INVENTORY_TRANSFER_V15: abi::NativeInventoryTransferV15 =
    native_inventory_transfer_v15(size_of::<abi::NativeInventoryTransferV15>());

pub static NATIVE_INVENTORY_TRANSFER_V16: abi::NativeInventoryTransferV16 =
    native_inventory_transfer_v16(size_of::<abi::NativeInventoryTransferV16>());

pub static NATIVE_INVENTORY_TRANSFER_V17: abi::NativeInventoryTransferV17 =
    native_inventory_transfer_v17(size_of::<abi::NativeInventoryTransferV17>());

pub static NATIVE_INVENTORY_TRANSFER_V18: abi::NativeInventoryTransferV18 =
    native_inventory_transfer_v18(size_of::<abi::NativeInventoryTransferV18>());

pub static NATIVE_INVENTORY_TRANSFER_V19: abi::NativeInventoryTransferV19 =
    native_inventory_transfer_v19(size_of::<abi::NativeInventoryTransferV19>());

pub static NATIVE_INVENTORY_TRANSFER_V20: abi::NativeInventoryTransferV20 =
    native_inventory_transfer_v20(size_of::<abi::NativeInventoryTransferV20>());

pub static NATIVE_INVENTORY_TRANSFER_V21: abi::NativeInventoryTransferV21 =
    native_inventory_transfer_v21(size_of::<abi::NativeInventoryTransferV21>());

pub static NATIVE_INVENTORY_TRANSFER_V22: abi::NativeInventoryTransferV22 =
    abi::NativeInventoryTransferV22 {
        base: native_inventory_transfer_v21(size_of::<abi::NativeInventoryTransferV22>()),
        fill_player_network_bucket_provider: player_bucket_provider::fill_network,
    };

const fn native_inventory_transfer_v21(size: usize) -> abi::NativeInventoryTransferV21 {
    abi::NativeInventoryTransferV21 {
        base: native_inventory_transfer_v20(size),
        fill_player_registered_bucket_provider: player_bucket_provider::fill_registered,
    }
}

const fn native_inventory_transfer_v20(size: usize) -> abi::NativeInventoryTransferV20 {
    abi::NativeInventoryTransferV20 {
        base: native_inventory_transfer_v19(size),
        transfer_relayed_catalogue: catalogue_relay::transfer,
    }
}

const fn native_inventory_transfer_v19(size: usize) -> abi::NativeInventoryTransferV19 {
    abi::NativeInventoryTransferV19 {
        base: native_inventory_transfer_v18(size),
        transfer_linked_catalogue_bucket_device_split: catalogue_bucket_cohort::transfer_device,
    }
}

const fn native_inventory_transfer_v18(size: usize) -> abi::NativeInventoryTransferV18 {
    abi::NativeInventoryTransferV18 {
        base: native_inventory_transfer_v17(size),
        transfer_linked_catalogue_device_split: catalogue_device_split::transfer,
    }
}

const fn native_inventory_transfer_v17(size: usize) -> abi::NativeInventoryTransferV17 {
    abi::NativeInventoryTransferV17 {
        base: native_inventory_transfer_v16(size),
        transfer_linked_catalogue_bucket_cohort: catalogue_bucket_cohort::transfer,
    }
}

const fn native_inventory_transfer_v16(size: usize) -> abi::NativeInventoryTransferV16 {
    abi::NativeInventoryTransferV16 {
        base: native_inventory_transfer_v15(size),
        transfer_linked_catalogue_bucket_device: catalogue_bucket_device::transfer,
    }
}

const fn native_inventory_transfer_v15(size: usize) -> abi::NativeInventoryTransferV15 {
    abi::NativeInventoryTransferV15 {
        base: native_inventory_transfer_v14(size),
        fill_player_bucket_provider: player_bucket_provider::fill,
    }
}

const fn native_inventory_transfer_v14(size: usize) -> abi::NativeInventoryTransferV14 {
    abi::NativeInventoryTransferV14 {
        base: native_inventory_transfer_v13(size),
        fill_linked_registered_bucket: registered_bucket::fill,
    }
}

const fn native_inventory_transfer_v13(size: usize) -> abi::NativeInventoryTransferV13 {
    abi::NativeInventoryTransferV13 {
        base: native_inventory_transfer_v12(size),
        transfer_linked_catalogue_cohort: catalogue_cohort::transfer,
    }
}

const fn native_inventory_transfer_v12(size: usize) -> abi::NativeInventoryTransferV12 {
    abi::NativeInventoryTransferV12 {
        base: native_inventory_transfer_v11(size),
        transfer_linked_catalogue_device,
    }
}

const fn native_inventory_transfer_v11(size: usize) -> abi::NativeInventoryTransferV11 {
    abi::NativeInventoryTransferV11 {
        base: native_inventory_transfer_v10(size),
        exchange_linked_provider_bucket,
    }
}

const fn native_inventory_transfer_v10(size: usize) -> abi::NativeInventoryTransferV10 {
    abi::NativeInventoryTransferV10 {
        base: native_inventory_transfer_v9(size),
        supports_linked_fluid_provider: crate::fluid_world::live_provider::supports,
        quote_linked_fluid_provider: crate::fluid_world::live_provider::quote_linked,
        exchange_linked_provider_container,
    }
}

const fn native_inventory_transfer_v9(size: usize) -> abi::NativeInventoryTransferV9 {
    abi::NativeInventoryTransferV9 {
        base: native_inventory_transfer_v8(size),
        fill_linked_network_catalogue_bucket,
    }
}

const fn native_inventory_transfer_v8(size: usize) -> abi::NativeInventoryTransferV8 {
    abi::NativeInventoryTransferV8 {
        base: native_inventory_transfer_v7(size),
        exchange_linked_catalogue_fluid_container,
    }
}

const fn native_inventory_transfer_v7(size: usize) -> abi::NativeInventoryTransferV7 {
    abi::NativeInventoryTransferV7 {
        base: native_inventory_transfer_v6(size),
        deposit_linked_carried_catalogue_bucket,
    }
}

const fn native_inventory_transfer_v6(size: usize) -> abi::NativeInventoryTransferV6 {
    abi::NativeInventoryTransferV6 {
        base: abi::NativeInventoryTransferV5 {
            base: native_inventory_transfer_v4(size),
            fill_player_bucket,
        },
        fill_linked_carried_catalogue_bucket,
    }
}

const fn native_inventory_transfer_v4(size: usize) -> abi::NativeInventoryTransferV4 {
    abi::NativeInventoryTransferV4 {
        base: abi::NativeInventoryTransferV3 {
            base: abi::NativeInventoryTransferV2 {
                base: abi::NativeInventoryTransferV1 {
                    size,
                    deposit: deposit_inventory,
                    withdraw: withdraw_inventory_guarded,
                },
                transfer_menu,
            },
            deposit_carried,
        },
        fill_catalogue_bucket,
        can_inspect_native,
    }
}

fn carried_source(slot: u8, source: ItemStack, moved: &ItemStack) -> Option<PlayerEnd> {
    let slot = usize::from(slot);
    if (slot >= PlayerInventory::MAIN_SIZE && slot != PlayerInventory::OFF_HAND_SLOT)
        || moved.is_empty()
        || moved.item_count > moved.get_max_stack_size()
        || moved.item_count > source.item_count
        || !crate::player_transactions::same(&source.copy_with_count(moved.item_count), moved)
    {
        return None;
    }
    Some(PlayerEnd::Deposit {
        slot: Some(slot),
        source,
    })
}

#[test]
fn carried_deposit_checks_count_identity_and_physical_slot() {
    use pumpkin_data::item::Item;
    let source = ItemStack::new(3, &Item::DIAMOND);
    let moved = source.copy_with_count(2);
    for slot in [0, 35, 40] {
        assert!(matches!(
            carried_source(slot, source.clone(), &moved),
            Some(PlayerEnd::Deposit { slot: Some(actual), source: original })
                if actual == usize::from(slot) && original.item_count == 3
        ));
    }
    for slot in [36, 37, 38, 39, 41] {
        assert!(carried_source(slot, source.clone(), &moved).is_none());
    }
    assert!(carried_source(0, source.clone(), &source.copy_with_count(4)).is_none());
    assert!(carried_source(0, source, &ItemStack::new(2, &Item::EMERALD)).is_none());
}

unsafe extern "C" fn deposit_carried(
    raw: WorldRef,
    player: abi::PlayerRef,
    native: *const abi::LinkedItemSlot,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
    source_slot: u8,
    source: Str,
) -> bool {
    // SAFETY: each non-null descriptor and handle is borrowed for this call.
    let (Some(world), Some(player), native, cell) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            native.as_ref(),
            cell.as_ref(),
        )
    }) else {
        return false;
    };
    let (Some(moved), Some(source)) = (read_exact_stack(moved), read_exact_stack(source)) else {
        return false;
    };
    let Some(end) = carried_source(source_slot, source, &moved) else {
        return false;
    };
    match (native, cell) {
        (Some(slot), None) => {
            let Some(expected) = stack_or_empty(slot.expected) else {
                return false;
            };
            let change = NativeMenuTransfer {
                position: slot.position,
                state: slot.state,
                slot: slot.slot,
                face: slot.face,
                expected,
                moved,
                player_end: end,
            };
            crate::player_transactions::transfer_carried_deposit(
                world,
                player,
                &change.moved,
                &change.player_end,
                MenuTarget::Native(&change),
            )
        }
        (None, Some(cell)) => decode_participant(cell).is_some_and(|cell| {
            crate::player_transactions::transfer_carried_deposit(
                world,
                player,
                &moved,
                &end,
                MenuTarget::Cell(cell),
            )
        }),
        _ => false,
    }
}

fn catalogue_end(
    cursor: &ItemStack,
    moved: &ItemStack,
    end: i32,
    expected_slot: Str,
) -> Option<PlayerEnd> {
    match end {
        abi::CATALOGUE_TO_CURSOR if expected_slot.len == 0 => Some(PlayerEnd::Cursor),
        abi::CATALOGUE_TO_INVENTORY if expected_slot.len == 0 => Some(PlayerEnd::ExactInventory),
        _ => {
            let (debit, taken) = deposit_source(cursor, end, expected_slot, moved.item_count)?;
            crate::player_transactions::same(&taken, moved).then_some(debit)
        }
    }
}

#[test]
fn catalogue_debits_require_the_exact_resource_and_available_count() {
    use pumpkin_data::item::Item;
    let cursor = ItemStack::new(3, &Item::DIAMOND);
    let debit =
        |item: &ItemStack| catalogue_end(&cursor, item, abi::CATALOGUE_FROM_CURSOR, Str::EMPTY);
    assert!(matches!(
        debit(&cursor.copy_with_count(2)),
        Some(PlayerEnd::Deposit { slot: None, .. })
    ));
    assert!(debit(&cursor.copy_with_count(4)).is_none());
    assert!(debit(&ItemStack::new(2, &Item::EMERALD)).is_none());
    assert!(catalogue_end(&cursor, &cursor, 36, Str::EMPTY).is_none());
    assert!(catalogue_end(&cursor, &cursor, abi::CATALOGUE_TO_CURSOR, Str::new(b"x")).is_none());
}

/// Preflight ordinary native container lookup without opening a loot-bearing inventory.
unsafe extern "C" fn can_inspect_native(raw: WorldRef, position: Pos, state: u32) -> bool {
    // SAFETY: the caller borrows the world for this synchronous lookup.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(position);
    let Some(id) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if id.as_u32() != state {
        return false;
    }
    let available = |site: &_| {
        world
            .get_block_entity(site)
            .is_some_and(|entity| !entity.has_loot_table())
    };
    if ChestLikeProperties::handles_block_id(id.to_block().id) {
        return super::chest_members(pos, |p| world.get_block_state_id_if_loaded(&p), true)
            .is_some_and(|positions| positions.iter().all(available));
    }
    available(&pos)
}

/// Both sides of a real managed result: plain bucket from an adjacent sided
/// slot and measured fluid from the registering module's storage.
unsafe extern "C" fn fill_catalogue_bucket(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    native: *const abi::LinkedItemSlot,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    quick: bool,
    device: *const abi::PlayerSlotEdit,
) -> bool {
    if cells.is_null() || !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return false;
    }
    // SAFETY: all handles, descriptors and their bounded bytes are borrowed only for this call.
    let (Some(world), Some(player), Some(slot), cells, fluid, device) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            native.as_ref(),
            std::slice::from_raw_parts(cells, count),
            fluid.str(),
            device.as_ref(),
        )
    }) else {
        return false;
    };
    let (Some(output), Some(cells)) = (
        crate::content::filled_source_bucket(fluid),
        cells
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    let end = if quick {
        PlayerEnd::ExactInventory
    } else {
        PlayerEnd::Cursor
    };
    let Some(change) = bucket_source(slot, &cells, end) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<false>(
        world,
        player,
        Some(((kind, inventory), ItemStack::EMPTY)),
        &ItemStack::new(1, output),
        &change.player_end,
        MenuTarget::Bucket(&change, &cells),
        device,
    )
}

fn bucket_source(
    slot: &abi::LinkedItemSlot,
    cells: &[ContentEntitySettlement],
    player_end: PlayerEnd,
) -> Option<NativeMenuTransfer> {
    let expected = read_exact_stack(slot.expected)?;
    let empty = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
    let face = BlockDirection::all().get(usize::from(slot.face)).copied()?;
    let bridge = block_pos(slot.position).offset(face.to_offset());
    (!expected.is_empty()
        && expected.are_items_and_components_equal(&empty)
        && cells.iter().any(|cell| {
            cell.position == bridge && cell.expected.entity.as_ref() == Some(&cell.replacement)
        })
        && cells
            .iter()
            .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement)))
    .then_some(NativeMenuTransfer {
        position: slot.position,
        state: slot.state,
        slot: slot.slot,
        face: slot.face,
        expected,
        moved: empty,
        player_end,
    })
}

unsafe extern "C" fn fill_player_bucket(
    raw: WorldRef,
    actor: abi::EntityRef,
    native: *const abi::LinkedItemSlot,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    carried: bool,
) -> bool {
    if cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || fluid.ptr.is_null()
        || !(1..=1024).contains(&fluid.len)
        || (carried && !native.is_null())
        || !crate::content::in_world_tick(raw)
    {
        return false;
    }
    // SAFETY: the world, entity and bounded descriptors are borrowed for this call.
    let (Some(world), Some(player), native, Some(cells), Some(output)) = (unsafe {
        (
            world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            native.as_ref(),
            std::slice::from_raw_parts(cells, count)
                .iter()
                .map(decode_participant)
                .collect::<Option<Vec<_>>>(),
            crate::content::filled_source_bucket(fluid.str()),
        )
    }) else {
        return false;
    };
    if cells
        .iter()
        .any(|cell| !crate::content::owns_block_in_tick(raw, cell.expected.state))
        || !cells
            .iter()
            .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement))
    {
        return false;
    }
    let end = PlayerEnd::PlayerBucket { carried };
    let filled = ItemStack::new(1, output);
    if let Some(slot) = native {
        let Some(change) = bucket_source(slot, &cells, end) else {
            return false;
        };
        return crate::player_transactions::transfer_player_bucket(
            world,
            player,
            &filled,
            &change.player_end,
            MenuTarget::Bucket(&change, &cells),
        );
    }
    crate::player_transactions::transfer_player_bucket(
        world,
        player,
        &filled,
        &end,
        MenuTarget::Cells(&cells),
    )
}

/// One actual carried payer and a managed result from a linked, owned source.
unsafe extern "C" fn fill_linked_carried_catalogue_bucket(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    quick: bool,
) -> bool {
    // SAFETY: the admitted caller lends the descriptors through the same commit.
    unsafe {
        linked_bucket_result::<true>(
            raw, actor, kind, inventory, cursor, cells, count, fluid, quick,
        )
    }
}

unsafe extern "C" fn fill_linked_network_catalogue_bucket(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    quick: bool,
) -> bool {
    // SAFETY: the admitted caller lends the descriptors through the same commit.
    unsafe {
        linked_bucket_result::<false>(
            raw, actor, kind, inventory, cursor, cells, count, fluid, quick,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "same boundary for independently negotiated payer routes"
)]
unsafe fn linked_bucket_result<const CARRIED: bool>(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    quick: bool,
) -> bool {
    if cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || fluid.ptr.is_null()
        || !(1..=1024).contains(&fluid.len)
        || cursor.len != 0
    {
        return false;
    }
    // SAFETY: world, player, descriptor array and fluid text are borrowed for this call.
    let (Some(source), Some(player), Some(cells), Some(output)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            std::slice::from_raw_parts(cells, count)
                .iter()
                .map(decode_participant)
                .collect::<Option<Vec<_>>>(),
            match fluid.str() {
                "minecraft:water" => Some(&pumpkin_data::item::Item::WATER_BUCKET),
                "minecraft:lava" => Some(&pumpkin_data::item::Item::LAVA_BUCKET),
                _ => None,
            },
        )
    }) else {
        return false;
    };
    if std::ptr::eq(source, player.world().as_ref())
        || !cells
            .iter()
            .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement))
    {
        return false;
    }
    let filled = ItemStack::new(1, output);
    crate::player_transactions::transfer_menu::<true>(
        source,
        player,
        Some(((kind, inventory), ItemStack::EMPTY)),
        &filled,
        &PlayerEnd::LinkedBucketResult {
            quick,
            carried: CARRIED,
        },
        MenuTarget::Cells(&cells),
        None,
    )
}

/// Debit one genuine plain bucket, returning the empty item atomically.
unsafe extern "C" fn deposit_linked_carried_catalogue_bucket(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    fluid: Str,
    source_slot: i32,
    expected_slot: Str,
) -> bool {
    use pumpkin_data::item::Item;
    if cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || fluid.ptr.is_null()
        || !(1..=1024).contains(&fluid.len)
    {
        return false;
    }
    // SAFETY: world, player, bounded descriptors and fluid ID live through this call.
    let (Some(destination), Some(player), Some(cells), Some(filled)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            std::slice::from_raw_parts(cells, count)
                .iter()
                .map(decode_participant)
                .collect::<Option<Vec<_>>>(),
            match fluid.str() {
                "minecraft:water" => Some(&Item::WATER_BUCKET),
                "minecraft:lava" => Some(&Item::LAVA_BUCKET),
                _ => None,
            },
        )
    }) else {
        return false;
    };
    if std::ptr::eq(destination, player.world().as_ref())
        || !cells
            .iter()
            .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement))
    {
        return false;
    }
    let Some(cursor) = stack_or_empty(cursor) else {
        return false;
    };
    let (slot, source) = match source_slot {
        -1 if expected_slot.len == 0 => (None, cursor.clone()),
        0..=35 if cursor.is_empty() => {
            let Some(source) = read_exact_stack(expected_slot) else {
                return false;
            };
            (Some(source_slot as usize), source)
        }
        _ => return false,
    };
    let native = ItemStack::new(1, filled);
    if !crate::player_transactions::same(&source, &native) {
        return false;
    }
    crate::player_transactions::transfer_menu::<true>(
        destination,
        player,
        Some(((kind, inventory), &cursor)),
        &native,
        &PlayerEnd::LinkedCarriedDeposit { slot, filled },
        MenuTarget::Cells(&cells),
        None,
    )
}

fn plain_fluid_bucket_after(
    source: &ItemStack,
    payment: &abi::LinkedFluidContainerEdit,
) -> Option<ItemStack> {
    use pumpkin_data::item::Item;

    if payment.amount != 1000
        || payment.components.len != 0
        || payment.fluid.ptr.is_null()
        || !(1..=1024).contains(&payment.fluid.len)
    {
        return None;
    }
    // SAFETY: the exact fluid descriptor is borrowed through this call.
    let filled = match unsafe { payment.fluid.bytes() } {
        b"minecraft:water" => &Item::WATER_BUCKET,
        b"minecraft:lava" => &Item::LAVA_BUCKET,
        _ => return None,
    };
    let (before, after) = if payment.fill_container {
        (&Item::BUCKET, filled)
    } else {
        (filled, &Item::BUCKET)
    };
    crate::player_transactions::same(source, &ItemStack::new(1, before))
        .then(|| ItemStack::new(1, after))
}

fn registered_fluid_container_after(
    source: &ItemStack,
    expected: Str,
    payment: &abi::LinkedFluidContainerEdit,
) -> Option<ItemStack> {
    use moddedmc_api::services::item_fluid::{Fluid, ItemFluid, Table, VERSION};

    if source.is_empty()
        || source.item_count != 1
        || payment.amount == 0
        || payment.fluid.ptr.is_null()
        || !(1..=1024).contains(&payment.fluid.len)
        || payment.components.len > abi::MAX_STACK_BYTES
        || (payment.components.len != 0 && payment.components.ptr.is_null())
    {
        return None;
    }
    // SAFETY: the payment and amount are borrowed for this synchronous callback.
    let (id, components) = unsafe { (payment.fluid.bytes(), payment.components.bytes()) };
    let id = std::str::from_utf8(id).ok()?;
    let (namespace, _) = source.item.registry_key.split_once(':')?;
    if namespace == "minecraft"
        || !id
            .split_once(':')
            .is_some_and(|(owner, path)| !owner.is_empty() && !path.is_empty())
        || (!components.is_empty() && crate::content::read_nbt(components).is_none())
    {
        return None;
    }
    let table = crate::services::lookup(&format!("{namespace}:item_fluid"), VERSION);
    // SAFETY: the owner's process-lifetime registered service has a readable header.
    if table.is_null() || unsafe { table.cast::<usize>().read() } < size_of::<Table>() {
        return None;
    }
    // SAFETY: this is the compatible complete immutable service for the observed item namespace.
    let provider = unsafe { ItemFluid::from_registered_table(&*table.cast::<Table>()) };
    let resource = Fluid {
        id: id.to_owned(),
        components: components.to_vec(),
    };
    // SAFETY: the same validated source descriptor is borrowed through this call.
    let (amount, result) = provider.plan(
        unsafe { expected.bytes() },
        &resource,
        payment.amount,
        payment.fill_container,
    )?;
    if amount != payment.amount {
        return None;
    }
    read_exact_stack(Str::new(&result)).filter(|stack| !stack.is_empty() && stack.item_count == 1)
}

unsafe extern "C" fn exchange_linked_catalogue_fluid_container(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    payment: *const abi::LinkedFluidContainerEdit,
) -> bool {
    // SAFETY: inherited V8 synchronous borrowed descriptor contract.
    unsafe {
        transfer_linked_catalogue_fluid::<false>(
            raw,
            actor,
            (kind, inventory),
            cursor,
            cells,
            count,
            payment,
            None,
        )
    }
}

unsafe extern "C" fn exchange_linked_provider_container(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    payment: *const abi::LinkedFluidContainerEdit,
    provider: *const abi::FluidProviderEdit,
) -> bool {
    // SAFETY: the distinct V10 target is a borrowed, non-optional descriptor.
    let Some(provider) = (unsafe { provider.as_ref() }) else {
        return false;
    };
    // SAFETY: V10 uses the same synchronous borrowed descriptor contract as V8.
    unsafe {
        transfer_linked_catalogue_fluid::<false>(
            raw,
            actor,
            (kind, inventory),
            cursor,
            cells,
            count,
            payment,
            Some(provider),
        )
    }
}

unsafe extern "C" fn exchange_linked_provider_bucket(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    payment: *const abi::LinkedFluidContainerEdit,
    provider: *const abi::FluidProviderEdit,
) -> bool {
    // SAFETY: the V11 provider, payment, world and descriptor array are borrowed until return.
    let Some(provider) = (unsafe { provider.as_ref() }) else {
        return false;
    };
    // SAFETY: the remaining V11 descriptors have the same borrowed scope as the provider.
    unsafe {
        transfer_linked_catalogue_fluid::<true>(
            raw,
            actor,
            (kind, inventory),
            cursor,
            cells,
            count,
            payment,
            Some(provider),
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared borrowed ABI arguments for exact catalogue payments"
)]
unsafe fn transfer_linked_catalogue_fluid<const BUCKET: bool>(
    raw: WorldRef,
    actor: abi::PlayerRef,
    menu: (u64, u64),
    cursor: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    payment: *const abi::LinkedFluidContainerEdit,
    provider: Option<&abi::FluidProviderEdit>,
) -> bool {
    if cells.is_null() || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return false;
    }
    // SAFETY: the world, player, bounded participants and payment are lent until return.
    let (Some(remote), Some(player), Some(cells), Some(payment)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            std::slice::from_raw_parts(cells, count)
                .iter()
                .map(decode_participant)
                .collect::<Option<Vec<_>>>(),
            payment.as_ref(),
        )
    }) else {
        return false;
    };
    if std::ptr::eq(remote, player.world().as_ref()) {
        return false;
    }
    let changed_owned = cells
        .iter()
        .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement));
    let Some(observed_cursor) = stack_or_empty(cursor) else {
        return false;
    };
    let (slot, expected, source) = match payment.source_slot {
        -1 if payment.expected_slot.len == 0 => (None, cursor, observed_cursor.clone()),
        0..=35 if observed_cursor.is_empty() && !payment.fill_container => {
            let Some(source) = read_exact_stack(payment.expected_slot) else {
                return false;
            };
            (
                Some(payment.source_slot as usize),
                payment.expected_slot,
                source,
            )
        }
        _ => return false,
    };
    let replacement = if BUCKET {
        plain_fluid_bucket_after(&source, payment)
    } else {
        registered_fluid_container_after(&source, expected, payment)
    };
    let Some(replacement) = replacement else {
        return false;
    };
    let payer = PlayerEnd::LinkedFluidContainer {
        slot,
        fill: payment.fill_container,
        replacement,
    };
    let settle = |target| {
        crate::player_transactions::transfer_menu::<true>(
            remote,
            player,
            Some((menu, &observed_cursor)),
            &source,
            &payer,
            target,
            None,
        )
    };
    if let Some(provider) = provider {
        return matching_linked_fluid(payment, provider, changed_owned)
            && crate::fluid_world::live_provider::settle_linked(
                raw,
                remote,
                provider,
                cells.len(),
                |group| {
                    settle(MenuTarget::LinkedProvider {
                        owned: &cells,
                        group,
                    })
                },
            );
    }
    changed_owned && settle(MenuTarget::Cells(&cells))
}

fn matching_linked_fluid(
    payment: &abi::LinkedFluidContainerEdit,
    provider: &abi::FluidProviderEdit,
    changed_owned: bool,
) -> bool {
    if provider.insert == payment.fill_container
        || !(1..=payment.amount).contains(&provider.amount)
        || changed_owned != (provider.amount < payment.amount)
        || provider.fluid.len != payment.fluid.len
        || provider.fluid.ptr.is_null()
        || provider.components.len != payment.components.len
        || (provider.components.len != 0 && provider.components.ptr.is_null())
    {
        return false;
    }
    // SAFETY: the container payment already checked the payment spans;
    // the synchronous provider descriptor lends equally bounded inputs.
    unsafe {
        provider.fluid.bytes() == payment.fluid.bytes()
            && provider.components.bytes() == payment.components.bytes()
    }
}

unsafe extern "C" fn transfer_linked_catalogue_device(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
    end: i32,
    expected_slot: Str,
    device: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: the caller lends all live handles and descriptors for this call.
    let (Some(remote), Some(player), Some(cell), Some(device)) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            cell.as_ref(),
            device.as_ref(),
        )
    }) else {
        return false;
    };
    if !matches!(device.slot, 0..=8 | 40) {
        return false;
    }
    let (Some(cursor), Some(moved), Some(cell)) = (
        stack_or_empty(cursor),
        read_exact_stack(moved),
        decode_participant(cell),
    ) else {
        return false;
    };
    if moved.is_empty()
        || moved.item_count > moved.get_max_stack_size()
        || cell
            .expected
            .entity
            .as_ref()
            .is_none_or(|before| before == &cell.replacement)
    {
        return false;
    }
    let Some(player_end) = catalogue_end(&cursor, &moved, end, expected_slot) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &player_end,
        MenuTarget::LinkedDevice(cell),
        Some(device),
    )
}

unsafe extern "C" fn transfer_menu(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    native: *const abi::LinkedItemSlot,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
    end: i32,
    expected_slot: Str,
    device: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: each non-null descriptor and handle is borrowed for the call.
    let (Some(world), Some(player), native, cell, device) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            native.as_ref(),
            cell.as_ref(),
            device.as_ref(),
        )
    }) else {
        return false;
    };
    let (Some(cursor), Some(moved)) = (stack_or_empty(cursor), read_exact_stack(moved)) else {
        return false;
    };
    if moved.is_empty() || moved.item_count > moved.get_max_stack_size() {
        return false;
    }
    let Some(player_end) = catalogue_end(&cursor, &moved, end, expected_slot) else {
        return false;
    };
    let menu = Some(((kind, inventory), &cursor));
    match (native, cell) {
        (Some(slot), None) => {
            let Some(expected) = stack_or_empty(slot.expected) else {
                return false;
            };
            let change = NativeMenuTransfer {
                position: slot.position,
                state: slot.state,
                slot: slot.slot,
                face: slot.face,
                expected,
                moved,
                player_end,
            };
            crate::player_transactions::transfer_menu::<false>(
                world,
                player,
                menu,
                &change.moved,
                &change.player_end,
                MenuTarget::Native(&change),
                device,
            )
        }
        (None, Some(cell)) => decode_participant(cell).is_some_and(|cell| {
            crate::player_transactions::transfer_menu::<false>(
                world,
                player,
                menu,
                &moved,
                &player_end,
                MenuTarget::Cell(cell),
                device,
            )
        }),
        _ => false,
    }
}

unsafe extern "C" fn deposit_inventory(
    raw: WorldRef,
    player: abi::PlayerRef,
    credit: *const abi::NativeContainerCredit,
    player_slot: u32,
    expected_slot: Str,
    device: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: all handles, descriptors and any device edit are borrowed for the call.
    let (Some(world), Some(player), Some(credit), device) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            credit.as_ref(),
            device.as_ref(),
        )
    }) else {
        return false;
    };
    let Ok(slot) = i32::try_from(player_slot) else {
        return false;
    };
    let Some(change) = decode_deposit(credit, ItemStack::EMPTY, slot, expected_slot) else {
        return false;
    };
    crate::player_transactions::transfer_inventory(world, player, &change, device)
}

unsafe extern "C" fn withdraw_inventory_guarded(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
    device: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: all handles, descriptors and any device edit are borrowed for the call.
    let (Some(world), Some(player), Some(debit), device) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            debit.as_ref(),
            device.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(change) = decode_withdrawal(debit, true) else {
        return false;
    };
    crate::player_transactions::transfer_inventory(world, player, &change, device)
}

unsafe extern "C" fn deposit<const REMOTE: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    credit: *const abi::NativeContainerCredit,
    cursor: Str,
    player_slot: i32,
    expected_slot: Str,
) -> bool {
    // SAFETY: the caller lends these handles and the descriptor only through this call.
    let (Some(world), Some(player), Some(credit)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { credit.as_ref() },
    ) else {
        return false;
    };
    let Some(cursor) = stack_or_empty(cursor) else {
        return false;
    };
    let Some(transfer) = decode_deposit(credit, &cursor, player_slot, expected_slot) else {
        return false;
    };
    crate::player_transactions::transfer_native::<REMOTE>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &transfer,
    )
}

unsafe extern "C" fn withdraw<const REMOTE: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    debit: *const abi::NativeContainerDebit,
    cursor: Str,
    into_inventory: bool,
) -> bool {
    // SAFETY: the caller borrows the world, player and source descriptor for this call.
    let (Some(world), Some(player), Some(debit)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { debit.as_ref() },
    ) else {
        return false;
    };
    let (Some(withdrawal), Some(cursor)) = (
        decode_withdrawal(debit, into_inventory),
        stack_or_empty(cursor),
    ) else {
        return false;
    };
    crate::player_transactions::transfer_native::<REMOTE>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &withdrawal,
    )
}

unsafe extern "C" fn withdraw_to_inventory(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
) -> bool {
    // SAFETY: the caller lends the handles and debit until the synchronous call returns.
    unsafe { withdraw_inventory::<false>(raw, player, debit) }
}

unsafe extern "C" fn withdraw_to_remote_inventory(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
) -> bool {
    // SAFETY: the caller lends the handles and debit until the synchronous call returns.
    unsafe { withdraw_inventory::<true>(raw, player, debit) }
}

unsafe fn withdraw_inventory<const REMOTE: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
) -> bool {
    // SAFETY: the caller borrows the world, player and source descriptor for this call.
    let (Some(world), Some(player), Some(debit)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { debit.as_ref() },
    ) else {
        return false;
    };
    let Some(withdrawal) = decode_withdrawal(debit, true) else {
        return false;
    };
    crate::player_transactions::transfer_native::<REMOTE>(world, player, None, &withdrawal)
}

unsafe extern "C" fn withdraw_to_cell(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
    position: Pos,
    before: u32,
    after: u32,
) -> bool {
    // SAFETY: the caller lends the handles and debit until the synchronous call returns.
    unsafe { withdraw_cell::<false>(raw, player, debit, position, before, after) }
}

unsafe extern "C" fn place_from_container(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
    position: Pos,
    before: u32,
    after: u32,
) -> bool {
    // SAFETY: the caller lends the handles and debit until the synchronous call returns.
    unsafe { withdraw_cell::<true>(raw, player, debit, position, before, after) }
}

unsafe fn withdraw_cell<const DEFAULT_ENTITY: bool>(
    raw: WorldRef,
    player: abi::PlayerRef,
    debit: *const abi::NativeContainerDebit,
    position: Pos,
    before: u32,
    after: u32,
) -> bool {
    // SAFETY: the caller borrows the world, player and source descriptor for this call.
    let (Some(world), Some(player), Some(debit)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { debit.as_ref() },
    ) else {
        return false;
    };
    let (Some(withdrawal), Some(before), Some(after)) = (
        decode_withdrawal(debit, true),
        BlockStateId::from_runtime_id(before),
        BlockStateId::from_runtime_id(after),
    ) else {
        return false;
    };
    if (DEFAULT_ENTITY && !after.is_vanilla())
        || (!DEFAULT_ENTITY && after.to_state().has_block_entity())
    {
        return false;
    }
    let Some(placement) =
        player_placement(world, player, &withdrawal.moved, position, before, after)
    else {
        return false;
    };
    settle_native::<1>(
        world,
        block_pos(debit.position),
        debit.state,
        debit.face,
        debit.slot,
        &withdrawal.expected,
        NativeDelta::Extract(&withdrawal.moved),
        MixedDestination::Placement(&placement),
        None,
    )
}

fn player_placement(
    world: &World,
    player: &pumpkin_core::entity::player::Player,
    moved: &ItemStack,
    position: Pos,
    before: BlockStateId,
    after: BlockStateId,
) -> Option<JournaledPlacementCell> {
    let position = block_pos(position);
    let previous = before.to_state();
    if moved.item_count != 1
        || moved.is_empty()
        || !(previous.is_air() || previous.is_liquid())
        || previous.has_block_entity()
        || (!after.is_vanilla() && after.to_state().has_block_entity())
        || after.to_block().item_id != moved.item.id
        || !std::ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || !player.living_entity.is_alive()
        || !player.can_interact_with_block_at(&position, 1.0)
        || world.is_in_spawn_protection(player, &position)
        || !crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z)
        || !pumpkin_core::block::registry::player_block_allowed(
            world, player, position, after, true,
        )
    {
        return None;
    }
    let entity = if after.to_state().has_block_entity() {
        let entity = pumpkin_core::block::entities::create_block_entity_for_state(after, position)?;
        let mut saved = NbtCompound::new();
        entity.write_internal(&mut saved);
        Some(saved)
    } else {
        None
    };
    Some(JournaledPlacementCell {
        position,
        before,
        after,
        entity,
    })
}

/// The caller owns the player and entity fences. Keep the container locked and
/// publish its trial only after the combined native/player decision retires.
pub fn settle_menu_transfer(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    target: MenuTarget<'_>,
    mut other: impl super::Storage,
    commit: impl FnOnce(Vec<Edit>, &mut dyn super::Storage) -> bool,
) -> bool {
    let change = match target {
        MenuTarget::Bucket(change, cells) => {
            return settle_bucket(world, gate, change, cells, commit);
        }
        MenuTarget::Cells(cells) | MenuTarget::LinkedDeviceCohort { remote: cells, .. } => {
            return crate::menu_checkpoint::transfer::block::with_fenced_content(
                world,
                gate,
                &[],
                cells,
                |_, _, _, _, edits, storage| commit(edits, storage),
            );
        }
        // Coordinate both writable world fences and the player record in the same decision.
        MenuTarget::LinkedBucketCohort { .. }
        | MenuTarget::LinkedDeviceSplit { .. }
        | MenuTarget::RelayedCatalogue { .. } => {
            return false;
        }
        MenuTarget::LinkedRegisteredBucket { remote, payer, .. } => {
            return registered_bucket::settle(world, gate, remote, payer, commit);
        }
        MenuTarget::LinkedProvider { owned, mut group } => {
            use crate::menu_checkpoint::transfer::block::{
                MixedDestination, with_fenced_destination,
            };
            group.cells.extend_from_slice(owned);
            let archive = group.archive;
            // A linked archive changes its one canonical save image but must hold
            // all touched physical members and route guards, even when unchanged.
            let destination = if archive.is_some() {
                MixedDestination::GuardedEntities(&group.cells)
            } else {
                MixedDestination::Entities(&group.cells)
            };
            return with_fenced_destination(
                world,
                gate,
                &[],
                destination,
                |_, _, _, _, mut edits, storage| {
                    edits.extend(archive);
                    commit(edits, storage)
                },
            )
            .is_some_and(|(applied, changes)| {
                debug_assert!(changes.is_empty());
                applied
            });
        }
        MenuTarget::Native(change) => change,
        MenuTarget::Cell(cell) | MenuTarget::LinkedDevice(cell) => {
            return settle_content_cell(world, server, gate, cell, other, |edit, store| {
                commit(vec![edit], store)
            });
        }
    };
    let Some(port) = resolve(
        world,
        block_pos(change.position),
        change.state,
        change.face,
        change.slot,
        1,
    ) else {
        return false;
    };
    // A hopper is already admitted by the original menu table. Fence its
    // cooldown alongside the stack image just as for ticking cable transfers.
    let _tick_gate = if port.cell().ticks {
        let Some(gate) = world.try_block_entity_tick_checkpoint() else {
            return false;
        };
        Some(gate)
    } else {
        None
    };
    let delta = match change.player_end {
        PlayerEnd::Deposit { .. } => NativeDelta::Insert(&change.moved),
        PlayerEnd::Inventory | PlayerEnd::ExactInventory | PlayerEnd::Cursor => {
            NativeDelta::Extract(&change.moved)
        }
        PlayerEnd::Result { .. }
        | PlayerEnd::PlayerBucket { .. }
        | PlayerEnd::LinkedBucketResult { .. }
        | PlayerEnd::LinkedCarriedDeposit { .. }
        | PlayerEnd::LinkedFluidContainer { .. } => return false,
    };
    let applied = port.with_checkpoint(
        world,
        server,
        gate,
        &change.expected,
        delta,
        &mut other,
        |edit, store| commit(vec![edit], store),
    );
    if applied {
        port.handler.container.mark_dirty();
    }
    applied
}

fn settle_bucket(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    change: &NativeMenuTransfer,
    cells: &[ContentEntitySettlement],
    commit: impl FnOnce(Vec<Edit>, &mut dyn Storage) -> bool,
) -> bool {
    let Some(port) = resolve(
        world,
        block_pos(change.position),
        change.state,
        change.face,
        change.slot,
        1,
    ) else {
        return false;
    };
    let _tick = if port.cell().ticks {
        let Some(tick) = world.try_block_entity_tick_checkpoint() else {
            return false;
        };
        Some(tick)
    } else {
        None
    };
    let applied = crate::menu_checkpoint::transfer::block::with_fenced_destination(
        world,
        gate,
        &port.positions(),
        MixedDestination::Entities(cells),
        |server, dimension, _, checkpoints, mut edits, other| {
            port.with_edit(
                world,
                server,
                dimension,
                checkpoints,
                &change.expected,
                NativeDelta::Extract(&change.moved),
                other,
                |slot, storage| {
                    edits.push(slot);
                    commit(edits, storage)
                },
            )
        },
    )
    .is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    });
    if applied {
        port.handler.container.mark_dirty();
    }
    applied
}

fn settle_content_cell(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    cell: ContentEntitySettlement,
    other: impl super::Storage,
    commit: impl FnOnce(Edit, &mut dyn super::Storage) -> bool,
) -> bool {
    let Some(dimension) = crate::menu_checkpoint::dimension_key(world) else {
        return false;
    };
    let position = cell.position;
    let state = cell.expected.state;
    if crate::content::block_owner(state.to_block()).is_none()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    world
        .with_block_checkpoint(gate, position, |checkpoint| {
            let (mut storage, edit) = super::LiveCellStorage::prepare(
                server,
                checkpoint,
                dimension,
                [position.0.x, position.0.y, position.0.z],
                cell.expected,
                state,
                Some(cell.replacement),
                other,
            )?;
            Some(commit(edit?, &mut storage))
        })
        .is_some_and(|(applied, change)| {
            debug_assert!(change.is_none());
            applied
        })
}

fn extract_trial(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    moved: &ItemStack,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if moved.is_empty() || !expected.are_items_and_components_equal(moved) {
        return None;
    }
    archive_insert::extract_trial(
        handler,
        slot,
        expected,
        moved.item_count,
        before,
        current,
        trial,
    )
}

fn replace_trial(
    slot: usize,
    expected: &ItemStack,
    replacement: &ItemStack,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if !supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
        || !current
            .get(slot)
            .is_some_and(|stack| super::same_stack(stack, expected))
    {
        return None;
    }
    *trial.get_mut(slot)? = replacement.clone();
    let mut after = before.clone();
    after.put("Items", NbtTag::List(items(trial)));
    Some(after)
}

fn wear_trial(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    let worn = raw_worn_tool(expected)?;
    if !supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
        || !archive_insert::extract_delta(handler, slot, expected, 1, current, trial)
    {
        return None;
    }
    if !worn.is_empty() {
        // A normal count-one tool goes back to its original now-empty slot.
        // Do not swallow a tool if this native sided handler denies the return.
        let removed = trial.to_vec();
        if !insert_delta(
            handler,
            slot,
            &ItemStack::EMPTY,
            &worn,
            &removed,
            trial,
            true,
        ) {
            return None;
        }
    }
    let mut after = before.clone();
    after.put("Items", NbtTag::List(items(trial)));
    Some(after)
}

struct NativeCell {
    position: BlockPos,
    state: BlockStateId,
    entity: Arc<dyn BlockEntity>,
    chunk: SyncChunk,
    ticks: bool,
}

impl NativeCell {
    fn capture(world: &World, position: BlockPos, version: u8) -> Option<Self> {
        let state = world.get_block_state_id_if_loaded(&position)?;
        let entity = world.get_block_entity(&position)?;
        let kind = entity.resource_location();
        let ticks = ticking_inventory(kind) || (version >= 3 && kind == "minecraft:crafter");
        // Do not unpack deferred loot or invoke a native placement/output hook.
        if !ticks || version < 2 {
            let mut image = NbtCompound::new();
            entity.write_internal(&mut image);
            if !supported(&image) {
                return None;
            }
        }
        if entity.has_loot_table() {
            return None;
        }
        let chunk = world
            .level
            .read_chunk_sync(&position.chunk_position(), Arc::clone)?;
        Some(Self {
            position,
            state,
            entity,
            chunk,
            ticks,
        })
    }

    /// Check the topology and live identity again inside the pinned world fence.
    fn still_live(&self, world: &World) -> bool {
        let (chunk_pos, relative) = self.position.chunk_and_chunk_relative_position();
        self.chunk.section.get_block_absolute_y(
            relative.x as usize,
            relative.y,
            relative.z as usize,
        ) == Some(self.state)
            && world
                .block_entities
                .get(&chunk_pos)
                .and_then(|entities| entities.get(&self.position).cloned())
                .is_some_and(|live| Arc::ptr_eq(&live, &self.entity))
            && world
                .custom_block_entity_data
                .get(&self.position)
                .is_none_or(|data| data.is_empty())
            && !self.entity.has_loot_table()
    }
}

pub(super) fn ticking_inventory(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" | "minecraft:hopper"
    )
}

struct ResolvedSlot {
    cells: Vec<NativeCell>,
    index: usize,
    handler: Handler,
    physical: usize,
}

/// Resolve the same right-before-left order as vanilla `CompoundContainer`,
/// without invoking the ordinary loot-generating chest handler.
fn resolve(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    face: u8,
    logical: u32,
    version: u8,
) -> Option<ResolvedSlot> {
    let side = if face == NO_FACE {
        None
    } else {
        Some(*BlockDirection::all().get(usize::from(face))?)
    };
    let first = NativeCell::capture(world, position, version)?;
    if first.state.as_u32() != expected_state {
        return None;
    }
    let block = first.state.to_block();
    let mut cells = vec![first];
    if block.id == Block::CHEST.id || block.id == Block::TRAPPED_CHEST.id {
        let order = super::chest_positions_with(position, |pos| {
            if pos == position {
                return Some(cells[0].state);
            }
            let cell = NativeCell::capture(world, pos, version)?;
            let state = cell.state;
            cells.push(cell);
            Some(state)
        })?;
        // Both captured halves remain pinned, even when only one is edited.
        if order[0] != position {
            cells.swap(0, 1);
        }
    }
    let mut logical = logical;
    for (index, cell) in cells.iter().enumerate() {
        let handler = Handler {
            container: cell.entity.clone().get_container()?,
            side,
        };
        let count = u32::try_from(handler.slots()).ok()?;
        if logical < count {
            let physical = handler.slot(logical)?;
            return Some(ResolvedSlot {
                cells,
                index,
                handler,
                physical,
            });
        }
        logical -= count;
    }
    None
}

fn transfer_stacks(expected: Str, moved: Str) -> Option<(ItemStack, ItemStack)> {
    let expected = if expected.len == 0 {
        ItemStack::EMPTY.clone()
    } else {
        read_exact_stack(expected).filter(|stack| !stack.is_empty())?
    };
    let moved = read_exact_stack(moved).filter(|stack| !stack.is_empty())?;
    Some((expected, moved))
}

unsafe extern "C" fn compare_archive(
    raw: WorldRef,
    native: *const abi::LinkedItemSlot,
    moved: Str,
    insert: bool,
    guard: *const abi::OutputCellGuard,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: descriptors and the world are borrowed through this call.
    unsafe { compare_archive_guarded(raw, native, moved, insert, guard, None, archive) }
}

unsafe extern "C" fn compare_archive_pair(
    raw: WorldRef,
    native: *const abi::LinkedItemSlot,
    moved: Str,
    insert: bool,
    first: *const abi::OutputCellGuard,
    second: *const abi::OutputCellGuard,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: caller provides the second descriptor for this synchronous action.
    let Some(second) = (unsafe { second.as_ref() }) else {
        return false;
    };
    // SAFETY: all descriptors and the world remain borrowed through this call.
    unsafe { compare_archive_guarded(raw, native, moved, insert, first, Some(second), archive) }
}

// A paired provider cannot bind an unrelated cell or saved archive to a native
// slot. The two registered logical halves must agree, face into each other,
// and belong to the module that registered the existing archive.
fn reciprocal_bank_guards(
    a: &abi::OutputCellGuard,
    b: &abi::OutputCellGuard,
    key: u64,
) -> Option<()> {
    let one = pumpkin_data::content::state(a.state)?;
    let two = pumpkin_data::content::state(b.state)?;
    let block = BlockStateId::from_runtime_id(a.state)?;
    let owner = crate::module(crate::content::owner(block)?)?.id;
    let archive = saved_data::transfer_key_name(key)?;
    if archive.split_once(':')?.0 != owner
        || one.block.id != two.block.id
        || one.properties.get("type")? != "right"
        || two.properties.get("type")? != "left"
        || one.properties.len() != two.properties.len()
        || one
            .properties
            .iter()
            .any(|(k, v)| !matches!(k, "type" | "waterlogged") && two.properties.get(k) != Some(v))
    {
        return None;
    }
    reciprocal_positions(one.properties.get("facing")?, a.position, b.position).then_some(())
}

fn reciprocal_positions(facing: &str, right: Pos, left: Pos) -> bool {
    let (dx, dz) = match facing {
        "north" => (-1, 0),
        "east" => (0, -1),
        "south" => (1, 0),
        "west" => (0, 1),
        _ => return false,
    };
    right.y == left.y
        && right.x.checked_add(dx) == Some(left.x)
        && right.z.checked_add(dz) == Some(left.z)
}

unsafe fn compare_archive_guarded(
    raw: WorldRef,
    native: *const abi::LinkedItemSlot,
    moved: Str,
    insert: bool,
    guard: *const abi::OutputCellGuard,
    second: Option<&abi::OutputCellGuard>,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the ABI caller borrows the world and all three descriptors for this call.
    let (Some(world), Some(native), Some(guard), Some(archive)) = (
        unsafe { world(raw) },
        unsafe { native.as_ref() },
        unsafe { guard.as_ref() },
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    if let Some(second) = second
        && (!archive.expected_present
            || reciprocal_bank_guards(guard, second, archive.key).is_none())
    {
        return false;
    }
    let (Some((expected, moved)), Some(guard), Some(archive)) = (
        transfer_stacks(native.expected, moved),
        decode_guard(guard),
        crate::block_output::archive_edit(archive),
    ) else {
        return false;
    };
    let second = match second {
        Some(second) => match decode_guard(second) {
            Some(cell) => Some(cell),
            None => return false,
        },
        None => None,
    };
    let pair;
    let cells = if let Some(second) = second {
        pair = [guard, second];
        pair.as_slice()
    } else {
        std::slice::from_ref(&guard)
    };
    settle_native::<3>(
        world,
        block_pos(native.position),
        native.state,
        native.face,
        native.slot,
        &expected,
        if insert {
            NativeDelta::Insert(&moved)
        } else {
            NativeDelta::Extract(&moved)
        },
        MixedDestination::GuardedEntities(cells),
        Some(archive),
    )
}

/// Applies one released raw wear step to an exact native tool.
///
/// Uses `setDamageValue`, not native damage/Unbreaking. The exact max-value
/// tool is returned and the next use consumes it.
fn raw_worn_tool(expected: &ItemStack) -> Option<ItemStack> {
    let max = expected.get_max_damage().filter(|&max| max > 0)?;
    if expected.item_count != 1
        || expected.is_empty()
        || expected.is_unbreakable()
        || expected
            .get_data_component::<pumpkin_data::data_component_impl::DamageImpl>()
            .is_none()
        || !(0..=max).contains(&expected.get_damage())
    {
        return None;
    }
    let Some(damage) = expected.get_damage().checked_add(1) else {
        return Some(ItemStack::EMPTY.clone());
    };
    if damage > max {
        return Some(ItemStack::EMPTY.clone());
    }
    let mut next = expected.clone();
    next.set_damage(damage);
    Some(next)
}

unsafe extern "C" fn can_wear_raw_tool(stack: Str) -> bool {
    read_exact_stack(stack)
        .as_ref()
        .and_then(raw_worn_tool)
        .is_some()
}

unsafe extern "C" fn compare_archive_wear(
    raw: WorldRef,
    native: *const abi::LinkedItemSlot,
    guard: *const abi::OutputCellGuard,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: every descriptor and slice is borrowed only for the call.
    let (Some(world), Some(native), Some(guard), Some(archive)) = (
        unsafe { world(raw) },
        unsafe { native.as_ref() },
        unsafe { guard.as_ref() },
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some() {
        return false;
    }
    let (Some(expected), Some(guard)) = (read_exact_stack(native.expected), decode_guard(guard))
    else {
        return false;
    };
    let cells = std::slice::from_ref(&guard);
    let (Some(owner), Some(archive)) = (
        crate::content::owner(guard.expected.state),
        crate::block_output::owned_guarded_archive(raw, cells, archive),
    ) else {
        return false;
    };
    let source = block_pos(native.position);
    if !crate::content::owns_content_item(owner, expected.item.id)
        || raw_worn_tool(&expected).is_none()
        || BlockDirection::from_index(native.face).is_none_or(|face| {
            let step = face.to_offset();
            source.0.x.checked_add(step.x) != Some(guard.position.0.x)
                || source.0.y.checked_add(step.y) != Some(guard.position.0.y)
                || source.0.z.checked_add(step.z) != Some(guard.position.0.z)
        })
    {
        return false;
    }
    settle_native::<3>(
        world,
        source,
        native.state,
        native.face,
        native.slot,
        &expected,
        NativeDelta::RawWear,
        MixedDestination::GuardedEntities(cells),
        Some(archive),
    )
}

unsafe extern "C" fn compare_archive_debit(
    raw: WorldRef,
    native: *const abi::LinkedItemSlot,
    moved: Str,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::GuardedArchiveWitness,
) -> bool {
    if cells.is_null() || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return false;
    }
    // SAFETY: the SDK lends the world, descriptors and guard array for this call.
    let (Some(world), Some(native), cells, Some(archive)) = (unsafe {
        (
            world(raw),
            native.as_ref(),
            std::slice::from_raw_parts(cells, count),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    if archive.expected.ptr.is_null()
        || !(1..=abi::MAX_SAVED_DATA_BYTES).contains(&archive.expected.len)
    {
        return false;
    }
    let (Some((expected, removed)), Some(cells), Some(key)) = (
        transfer_stacks(native.expected, moved),
        cells
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
        saved_data::output_archive_key(archive.key),
    ) else {
        return false;
    };
    let Some(owner) = crate::content::owner(cells[0].expected.state) else {
        return false;
    };
    let Some(module) = crate::module(owner) else {
        return false;
    };
    if key
        .split_once(':')
        .is_none_or(|(namespace, _)| namespace != module.id)
        || cells.iter().any(|cell| {
            crate::content::owner(cell.expected.state) != Some(owner)
                || cell.expected.entity.as_ref() != Some(&cell.replacement)
        })
    {
        return false;
    }
    let pos = block_pos(native.position);
    let nearby = cells.iter().any(|cell| {
        let p = cell.position.0;
        let v = pos.0;
        p.x.abs_diff(v.x)
            .saturating_add(p.y.abs_diff(v.y))
            .saturating_add(p.z.abs_diff(v.z))
            == 1
    });
    let admitted = (nearby && crate::content::in_owned_tick(raw, owner))
        || crate::content::admits_hopper_archive_debit(raw, owner, native, moved, &cells);
    if !admitted {
        return false;
    }
    let witness = saved_data::ArchiveWitness {
        key,
        // SAFETY: length and pointer were checked; the bytes are borrowed through settlement.
        expected: unsafe { archive.expected.bytes() },
    };
    settle_native_with_archive::<3>(
        world,
        pos,
        native.state,
        native.face,
        native.slot,
        &expected,
        NativeDelta::Extract(&removed),
        MixedDestination::GuardedEntities(&cells),
        NativeArchive::Witness(&witness),
    )
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare<const VERSION: u8, const GUARDED_DEBIT: bool>(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    expected_state: u32,
    expected: Str,
    moved: Str,
    insert: bool,
    entities: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    if (GUARDED_DEBIT && insert)
        || raw.is_null()
        || entities.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
    {
        return false;
    }
    let Some((expected, moved)) = transfer_stacks(expected, moved) else {
        return false;
    };
    // SAFETY: the ABI caller borrows the world and initialized edit array for this call.
    let (Some(world), entities) = (unsafe { world(raw) }, unsafe {
        std::slice::from_raw_parts(entities, count)
    }) else {
        return false;
    };
    let Some(content) = entities
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    settle_native::<VERSION>(
        world,
        block_pos(position),
        expected_state,
        face,
        slot,
        &expected,
        if insert {
            NativeDelta::Insert(&moved)
        } else {
            NativeDelta::Extract(&moved)
        },
        if GUARDED_DEBIT {
            MixedDestination::GuardedEntities(&content)
        } else {
            MixedDestination::Entities(&content)
        },
        None,
    )
}

#[derive(Clone, Copy)]
enum NativeDelta<'a> {
    Insert(&'a ItemStack),
    Batch(&'a [batch::Credit], bool),
    Extract(&'a ItemStack),
    Replace(&'a ItemStack),
    RawWear,
}

/// The dispenser tick supplies the exact selected native slot. No sided transfer or loot unpacking.
pub fn replace_dispenser_slot(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    slot: u32,
    expected: &ItemStack,
    replacement: &ItemStack,
    content: ContentEntitySettlement,
) -> bool {
    settle_native::<1>(
        world,
        position,
        expected_state,
        NO_FACE,
        slot,
        expected,
        NativeDelta::Replace(replacement),
        MixedDestination::Entities(&[content]),
        None,
    )
}

impl ResolvedSlot {
    fn positions(&self) -> Vec<BlockPos> {
        self.cells.iter().map(|cell| cell.position).collect()
    }

    fn cell(&self) -> &NativeCell {
        &self.cells[self.index]
    }

    /// Pin both halves of a double chest, even when only one is edited.
    #[allow(clippy::too_many_arguments)]
    fn with_checkpoint(
        &self,
        world: &World,
        server: &Server,
        gate: &tokio::sync::MutexGuard<'_, ()>,
        expected: &ItemStack,
        delta: NativeDelta<'_>,
        other: &mut dyn Storage,
        commit: impl FnOnce(Edit, &mut dyn Storage) -> bool,
    ) -> bool {
        let Some(dimension) = crate::menu_checkpoint::dimension_key(world) else {
            return false;
        };
        world
            .with_block_checkpoints(gate, &self.positions(), |checkpoints| {
                self.with_edit(
                    world,
                    server,
                    &dimension,
                    checkpoints,
                    expected,
                    delta,
                    other,
                    commit,
                )
            })
            .is_some_and(|(applied, changes)| {
                debug_assert!(changes.is_empty());
                applied
            })
    }

    /// Keep the exact native trial locked until all other participants have
    /// committed. Both mixed and linked transfers use this same preimage.
    #[allow(clippy::too_many_arguments)]
    fn with_edit(
        &self,
        world: &World,
        server: &Server,
        dimension: &str,
        checkpoints: &[BlockCellCheckpoint<'_>],
        expected: &ItemStack,
        delta: NativeDelta<'_>,
        other: &mut dyn Storage,
        commit: impl FnOnce(Edit, &mut dyn Storage) -> bool,
    ) -> bool {
        if !self.cells.iter().all(|cell| cell.still_live(world)) {
            return false;
        }
        let cell = self.cell();
        let checkpoint = &checkpoints[self.index];
        let target = Target::Block {
            dimension: dimension.to_owned(),
            pos: [cell.position.0.x, cell.position.0.y, cell.position.0.z],
        };
        let mut commit = Some(commit);
        self.trial(expected, delta, &mut |before, after| {
            let Ok(mut records) = cell.chunk.pending_block_entities.lock() else {
                return false;
            };
            records.insert(cell.position, before.clone());
            drop(records);
            if wait(server, checkpoint.flush()).is_err() {
                return false;
            }
            let edit = Edit {
                target: target.clone(),
                before: Some(Nbt::from(before.clone()).write_canonical().to_vec()),
                after: Some(Nbt::from(after.clone()).write_canonical().to_vec()),
            };
            let mut storage = NativeStorage {
                server,
                checkpoint,
                chunk: &cell.chunk,
                position: cell.position,
                target: target.clone(),
                other: &mut *other,
            };
            commit
                .take()
                .is_some_and(|commit| commit(edit, &mut storage))
        })
    }

    fn trial(
        &self,
        expected: &ItemStack,
        delta: NativeDelta<'_>,
        persist: &mut dyn FnMut(&NbtCompound, &NbtCompound) -> bool,
    ) -> bool {
        let cell = self.cell();
        let handler = &self.handler;
        let physical = self.physical;
        if cell.ticks {
            return cell.entity.try_inventory_checkpoint(
                &mut |current, trial| {
                    match delta {
                        // The face and logical slot were resolved before locking.
                        NativeDelta::Insert(moved) => archive_insert::insert_delta(
                            handler, physical, expected, moved, current, trial, false,
                        ),
                        NativeDelta::Extract(moved) => {
                            expected.are_items_and_components_equal(moved)
                                && archive_insert::extract_delta(
                                    handler,
                                    physical,
                                    expected,
                                    moved.item_count,
                                    current,
                                    trial,
                                )
                        }
                        NativeDelta::Replace(_) | NativeDelta::Batch(..) | NativeDelta::RawWear => {
                            false
                        }
                    }
                },
                persist,
            );
        }
        let mut before = NbtCompound::new();
        cell.entity.write_internal(&mut before);
        handler
            .container
            .try_update_inventory(&mut |current, trial| {
                let after = match delta {
                    NativeDelta::Insert(moved) => {
                        insert_trial(handler, physical, expected, moved, &before, current, trial)
                    }
                    NativeDelta::Batch(credits, require_empty) => {
                        batch::trial(handler, credits, require_empty, &before, current, trial)
                    }
                    NativeDelta::Extract(moved) => {
                        extract_trial(handler, physical, expected, moved, &before, current, trial)
                    }
                    NativeDelta::Replace(replacement) => {
                        replace_trial(physical, expected, replacement, &before, current, trial)
                    }
                    NativeDelta::RawWear => {
                        wear_trial(handler, physical, expected, &before, current, trial)
                    }
                };
                after.is_some_and(|after| persist(&before, &after))
            })
    }
}

#[allow(clippy::too_many_arguments)]
fn settle_native<const VERSION: u8>(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    face: u8,
    slot: u32,
    expected: &ItemStack,
    delta: NativeDelta<'_>,
    destination: MixedDestination<'_>,
    archive: Option<Edit>,
) -> bool {
    settle_native_with_archive::<VERSION>(
        world,
        position,
        expected_state,
        face,
        slot,
        expected,
        delta,
        destination,
        archive.map_or(NativeArchive::None, NativeArchive::Edit),
    )
}

enum NativeArchive<'a> {
    None,
    Edit(Edit),
    Witness(&'a saved_data::ArchiveWitness<'a>),
}

#[allow(clippy::too_many_arguments)]
fn settle_native_with_archive<const VERSION: u8>(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    face: u8,
    slot: u32,
    expected: &ItemStack,
    delta: NativeDelta<'_>,
    destination: MixedDestination<'_>,
    archive: NativeArchive<'_>,
) -> bool {
    let Some(port) = resolve(world, position, expected_state, face, slot, VERSION) else {
        return false;
    };
    let cell = port.cell();
    if matches!(delta, NativeDelta::Batch(..)) && !batch::admitted(&port) {
        return false;
    }
    if matches!(delta, NativeDelta::Replace(_)) && cell.state.to_block().id != Block::DISPENSER.id {
        return false;
    }
    if matches!(delta, NativeDelta::RawWear) && cell.ticks {
        // The actual port must support extracting and reinserting the same
        // exact physical slot. Ticking/output-only handlers are not admitted.
        return false;
    }
    let _tick_gate = if cell.ticks {
        let Some(gate) = world.try_block_entity_tick_checkpoint() else {
            return false;
        };
        Some(gate)
    } else {
        None
    };
    let applied = with_mixed_destination(
        world,
        &port.positions(),
        destination,
        |server, dimension, _, checkpoints, mut edits, other| {
            let witness = match archive {
                NativeArchive::None => None,
                NativeArchive::Edit(archive) => {
                    edits.push(archive);
                    None
                }
                NativeArchive::Witness(witness) => Some(witness),
            };
            port.with_edit(
                world,
                server,
                dimension,
                checkpoints,
                expected,
                delta,
                other,
                |edit, storage| {
                    edits.push(edit);
                    commit_native_edits(world, edits, storage, witness)
                },
            )
        },
    );
    if applied {
        port.handler.container.mark_dirty();
    }
    applied
}

fn commit_item_edits(world: &World, edits: Vec<Edit>, storage: &mut dyn Storage) -> bool {
    commit_native_edits(world, edits, storage, None)
}

fn commit_native_edits(
    world: &World,
    edits: Vec<Edit>,
    mut storage: &mut dyn Storage,
    witness: Option<&saved_data::ArchiveWitness<'_>>,
) -> bool {
    let decision = Transfer {
        id: uuid::Uuid::new_v4(),
        edits,
    };
    let path = saved_data::world_save_path(world);
    let outcome = if let Some(witness) = witness {
        saved_data::commit_archive_witness_transfer(&path, &decision, &mut storage, witness)
    } else {
        saved_data::commit_transfer(&path, &decision, &mut storage)
    };
    match outcome {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("mixed native item transfer requires recovery")
        }
    }
}

/// One exact native-sided source pays the placement chosen by the ordinary
/// block registry for its real colocated machine, all under one journal.
pub static MACHINE_NATIVE_ITEM_PLACEMENT: abi::MachineNativeItemPlacementV1 =
    abi::MachineNativeItemPlacementV1 {
        size: size_of::<abi::MachineNativeItemPlacementV1>(),
        place: place_machine_native_item,
    };

const MACHINE_FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn machine_step(pos: BlockPos, face: u8) -> Option<BlockPos> {
    let (x, y, z) = match face {
        0 => (0, -1, 0),
        1 => (0, 1, 0),
        2 => (0, 0, -1),
        3 => (0, 0, 1),
        4 => (-1, 0, 0),
        5 => (1, 0, 0),
        _ => return None,
    };
    Some(BlockPos::new(
        pos.0.x.checked_add(x)?,
        pos.0.y.checked_add(y)?,
        pos.0.z.checked_add(z)?,
    ))
}

fn machine_neighbors(a: BlockPos, b: BlockPos) -> bool {
    (0..6).any(|face| machine_step(a, face) == Some(b))
}

fn machine_guard_facing(cell: &ContentEntitySettlement, facing: u8) -> bool {
    let Some(state) = pumpkin_data::content::state(cell.expected.state.as_u32()) else {
        return false;
    };
    MACHINE_FACES
        .get(usize::from(facing))
        .is_some_and(|name| state.properties.get("facing") == Some(*name))
}

fn machine_placement_route(
    raw: WorldRef,
    cells: &[ContentEntitySettlement; 3],
    source: BlockPos,
    source_face: u8,
    dest: BlockPos,
    dest_face: u8,
) -> bool {
    let [machine, controller, external] = cells;
    let locations = [
        machine.position,
        controller.position,
        external.position,
        source,
        dest,
    ];
    if locations
        .iter()
        .enumerate()
        .any(|(i, pt)| locations[..i].contains(pt))
    {
        return false;
    }
    cells.iter().all(|guard| {
        guard.expected.entity.as_ref() == Some(&guard.replacement)
            && crate::content::owns_block_in_tick(raw, guard.expected.state)
    }) && machine_guard_facing(machine, dest_face ^ 1)
        && machine_guard_facing(external, source_face ^ 1)
        && machine_neighbors(controller.position, machine.position)
        && machine_neighbors(controller.position, external.position)
        && machine_step(dest, dest_face) == Some(machine.position)
        && machine_step(source, source_face) == Some(external.position)
}

unsafe extern "C" fn place_machine_native_item(
    raw: WorldRef,
    debit: *const abi::NativeContainerDebit,
    guards: *const abi::ContentEntityEdit,
    guard_count: usize,
    position: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
) -> bool {
    use pumpkin_protocol::{codec::var_int::VarInt, java::server::play::SUseItemOn};
    use pumpkin_util::math::vector3::Vector3;

    if guard_count != 3
        || guards.is_null()
        || face >= 6
        || !yaw.is_finite()
        || !(-90.0..=90.0).contains(&pitch)
        || hit.0.iter().any(|value| !(0.0..=1.0).contains(value))
    {
        return false;
    }
    // SAFETY: the caller supplies three initialized guards and a borrowed
    // native slot and live world for this synchronous callback.
    let (Some(world), Some(debit), guards) = (unsafe {
        (
            world(raw).and_then(crate::content::shared),
            debit.as_ref(),
            std::slice::from_raw_parts(guards, guard_count),
        )
    }) else {
        return false;
    };
    if debit.count != 1
        || debit.face >= 6
        || BlockStateId::from_runtime_id(debit.state)
            .is_none_or(|state| state.to_block().id != Block::BARREL.id)
    {
        return false;
    }
    let [machine, controller, external] = guards else {
        return false;
    };
    let (Some(machine), Some(controller), Some(external)) = (
        decode_participant(machine),
        decode_participant(controller),
        decode_participant(external),
    ) else {
        return false;
    };
    let cells = [machine, controller, external];
    let (source, dest) = (block_pos(debit.position), block_pos(position));
    if !machine_placement_route(raw, &cells, source, debit.face, dest, face)
        || !world
            .get_block_state_id_if_loaded(&dest)
            .is_some_and(|state| state.to_state().is_air())
    {
        return false;
    }
    let Some(expected) = read_exact_stack(debit.expected).filter(|stack| !stack.is_empty()) else {
        return false;
    };
    let moved = expected.copy_with_count(1);
    // The separate stand-in post-placement hook is not covered by this
    // native-selected block-cell plan and cannot represent the paid result.
    if moved
        .get_custom_data(crate::NAMESPACE, crate::ITEM_BLOCK_KEY)
        .is_some()
    {
        return false;
    }
    let Some(direction) = BlockDirection::all().get(usize::from(face)).copied() else {
        return false;
    };
    let packet = SUseItemOn {
        hand: VarInt(0),
        position: dest,
        face: VarInt(i32::from(direction.to_index())),
        cursor_pos: Vector3::new(hit.0[0] as f32, hit.0[1] as f32, hit.0[2] as f32),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(0),
    };
    world.block_registry.place_block_at_plan_journaled(
        &world,
        &moved,
        &packet,
        direction,
        yaw,
        pitch,
        &mut |plan| {
            let [target] = plan else {
                return false;
            };
            if target.position != dest || !target.before.to_state().is_air() {
                return false;
            }
            settle_native::<1>(
                &world,
                source,
                debit.state,
                debit.face,
                debit.slot,
                &expected,
                NativeDelta::Extract(&moved),
                MixedDestination::GuardedPlacement {
                    participants: &cells,
                    plan,
                },
                None,
            )
        },
    )
}

/// Reject impossible or inverted geometry at the same boundary used by the
/// actual signed network destination; no unpinned vertical fallback.
#[cfg(test)]
mod machine_placement_geometry_tests {
    use super::{BlockPos, machine_neighbors, machine_step};

    #[test]
    fn six_physical_faces_are_reciprocal_and_adjacent_only() -> Result<(), &'static str> {
        let center = BlockPos::new(0, 101, 0);
        for face in 0..6 {
            let adjacent = machine_step(center, face).ok_or("valid face")?;
            assert!(machine_neighbors(center, adjacent));
            assert_eq!(machine_step(adjacent, face ^ 1), Some(center));
            assert_ne!(machine_step(adjacent, face), Some(center));
        }
        assert!(!machine_neighbors(center, center));
        assert!(!machine_neighbors(center, BlockPos::new(0, 101, 2)));
        assert!(!machine_neighbors(center, BlockPos::new(1, 101, 1)));
        assert_eq!(machine_step(center, 6), None);
        assert_eq!(machine_step(BlockPos::new(i32::MAX, 101, 0), 5), None);
        Ok(())
    }
}

#[cfg(test)]
mod raw_wear_tests {
    use super::raw_worn_tool;
    use pumpkin_data::{data_component_impl::CustomDataImpl, item::Item, item_stack::ItemStack};
    use pumpkin_nbt::compound::NbtCompound;

    #[test]
    fn raw_use_keeps_max_tool_then_consumes_it() -> Result<(), &'static str> {
        let mut tool = ItemStack::new(1, &Item::IRON_PICKAXE);
        let max = tool.get_max_damage().ok_or("damageable pickaxe")?;
        tool.set_damage(max - 1);
        let mut custom = NbtCompound::new();
        custom.put_int("PaidTubeControl", 41);
        tool.set_data_component(CustomDataImpl::new(custom));
        let exact = raw_worn_tool(&tool).ok_or("one valid wear")?;
        assert_eq!(exact.get_damage(), max);
        let custom = exact
            .get_data_component::<CustomDataImpl>()
            .ok_or("retained mark")?;
        assert_eq!(custom.data.get_int("PaidTubeControl"), Some(41));
        assert_eq!(tool.get_damage(), max - 1);
        assert!(raw_worn_tool(&exact).ok_or("final wear")?.is_empty());
        assert!(raw_worn_tool(&ItemStack::new(1, &Item::STONE)).is_none());
        Ok(())
    }
}

#[cfg(test)]
mod linked_plain_buckets {
    use super::{ItemStack, NbtCompound, Str, abi, plain_fluid_bucket_after};
    use pumpkin_data::{data_component_impl::CustomDataImpl, item::Item};

    fn payment(fluid: &'static str, fill: bool) -> abi::LinkedFluidContainerEdit {
        abi::LinkedFluidContainerEdit {
            fluid: Str::from(fluid),
            components: Str::EMPTY,
            amount: 1000,
            fill_container: fill,
            source_slot: -1,
            expected_slot: Str::EMPTY,
        }
    }

    #[test]
    fn plain_linked_buckets_are_exact_native_units_in_both_directions() -> Result<(), &'static str>
    {
        let bucket = ItemStack::new(1, &Item::BUCKET);
        for (id, filled) in [
            ("minecraft:water", &Item::WATER_BUCKET),
            ("minecraft:lava", &Item::LAVA_BUCKET),
        ] {
            let wet =
                plain_fluid_bucket_after(&bucket, &payment(id, true)).ok_or("fill refused")?;
            assert!(wet.are_equal(&ItemStack::new(1, filled)));
            let dry = plain_fluid_bucket_after(&wet, &payment(id, false)).ok_or("drain refused")?;
            assert!(dry.are_equal(&bucket));
        }
        assert!(plain_fluid_bucket_after(&bucket, &payment("create:honey", true)).is_none());
        let mut short = payment("minecraft:water", true);
        short.amount = 999;
        assert!(plain_fluid_bucket_after(&bucket, &short).is_none());
        assert!(
            plain_fluid_bucket_after(
                &ItemStack::new(1, &Item::LAVA_BUCKET),
                &payment("minecraft:water", false)
            )
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn marked_or_stacked_buckets_cannot_be_replaced_with_a_plain_unit() {
        let water = payment("minecraft:water", true);
        assert!(plain_fluid_bucket_after(&ItemStack::new(2, &Item::BUCKET), &water).is_none());
        let mut marked = ItemStack::new(1, &Item::BUCKET);
        let mut custom = NbtCompound::new();
        custom.put_int("Marker", 7711);
        marked.set_data_component(CustomDataImpl::new(custom));
        assert!(plain_fluid_bucket_after(&marked, &water).is_none());
    }
}

#[cfg(test)]
mod paired_chest_guards {
    use super::{Pos, reciprocal_positions};
    #[test]
    fn each_right_half_faces_its_one_reciprocal_partner() {
        let right = Pos { x: 4, y: 70, z: 9 };
        for (facing, x, z) in [
            ("north", 3, 9),
            ("east", 4, 8),
            ("south", 5, 9),
            ("west", 4, 10),
        ] {
            let left = Pos { x, y: 70, z };
            assert!(reciprocal_positions(facing, right, left));
            assert!(!reciprocal_positions(facing, left, right));
            assert!(!reciprocal_positions(facing, right, Pos { y: 69, ..left }));
        }
        assert!(!reciprocal_positions(
            "north",
            Pos {
                x: i32::MIN,
                ..right
            },
            Pos {
                x: i32::MAX,
                ..right
            }
        ));
    }
}
