//! One journal decision across inventory endpoints in different dimensions.
use super::{
    NativeDelta, ResolvedSlot, commit_item_edits, resolve, settle_content_cell, stack_or_empty,
};
use crate::{
    content::{block_pos, world},
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Edit, Storage,
            block::{BlockStorage, ContentEntitySettlement, decode_participant},
        },
    },
    saved_data,
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{server::Server, world::World};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::inventory::Inventory;
use std::sync::Arc;

mod actions;
mod overflow;
pub use actions::{LINKED_ITEM_ACTIONS, LINKED_ITEM_ACTIONS_V2, LINKED_ITEM_ACTIONS_V3};
pub use overflow::TABLE as LINKED_OVERFLOW_DEBIT;
pub(super) use overflow::contact as provider_contact;

pub static LINKED_ITEM_TRANSFER: abi::LinkedItemTransferV1 = abi::LinkedItemTransferV1 {
    size: size_of::<abi::LinkedItemTransferV1>(),
    compare,
};

enum End {
    Native(ResolvedSlot, ItemStack),
    Content(ContentEntitySettlement),
}

impl End {
    fn decode(
        world: &World,
        slot: Option<&abi::LinkedItemSlot>,
        cell: Option<&abi::ContentEntityEdit>,
    ) -> Option<Self> {
        match (slot, cell) {
            (Some(slot), None) => {
                let expected = stack_or_empty(slot.expected)?;
                let port = resolve(
                    world,
                    block_pos(slot.position),
                    slot.state,
                    slot.face,
                    slot.slot,
                    3,
                )?;
                Some(Self::Native(port, expected))
            }
            (None, Some(cell)) => Some(Self::Content(decode_participant(cell)?)),
            _ => None,
        }
    }

    fn ticks(&self) -> bool {
        matches!(self, Self::Native(port, _) if port.cell().ticks)
    }

    fn inventory(&self) -> Option<Arc<dyn Inventory>> {
        match self {
            Self::Native(port, _) => Some(port.handler.container.clone()),
            Self::Content(_) => None,
        }
    }

    fn settle(
        self,
        world: &World,
        server: &Server,
        gate: &tokio::sync::MutexGuard<'_, ()>,
        delta: NativeDelta<'_>,
        other: &mut dyn Storage,
        commit: impl FnOnce(Edit, &mut dyn Storage) -> bool,
    ) -> bool {
        match self {
            Self::Native(port, expected) => {
                port.with_checkpoint(world, server, gate, &expected, delta, other, commit)
            }
            Self::Content(cell) => settle_content_cell(world, server, gate, cell, other, commit),
        }
    }
}

pub fn shared_server(source: &World, destination: &World) -> Option<Arc<Server>> {
    let (Some(server), Some(other), Some(from), Some(to)) = (
        source.server.upgrade(),
        destination.server.upgrade(),
        dimension_key(source),
        dimension_key(destination),
    ) else {
        return None;
    };
    if (from == to && !std::ptr::eq(source, destination))
        || !Arc::ptr_eq(&server, &other)
        || source.level.level_folder.root_folder != destination.level.level_folder.root_folder
        || server.stop_token.is_cancelled()
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let loaded = server.worlds.load();
    if ![source, destination].iter().all(|world| {
        !world.level.cancel_token.is_cancelled()
            && loaded
                .iter()
                .any(|live| std::ptr::eq(live.as_ref(), *world))
    }) {
        return None;
    }
    Some(server)
}

unsafe extern "C" fn compare(
    source: WorldRef,
    debit: *const abi::LinkedItemSlot,
    source_cell: *const abi::ContentEntityEdit,
    destination: WorldRef,
    credit: *const abi::LinkedItemSlot,
    destination_cell: *const abi::ContentEntityEdit,
    moved: Str,
) -> bool {
    // SAFETY: the caller lends the loaded worlds and each non-null descriptor for this call.
    let (Some(source), Some(destination), debit, source_cell, credit, destination_cell) = (unsafe {
        (
            world(source),
            world(destination),
            debit.as_ref(),
            source_cell.as_ref(),
            credit.as_ref(),
            destination_cell.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(server) = shared_server(source, destination) else {
        return false;
    };
    if std::ptr::eq(source, destination)
        || !crate::content::hopper_snapshots::admits_linked_payer(
            source,
            debit,
            destination,
            credit,
            moved,
        )
    {
        return false;
    }
    let Some(moved) = read_exact_stack(moved).filter(|item| !item.is_empty()) else {
        return false;
    };
    let (Some(debit), Some(credit)) = (
        End::decode(source, debit, source_cell),
        End::decode(destination, credit, destination_cell),
    ) else {
        return false;
    };
    settle(&server, source, debit, destination, credit, &moved).unwrap_or(false)
}

fn settle(
    server: &Server,
    source: &World,
    debit: End,
    destination: &World,
    credit: End,
    moved: &ItemStack,
) -> Option<bool> {
    let notify = [debit.inventory(), credit.inventory()];
    let applied = {
        // Never wait for the opposite direction. A busy world rejects the
        // whole move before either inventory is published.
        let _source_ticks = if debit.ticks() {
            Some(source.try_block_entity_tick_checkpoint()?)
        } else {
            None
        };
        let _destination_ticks = if credit.ticks() {
            Some(destination.try_block_entity_tick_checkpoint()?)
        } else {
            None
        };
        let source_gate = source.try_entity_checkpoint()?;
        let destination_gate = destination.try_entity_checkpoint()?;
        let mut fallback = BlockStorage {
            server,
            root: &source.level.level_folder.root_folder,
        };
        debit.settle(
            source,
            server,
            &source_gate,
            NativeDelta::Extract(moved),
            &mut fallback,
            |debit, storage| {
                credit.settle(
                    destination,
                    server,
                    &destination_gate,
                    NativeDelta::Insert(moved),
                    storage,
                    |credit, storage| commit_item_edits(source, vec![debit, credit], storage),
                )
            },
        )
    };
    if applied {
        for inventory in notify.into_iter().flatten() {
            inventory.mark_dirty();
        }
    }
    Some(applied)
}
