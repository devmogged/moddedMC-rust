//! Same-save owned fluid transfers through an adjacent native machine.

use moddedmc_api::abi::{self, Pos, WorldRef};
use pumpkin_core::world::{BlockCellChange, World};
use pumpkin_data::BlockStateId;
use pumpkin_util::math::position::BlockPos;

use crate::{
    containers::mixed::linked_world_server,
    content::{block_owner, block_pos, owns_block_in_tick, world},
    menu_checkpoint::transfer::{
        Edit, ReplayError, Storage, Target, Transfer,
        block::{
            ContentEntitySettlement, LiveCellStorage, MixedDestination, decode_participant,
            with_fenced_content, with_fenced_destination,
        },
    },
    saved_data::{self, TransferOutcome},
};

use super::{LAVA, WATER, exact_world_transfer, linked_plain_machine_source};

mod local_provider;
mod provider;

const CAULDRON: u8 = 0;
const PLACE_SOURCE: u8 = 1;
const DRAIN_SOURCE: u8 = 2;
const SOURCE_COHORT: u8 = 3;

const fn linked_fluid_prefix(size: usize) -> abi::LinkedFluidTransferV2 {
    abi::LinkedFluidTransferV2 {
        base: abi::LinkedFluidTransferV1 {
            size,
            compare_native_cell: compare_linked_cell::<CAULDRON>,
        },
        compare_machine_source: compare_linked_cell::<PLACE_SOURCE>,
    }
}

pub static LINKED_FLUID_TRANSFER: abi::LinkedFluidTransferV2 =
    linked_fluid_prefix(size_of::<abi::LinkedFluidTransferV2>());

pub static LINKED_FLUID_TRANSFER_V3: abi::LinkedFluidTransferV3 =
    linked_fluid_v3(size_of::<abi::LinkedFluidTransferV3>());

pub static LINKED_FLUID_TRANSFER_V4: abi::LinkedFluidTransferV4 =
    linked_fluid_v4(size_of::<abi::LinkedFluidTransferV4>());

pub static LINKED_FLUID_TRANSFER_V5: abi::LinkedFluidTransferV5 =
    linked_fluid_v5(size_of::<abi::LinkedFluidTransferV5>());

pub static LINKED_FLUID_TRANSFER_V6: abi::LinkedFluidTransferV6 = abi::LinkedFluidTransferV6 {
    base: linked_fluid_v5(size_of::<abi::LinkedFluidTransferV6>()),
    compare_machine_source_cohort: compare_linked_cell::<SOURCE_COHORT>,
};

const fn linked_fluid_v5(size: usize) -> abi::LinkedFluidTransferV5 {
    abi::LinkedFluidTransferV5 {
        base: linked_fluid_v4(size),
        compare_local_provider: local_provider::compare,
    }
}

const fn linked_fluid_v4(size: usize) -> abi::LinkedFluidTransferV4 {
    abi::LinkedFluidTransferV4 {
        base: linked_fluid_v3(size),
        compare_cauldron_provider: provider::compare,
    }
}

const fn linked_fluid_v3(size: usize) -> abi::LinkedFluidTransferV3 {
    abi::LinkedFluidTransferV3 {
        base: linked_fluid_prefix(size),
        compare_machine_drain: compare_linked_cell::<DRAIN_SOURCE>,
    }
}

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
unsafe extern "C" fn compare_linked_cell<const KIND: u8>(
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
    let kind = if KIND == SOURCE_COHORT {
        if tank.insert {
            PLACE_SOURCE
        } else {
            DRAIN_SOURCE
        }
    } else {
        KIND
    };
    if std::ptr::eq(native_world, stock_world)
        || tank.amount == 0
        || (kind == PLACE_SOURCE && (!tank.insert || tank.amount != 1000))
        || (kind == DRAIN_SOURCE && (tank.insert || tank.amount != 1000))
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
    let Some(device) = local_guards
        .iter()
        .find(|cell| cell.position == machine && unchanged(cell))
    else {
        return false;
    };
    let Some(owner) = block_owner(device.expected.state.to_block()) else {
        return false;
    };
    let funded = if KIND == SOURCE_COHORT {
        [&local_guards, &remote_cells].iter().all(|cells| {
            cells.len() >= 3 && cells.iter().filter(|cell| unchanged(cell)).count() == 2
        })
    } else {
        local_guards.iter().all(unchanged) && !remote_cells.iter().all(unchanged)
    };
    if !owns_block_in_tick(local, device.expected.state)
        || !funded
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
    if before.as_u32() != tank.expected_state {
        return false;
    }
    let after = match kind {
        PLACE_SOURCE => linked_plain_machine_source(before, fluid),
        DRAIN_SOURCE if matches!(before.to_block().name, "water" | "lava") => {
            exact_world_transfer(before, fluid, tank.amount, false)
        }
        CAULDRON
            if matches!(
                before.to_block().name,
                "cauldron" | "water_cauldron" | "lava_cauldron"
            ) =>
        {
            exact_world_transfer(before, fluid, tank.amount, tank.insert)
        }
        _ => None,
    };
    let Some(after) = after else {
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
        |_, stock_dimension, _, _, mut edits, stock| {
            if kind == PLACE_SOURCE || KIND == SOURCE_COHORT {
                let placement = pumpkin_core::block::registry::JournaledPlacementCell {
                    position,
                    before,
                    after,
                    entity: None,
                };
                let outcome = with_fenced_destination(
                    native_world,
                    &local_gate,
                    &[],
                    MixedDestination::GuardedFluidSource {
                        participants: &local_guards,
                        source: &placement,
                        schedule_fill: kind == PLACE_SOURCE,
                    },
                    |_, destination_dimension, _, _, local_edits, destination| {
                        // Refuse a busy border and keep its admission stable through the commit.
                        let Ok(border) = native_world.worldborder.try_lock() else {
                            return false;
                        };
                        if destination_dimension == stock_dimension
                            || !border.contains_block(tank.position.x, tank.position.z)
                        {
                            return false;
                        }
                        let mut coupled = LinkedSourceStorage {
                            destination_dimension,
                            stock_dimension,
                            destination,
                            stock,
                        };
                        edits.extend(local_edits);
                        commit(native_world, edits, &mut coupled)
                    },
                );
                let Some((true, changes)) = outcome else {
                    return false;
                };
                published = changes;
                return true;
            }
            let cell = CheckedFluidCell {
                position,
                before,
                after,
                guards: &local_guards,
            };
            let Some(changes) = cell.settle(native_world, &local_gate, edits, stock) else {
                return false;
            };
            published = changes;
            true
        },
    );
    drop((local_gate, remote_gate));
    if committed {
        if kind == PLACE_SOURCE {
            native_world
                .level
                .chunks_with_scheduled_ticks
                .insert(position.chunk_position());
        }
        for change in published {
            change.publish(native_world);
        }
    }
    committed
}

struct CheckedFluidCell<'a> {
    position: BlockPos,
    before: BlockStateId,
    after: BlockStateId,
    guards: &'a [ContentEntitySettlement],
}

impl CheckedFluidCell<'_> {
    fn settle(
        &self,
        world: &World,
        gate: &tokio::sync::MutexGuard<'_, ()>,
        mut edits: Vec<Edit>,
        stock: &mut dyn Storage,
    ) -> Option<Vec<BlockCellChange>> {
        let position = self.position;
        let (applied, changes) = with_fenced_destination(
            world,
            gate,
            &[position],
            MixedDestination::GuardedEntities(self.guards),
            |server, dimension, _, checkpoints, _, _| {
                let [checkpoint] = checkpoints else {
                    return false;
                };
                let Some(expected) = checkpoint.snapshot() else {
                    return false;
                };
                if expected.state != self.before || expected.entity.is_some() {
                    return false;
                }
                let Some((mut storage, Some(edit))) = LiveCellStorage::prepare(
                    server,
                    checkpoint,
                    dimension.to_owned(),
                    [position.0.x, position.0.y, position.0.z],
                    expected,
                    self.after,
                    None,
                    stock,
                ) else {
                    return false;
                };
                edits.push(edit);
                commit(world, edits, &mut storage)
            },
        )?;
        applied.then_some(changes)
    }
}

fn commit(
    world: &pumpkin_core::world::World,
    edits: Vec<Edit>,
    storage: &mut impl Storage,
) -> bool {
    let transfer = Transfer {
        id: uuid::Uuid::new_v4(),
        edits,
    };
    match saved_data::commit_transfer(&saved_data::world_save_path(world), &transfer, storage) {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("linked native fluid transfer requires recovery")
        }
    }
}

/// Each loaded checkpoint owns only its dimension's cells and their exact images.
struct LinkedSourceStorage<'a> {
    destination_dimension: &'a str,
    stock_dimension: &'a str,
    destination: &'a mut dyn Storage,
    stock: &'a mut dyn Storage,
}

impl LinkedSourceStorage<'_> {
    fn cells(&mut self, target: &Target) -> Result<&mut dyn Storage, ReplayError> {
        match target {
            Target::Cell { dimension, .. } | Target::FluidCell { dimension, .. }
                if dimension == self.destination_dimension =>
            {
                Ok(&mut *self.destination)
            }
            Target::Cell { dimension, .. } if dimension == self.stock_dimension => {
                Ok(&mut *self.stock)
            }
            _ => Err(ReplayError::Unavailable),
        }
    }
}

impl Storage for LinkedSourceStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.cells(target)?.read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.cells(&edit.target)?.apply(edit)
    }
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
