//! One owned linked machine exchanges exact fluid with a local cauldron.

use moddedmc_api::abi::{self, Pos, WorldRef};
use pumpkin_util::math::position::BlockPos;

use crate::{
    containers::mixed::linked_world_server,
    content::{block_owner, block_pos, owns_block_in_tick, world},
    menu_checkpoint::transfer::{
        Transfer,
        block::{
            ContentEntitySettlement, LiveCellStorage, MixedDestination, decode_participant,
            with_fenced_content, with_fenced_destination,
        },
    },
    saved_data::{self, TransferOutcome},
};

use super::{LAVA, WATER, exact_world_transfer};

pub static LINKED_FLUID_TRANSFER: abi::LinkedFluidTransferV1 = abi::LinkedFluidTransferV1 {
    size: size_of::<abi::LinkedFluidTransferV1>(),
    compare_native_cell,
};

/// The touched face is on the cauldron, pointing toward its paying machine.
fn adjacent_machine(position: Pos, face: u8) -> Option<BlockPos> {
    let (x, y, z) = match face {
        0 => (0, -1, 0),
        1 => (0, 1, 0),
        2 => (0, 0, -1),
        3 => (0, 0, 1),
        4 => (-1, 0, 0),
        5 => (1, 0, 0),
        _ => return None,
    };
    Some(block_pos(Pos {
        x: position.x.checked_add(x)?,
        y: position.y.checked_add(y)?,
        z: position.z.checked_add(z)?,
    }))
}

fn unchanged(cell: &ContentEntitySettlement) -> bool {
    cell.expected.entity.as_ref() == Some(&cell.replacement)
}

// Keeping the two checkpoint scopes together makes the single commit boundary explicit.
#[allow(clippy::too_many_lines)]
unsafe extern "C" fn compare_native_cell(
    local: WorldRef,
    tank: *const abi::LinkedNativeFluidEdit,
    local_guards: *const abi::ContentEntityEdit,
    local_count: usize,
    remote: WorldRef,
    remote_cells: *const abi::ContentEntityEdit,
    remote_count: usize,
) -> bool {
    if local_guards.is_null()
        || remote_cells.is_null()
        || local_count == 0
        || remote_count == 0
        || local_count.saturating_add(remote_count) >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    // SAFETY: the caller lends both worlds, the descriptor and bounded arrays.
    let (Some(native_world), Some(stock_world), Some(tank), local_guards, remote_cells) = (unsafe {
        (
            world(local),
            world(remote),
            tank.as_ref(),
            std::slice::from_raw_parts(local_guards, local_count),
            std::slice::from_raw_parts(remote_cells, remote_count),
        )
    }) else {
        return false;
    };
    if std::ptr::eq(native_world, stock_world)
        || tank.amount == 0
        || tank.fluid.ptr.is_null()
        || !(1..=1024).contains(&tank.fluid.len)
        || linked_world_server(native_world, stock_world).is_none()
    {
        return false;
    }
    // SAFETY: the descriptor lends the bounded fluid identifier synchronously.
    let fluid = unsafe { tank.fluid.str() };
    let Some(machine) = adjacent_machine(tank.position, tank.face) else {
        return false;
    };
    if !matches!(fluid, WATER | LAVA) {
        return false;
    }
    let (Some(local_guards), Some(remote_cells)) = (
        local_guards
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
        remote_cells
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    let Some(device) = local_guards.iter().find(|cell| cell.position == machine) else {
        return false;
    };
    let Some(owner) = block_owner(device.expected.state.to_block()) else {
        return false;
    };
    if !owns_block_in_tick(local, device.expected.state)
        || !local_guards.iter().all(unchanged)
        || remote_cells.iter().all(unchanged)
        || local_guards
            .iter()
            .chain(&remote_cells)
            .any(|cell| block_owner(cell.expected.state.to_block()) != Some(owner))
    {
        return false;
    }
    let position = block_pos(tank.position);
    let Some(before) = native_world.get_block_state_id_if_loaded(&position) else {
        return false;
    };
    if before.as_u32() != tank.expected_state
        || !matches!(
            before.to_block().name,
            "cauldron" | "water_cauldron" | "lava_cauldron"
        )
    {
        return false;
    }
    let Some(after) = exact_world_transfer(before, fluid, tank.amount, tank.insert) else {
        return false;
    };
    let (Some(local_gate), Some(remote_gate)) = (
        native_world.try_entity_checkpoint(),
        stock_world.try_entity_checkpoint(),
    ) else {
        return false;
    };
    let mut published = Vec::new();
    let committed = with_fenced_content(
        stock_world,
        &remote_gate,
        &[],
        &remote_cells,
        |_, _, _, _, mut edits, stock| {
            let Some((true, changes)) = with_fenced_destination(
                native_world,
                &local_gate,
                &[position],
                MixedDestination::GuardedEntities(&local_guards),
                |server, dimension, _, checkpoints, _, _| {
                    let [checkpoint] = checkpoints else {
                        return false;
                    };
                    let Some(expected) = checkpoint.snapshot() else {
                        return false;
                    };
                    if expected.state != before || expected.entity.is_some() {
                        return false;
                    }
                    let Some((mut storage, Some(edit))) = LiveCellStorage::prepare(
                        server,
                        checkpoint,
                        dimension.to_owned(),
                        [tank.position.x, tank.position.y, tank.position.z],
                        expected,
                        after,
                        None,
                        stock,
                    ) else {
                        return false;
                    };
                    edits.push(edit);
                    let transfer = Transfer {
                        id: uuid::Uuid::new_v4(),
                        edits,
                    };
                    match saved_data::commit_transfer(
                        &saved_data::world_save_path(native_world),
                        &transfer,
                        &mut storage,
                    ) {
                        TransferOutcome::Rejected(_) => false,
                        TransferOutcome::Applied => true,
                        TransferOutcome::CommittedPending(_) => {
                            saved_data::fail_stop("linked native fluid transfer requires recovery")
                        }
                    }
                },
            ) else {
                return false;
            };
            published = changes;
            true
        },
    );
    drop((local_gate, remote_gate));
    if committed {
        for change in published {
            change.publish(native_world);
        }
    }
    committed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_tank_face_uses_one_exact_adjacent_machine() {
        let tank = Pos { x: 5, y: 60, z: 9 };
        assert_eq!(
            adjacent_machine(tank, 2),
            Some(block_pos(Pos { x: 5, y: 60, z: 8 }))
        );
        assert_eq!(
            adjacent_machine(tank, 5),
            Some(block_pos(Pos { x: 6, y: 60, z: 9 }))
        );
        assert_eq!(adjacent_machine(tank, 6), None);
        assert_eq!(
            adjacent_machine(
                Pos {
                    y: i32::MIN,
                    ..tank
                },
                0
            ),
            None
        );
    }
}
