//! Pay a native surplus only against an unchanged full registered provider.
use super::{NativeDelta, commit_item_edits, resolve, shared_server, stack_or_empty};
use crate::{
    containers::item_capacity_probe,
    content::{block_owner, block_pos, owns_block_in_tick, world},
    menu_checkpoint::transfer::block::{
        ContentEntitySettlement, MixedDestination, decode_participant, with_fenced_destination,
    },
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_data::BlockDirection;
use pumpkin_util::math::position::BlockPos;

pub static TABLE: abi::LinkedOverflowDebitV1 = abi::LinkedOverflowDebitV1 {
    size: size_of::<abi::LinkedOverflowDebitV1>(),
    compare,
};

pub(in crate::containers::mixed) fn contact(pos: Pos, face: u8) -> Option<BlockPos> {
    let offset = BlockDirection::from_index(face)?.to_offset();
    Some(BlockPos::new(
        pos.x.checked_add(offset.x)?,
        pos.y.checked_add(offset.y)?,
        pos.z.checked_add(offset.z)?,
    ))
}

pub(super) fn guards(raw: &[abi::ContentEntityEdit]) -> Option<Vec<ContentEntitySettlement>> {
    raw.iter()
        .map(|entry| {
            let cell = decode_participant(entry)?;
            (cell.expected.entity.as_ref() == Some(&cell.replacement)).then_some(cell)
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn compare(
    local_raw: WorldRef,
    debit: *const abi::LinkedItemSlot,
    removed: Str,
    witness: *const abi::ItemCapacityWitness,
    local: *const abi::ContentEntityEdit,
    local_count: usize,
    remote: *const abi::ContentEntityEdit,
    remote_count: usize,
) -> bool {
    if local.is_null()
        || remote.is_null()
        || local_count == 0
        || remote_count == 0
        || local_count.saturating_add(remote_count) >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    // SAFETY: the caller lends the descriptor, world and exact bounded route arrays.
    let (Some(source), Some(debit), Some(witness), local, remote) = (unsafe {
        (
            world(local_raw),
            debit.as_ref(),
            witness.as_ref(),
            std::slice::from_raw_parts(local, local_count),
            std::slice::from_raw_parts(remote, remote_count),
        )
    }) else {
        return false;
    };
    // SAFETY: the capacity witness borrows its loaded world for this call.
    let Some(destination) = (unsafe { world(witness.world) }) else {
        return false;
    };
    if std::ptr::eq(source, destination) || shared_server(source, destination).is_none() {
        return false;
    }
    let (Some(local_contact), Some(remote_contact), Some(local), Some(mut remote)) = (
        contact(debit.position, debit.face),
        contact(witness.position, witness.face),
        guards(local),
        guards(remote),
    ) else {
        return false;
    };
    let Some(owner) = local
        .iter()
        .find(|cell| cell.position == local_contact)
        .and_then(|cell| block_owner(cell.expected.state.to_block()))
    else {
        return false;
    };
    if local.iter().any(|cell| {
        !owns_block_in_tick(local_raw, cell.expected.state)
            || block_owner(cell.expected.state.to_block()) != Some(owner)
    }) || remote
        .iter()
        .any(|cell| block_owner(cell.expected.state.to_block()) != Some(owner))
        || !remote.iter().any(|cell| cell.position == remote_contact)
    {
        return false;
    }
    let Some(fullness_cell) = decode_participant(&abi::ContentEntityEdit {
        position: witness.position,
        state: witness.state,
        incarnation: witness.incarnation,
        expected: witness.expected,
        replacement: witness.expected,
    }) else {
        return false;
    };
    if remote
        .iter()
        .any(|cell| cell.position == fullness_cell.position)
        || block_owner(fullness_cell.expected.state.to_block()).is_none_or(|other| other == owner)
    {
        return false;
    }
    remote.push(fullness_cell);
    let (Some(expected), Some(removed), Some(port)) = (
        stack_or_empty(debit.expected),
        read_exact_stack(removed),
        resolve(
            source,
            block_pos(debit.position),
            debit.state,
            debit.face,
            debit.slot,
            3,
        ),
    ) else {
        return false;
    };
    let Some(probe) = item_capacity_probe(witness, &removed) else {
        return false;
    };
    let result = {
        let _ticks = if port.cell().ticks {
            let Some(gate) = source.try_block_entity_tick_checkpoint() else {
                return false;
            };
            Some(gate)
        } else {
            None
        };
        let (Some(source_gate), Some(destination_gate)) = (
            source.try_entity_checkpoint(),
            destination.try_entity_checkpoint(),
        ) else {
            return false;
        };
        with_fenced_destination(
            destination,
            &destination_gate,
            &[],
            MixedDestination::GuardedEntities(&remote),
            |_, _, _, _, _, _| {
                if probe() != abi::SNAPSHOT_CAPACITY_FULL {
                    return false;
                }
                with_fenced_destination(
                    source,
                    &source_gate,
                    &port.positions(),
                    MixedDestination::GuardedEntities(&local),
                    |server, dimension, _, checkpoints, _, storage| {
                        port.with_edit(
                            source,
                            server,
                            dimension,
                            checkpoints,
                            &expected,
                            NativeDelta::Extract(&removed),
                            storage,
                            |debit, storage| commit_item_edits(source, vec![debit], storage),
                        )
                    },
                )
                .is_some_and(|(applied, changes)| {
                    debug_assert!(changes.is_empty());
                    applied
                })
            },
        )
    };
    let applied = result.is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    });
    if applied {
        port.handler.container.mark_dirty();
    }
    applied
}
