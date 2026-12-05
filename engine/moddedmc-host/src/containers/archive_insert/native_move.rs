//! Exact native inventory movement using the existing durable block participants.
use super::{
    Handler, NativeStorage, Target, Transfer, extract_trial, insert_trial, supported, wait,
};
use crate::{
    menu_checkpoint::{
        dimension_key,
        transfer::{Edit, block::BlockStorage},
    },
    saved_data::{self, TransferOutcome},
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, NO_FACE, Pos, Str, WorldRef};
use pumpkin_core::{
    block::entities::BlockEntity,
    server::Server,
    world::{BlockCellCheckpoint, World},
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId,
    block_properties::{BlockProperties, ChestLikeProperties, ChestType},
    item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::level::SyncChunk;
use std::sync::Arc;
use uuid::Uuid;

pub static JOURNALED_TRANSFER: abi::ContainerTransferV2 = abi::ContainerTransferV2 {
    size: size_of::<abi::ContainerTransferV2>(),
    transfer,
};

struct Cell {
    position: BlockPos,
    state: BlockStateId,
    chunk: SyncChunk,
}

impl Cell {
    fn capture(world: &World, position: BlockPos) -> Option<Self> {
        Some(Self {
            position,
            state: world.get_block_state_id_if_loaded(&position)?,
            chunk: world
                .level
                .read_chunk_sync(&position.chunk_position(), Arc::clone)?,
        })
    }

    fn matches(&self) -> bool {
        let (_, relative) = self.position.chunk_and_chunk_relative_position();
        self.chunk.section.get_block_absolute_y(
            relative.x as usize,
            relative.y,
            relative.z as usize,
        ) == Some(self.state)
    }
}

struct Endpoint {
    cell: Cell,
    other_half: Option<Cell>,
    entity: Arc<dyn BlockEntity>,
    handler: Handler,
    slot: usize,
    target: Target,
}

impl Endpoint {
    fn capture(world: &World, dimension: &str, position: Pos, face: u8, slot: u32) -> Option<Self> {
        let mut side = if face == NO_FACE {
            None
        } else {
            Some(*BlockDirection::all().get(usize::from(face))?)
        };
        let original = crate::content::block_pos(position);
        let mut position = original;
        let mut slot = slot;
        let state = world.get_block_state_id_if_loaded(&position)?;
        let block = Block::from_state_id(state);
        let other_half = if ChestLikeProperties::handles_block_id(block.id)
            && ChestLikeProperties::from_state_id(state).r#type != ChestType::Single
        {
            let positions = super::super::chest_positions(world, position)?;
            if positions.len() != 2 || slot >= 54 {
                return None;
            }
            let half = (slot / 27) as usize;
            position = positions[half];
            slot %= 27;
            side = None;
            Some(Cell::capture(world, positions[1 - half])?)
        } else {
            None
        };
        let cell = Cell::capture(world, position)?;
        if let Some(other) = &other_half {
            if Block::from_state_id(cell.state).id != block.id
                || Block::from_state_id(other.state).id != block.id
            {
                return None;
            }
            let physical = ChestLikeProperties::from_state_id(cell.state);
            let partner = ChestLikeProperties::from_state_id(other.state);
            if physical.facing != partner.facing
                || !matches!(
                    (physical.r#type, partner.r#type),
                    (ChestType::Left, ChestType::Right) | (ChestType::Right, ChestType::Left)
                )
                || (if original == position {
                    cell.state
                } else {
                    other.state
                }) != state
            {
                return None;
            }
        } else if cell.state != state {
            return None;
        }
        let entity = world.get_block_entity(&position)?;
        let handler = Handler {
            container: entity.clone().get_container()?,
            side,
        };
        let slot = handler.slot(slot)?;
        let target = Target::Block {
            dimension: dimension.to_owned(),
            pos: [position.0.x, position.0.y, position.0.z],
        };
        Some(Self {
            cell,
            other_half,
            entity,
            handler,
            slot,
            target,
        })
    }

    fn preimage(&self, world: &World) -> Option<NbtCompound> {
        let pos = self.cell.position;
        if !self.cell.matches()
            || self.other_half.as_ref().is_some_and(|cell| !cell.matches())
            || !world
                .block_entities
                .get(&pos.chunk_position())
                .and_then(|entities| entities.get(&pos).cloned())
                .is_some_and(|live| Arc::ptr_eq(&live, &self.entity))
            || world
                .custom_block_entity_data
                .get(&pos)
                .is_some_and(|data| !data.is_empty())
        {
            return None;
        }
        let mut tag = NbtCompound::new();
        self.entity.write_internal(&mut tag);
        supported(&tag).then_some(tag)
    }

    fn persist_before(
        &self,
        server: &Server,
        checkpoint: &BlockCellCheckpoint<'_>,
        before: &NbtCompound,
    ) -> bool {
        let Ok(mut records) = self.cell.chunk.pending_block_entities.lock() else {
            return false;
        };
        records.insert(self.cell.position, before.clone());
        drop(records);
        wait(server, checkpoint.flush()).is_ok()
    }
}

pub fn decision(images: impl IntoIterator<Item = (Target, NbtCompound, NbtCompound)>) -> Transfer {
    Transfer {
        id: Uuid::new_v4(),
        edits: images
            .into_iter()
            .map(|(target, before, after)| Edit {
                target,
                before: Some(Nbt::from(before).write_canonical().to_vec()),
                after: Some(Nbt::from(after).write_canonical().to_vec()),
            })
            .collect(),
    }
}

fn commit(world: &World, transfer: &Transfer, storage: &mut impl super::Storage) -> bool {
    match saved_data::commit_transfer(&saved_data::world_save_path(world), transfer, storage) {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("native inventory movement requires recovery")
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn move_exact(
    world: &World,
    server: &Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    source: &Endpoint,
    destination: &Endpoint,
    expected: &ItemStack,
    destination_expected: &ItemStack,
    amount: u8,
) -> bool {
    let alias = source.cell.position == destination.cell.position;
    if alias
        && (source.slot == destination.slot
            || !Arc::ptr_eq(&source.handler.container, &destination.handler.container))
    {
        return false;
    }
    let offered = expected.copy_with_count(amount);
    let mut positions = vec![source.cell.position];
    if !alias {
        positions.push(destination.cell.position);
    }
    world
        .with_block_checkpoints(gate, &positions, |checkpoints| {
            let (Some(before), Some(destination_before)) =
                (source.preimage(world), destination.preimage(world))
            else {
                return false;
            };
            let mut fallback = BlockStorage {
                server,
                root: &world.level.level_folder.root_folder,
            };
            let mut source_storage = NativeStorage {
                server,
                checkpoint: &checkpoints[0],
                chunk: &source.cell.chunk,
                position: source.cell.position,
                target: source.target.clone(),
                other: &mut fallback,
            };
            if alias {
                return source
                    .handler
                    .container
                    .try_update_inventory(&mut |current, trial| {
                        if before != destination_before
                            || extract_trial(
                                &source.handler,
                                source.slot,
                                expected,
                                amount,
                                &before,
                                current,
                                trial,
                            )
                            .is_none()
                        {
                            return false;
                        }
                        let Some(after) = insert_trial(
                            &destination.handler,
                            destination.slot,
                            destination_expected,
                            &offered,
                            &before,
                            current,
                            trial,
                        ) else {
                            return false;
                        };
                        if !source.persist_before(server, &checkpoints[0], &before) {
                            return false;
                        }
                        let transfer = decision([(source.target.clone(), before.clone(), after)]);
                        commit(world, &transfer, &mut source_storage)
                    });
            }
            source
                .handler
                .container
                .try_update_inventory(&mut |current, trial| {
                    let Some(after) = extract_trial(
                        &source.handler,
                        source.slot,
                        expected,
                        amount,
                        &before,
                        current,
                        trial,
                    ) else {
                        return false;
                    };
                    destination.handler.container.try_update_inventory(
                        &mut |destination_current, destination_trial| {
                            let Some(destination_after) = insert_trial(
                                &destination.handler,
                                destination.slot,
                                destination_expected,
                                &offered,
                                &destination_before,
                                destination_current,
                                destination_trial,
                            ) else {
                                return false;
                            };
                            if !source.persist_before(server, &checkpoints[0], &before)
                                || !destination.persist_before(
                                    server,
                                    &checkpoints[1],
                                    &destination_before,
                                )
                            {
                                return false;
                            }
                            let mut storage = NativeStorage {
                                server,
                                checkpoint: &checkpoints[1],
                                chunk: &destination.cell.chunk,
                                position: destination.cell.position,
                                target: destination.target.clone(),
                                other: &mut source_storage,
                            };
                            let transfer = decision([
                                (source.target.clone(), before.clone(), after.clone()),
                                (
                                    destination.target.clone(),
                                    destination_before.clone(),
                                    destination_after,
                                ),
                            ]);
                            commit(world, &transfer, &mut storage)
                        },
                    )
                })
        })
        .is_some_and(|(changed, changes)| {
            debug_assert!(changes.is_empty());
            if changed {
                source.handler.container.mark_dirty();
                if !alias {
                    destination.handler.container.mark_dirty();
                }
            }
            changed
        })
}

unsafe extern "C" fn transfer(
    raw: WorldRef,
    source: Pos,
    source_face: u8,
    source_slot: u32,
    expected: Str,
    destination: Pos,
    destination_face: u8,
    destination_slot: u32,
    destination_expected: Str,
    amount: u32,
) -> bool {
    let Some(expected) = read_exact_stack(expected).filter(|stack| !stack.is_empty()) else {
        return false;
    };
    let destination_expected = if destination_expected.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = read_exact_stack(destination_expected) {
        stack
    } else {
        return false;
    };
    let Ok(amount) = u8::try_from(amount) else {
        return false;
    };
    if amount == 0 || amount > expected.item_count {
        return false;
    }
    // SAFETY: the caller supplies a live world for this synchronous call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let (Some(server), Some(gate), Some(dimension)) = (
        world.server.upgrade(),
        world.try_entity_checkpoint(),
        dimension_key(world),
    ) else {
        return false;
    };
    let (Some(source), Some(destination)) = (
        Endpoint::capture(world, &dimension, source, source_face, source_slot),
        Endpoint::capture(
            world,
            &dimension,
            destination,
            destination_face,
            destination_slot,
        ),
    ) else {
        return false;
    };
    move_exact(
        world,
        &server,
        &gate,
        &source,
        &destination,
        &expected,
        &destination_expected,
        amount,
    )
}
