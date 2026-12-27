//! Player actions backed by a storage endpoint in this save.
use super::{End, NativeDelta, commit_item_edits, shared_server};
use crate::{
    containers::{ground_insert::with_ground, mixed::player_placement},
    content::{block_owner, world},
    menu_checkpoint::transfer::block::{MixedDestination, with_fenced_destination},
    player_transactions::pickup_owner,
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, EntityRef, PlayerRef, Pos, Str, WorldRef};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::BlockStateId;

mod ender_pickup;
mod pickup;

pub static LINKED_ITEM_ACTIONS: abi::LinkedItemActionsV1 =
    prefix(size_of::<abi::LinkedItemActionsV1>());

pub static LINKED_ITEM_ACTIONS_V2: abi::LinkedItemActionsV2 =
    prefix_v2(size_of::<abi::LinkedItemActionsV2>());

pub static LINKED_ITEM_ACTIONS_V3: abi::LinkedItemActionsV3 = abi::LinkedItemActionsV3 {
    base: prefix_v2(size_of::<abi::LinkedItemActionsV3>()),
    snapshot_pickup_ender: ender_pickup::snapshot,
    collect_with_ender: ender_pickup::collect,
};

const fn prefix_v2(size: usize) -> abi::LinkedItemActionsV2 {
    abi::LinkedItemActionsV2 {
        base: prefix(size),
        collect_provider: pickup::collect_provider,
    }
}

const fn prefix(size: usize) -> abi::LinkedItemActionsV1 {
    abi::LinkedItemActionsV1 {
        size,
        place,
        collect,
    }
}

unsafe extern "C" fn place(
    source: WorldRef,
    debit: *const abi::LinkedItemSlot,
    cell: *const abi::ContentEntityEdit,
    moved: Str,
    player: PlayerRef,
    position: Pos,
    before: u32,
    after: u32,
) -> bool {
    // SAFETY: the caller lends both handles and each non-null descriptor for this call.
    let (Some(source), Some(player), debit, cell) = (unsafe {
        (
            world(source),
            crate::native::player(player),
            debit.as_ref(),
            cell.as_ref(),
        )
    }) else {
        return false;
    };
    let destination = player.world();
    if std::ptr::eq(source, destination.as_ref()) || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let (Some(server), Some(moved), Some(before), Some(after)) = (
        shared_server(source, &destination),
        read_exact_stack(moved),
        BlockStateId::from_runtime_id(before),
        BlockStateId::from_runtime_id(after),
    ) else {
        return false;
    };
    let Some(port) = End::decode(source, debit, cell) else {
        return false;
    };
    let Some(placement) = player_placement(&destination, player, &moved, position, before, after)
    else {
        return false;
    };
    let notify = port.inventory();
    let outcome = {
        let _ticks = if port.ticks() {
            let Some(guard) = source.try_block_entity_tick_checkpoint() else {
                return false;
            };
            Some(guard)
        } else {
            None
        };
        let (Some(source_gate), Some(destination_gate)) = (
            source.try_entity_checkpoint(),
            destination.try_entity_checkpoint(),
        ) else {
            return false;
        };
        if player.get_entity().is_removed()
            || !std::ptr::eq(destination.as_ref(), player.world().as_ref())
        {
            return false;
        }
        with_fenced_destination(
            &destination,
            &destination_gate,
            &[],
            MixedDestination::Placement(&placement),
            |_, _, _, _, mut edits, storage| {
                port.settle(
                    source,
                    &server,
                    &source_gate,
                    NativeDelta::Extract(&moved),
                    storage,
                    |debit, storage| {
                        edits.push(debit);
                        commit_item_edits(source, edits, storage)
                    },
                )
            },
        )
    };
    let Some((true, changes)) = outcome else {
        return false;
    };
    for change in changes {
        change.publish(&destination);
    }
    if let Some(inventory) = notify {
        inventory.mark_dirty();
    }
    true
}

unsafe extern "C" fn collect(
    raw: WorldRef,
    entity: EntityRef,
    expected: Str,
    amount: u32,
    destination: WorldRef,
    credit: *const abi::LinkedItemSlot,
    cell: *const abi::ContentEntityEdit,
) -> bool {
    let Some(owner) = pickup_owner(raw, entity) else {
        return false;
    };
    // SAFETY: pickup dispatch keeps the ground entity and its world alive.
    // The caller lends the destination and its descriptors for the same call.
    let (Some(source), Some(destination), credit, cell) = (unsafe {
        (
            world(raw),
            world(destination),
            credit.as_ref(),
            cell.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(server) = shared_server(source, destination) else {
        return false;
    };
    let Some(port) = End::decode(destination, credit, cell) else {
        return false;
    };
    if let End::Content(cell) = &port
        && block_owner(cell.expected.state.to_block()) != Some(owner)
    {
        return false;
    }
    let notify = port.inventory();
    let result = with_ground(
        raw,
        entity,
        expected,
        amount,
        |mut storage, debit, offered| {
            let _ticks = if port.ticks() {
                Some(destination.try_block_entity_tick_checkpoint()?)
            } else {
                None
            };
            let remote_gate = if std::ptr::eq(source, destination) {
                None
            } else {
                Some(destination.try_entity_checkpoint()?)
            };
            let gate = remote_gate.as_ref().unwrap_or(storage.gate);
            port.settle(
                destination,
                &server,
                gate,
                NativeDelta::Insert(offered),
                &mut storage,
                |credit, storage| commit_item_edits(source, vec![debit, credit], storage),
            )
            .then_some(())
        },
    );
    if result.is_some()
        && let Some(inventory) = notify
    {
        inventory.mark_dirty();
    }
    result.is_some()
}
