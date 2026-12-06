//! Journal a caller-owned archive debit with a native block inventory slot.
use super::{Handler, same_stack};
use crate::{
    block_output::archive_edit,
    content::{block_pos, world},
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Edit, ReplayError, Storage, Target, Transfer,
            block::{BlockStorage, wait},
        },
    },
    saved_data::{self, TransferOutcome},
    stacks::read_stack,
};
use moddedmc_api::abi::{self, NO_FACE, Pos, Str, WorldRef};
use pumpkin_core::{server::Server, world::BlockCellCheckpoint};
use pumpkin_data::{
    Block, BlockDirection,
    block_properties::{BlockProperties, ChestLikeProperties, ChestType},
    item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::level::SyncChunk;
use std::sync::Arc;
use uuid::Uuid;

mod native_move;
pub use native_move::JOURNALED_TRANSFER;
#[cfg(test)]
pub use native_move::decision as native_move_decision;

pub static ARCHIVE_INSERT: abi::ContainerArchiveInsertV1 = abi::ContainerArchiveInsertV1 {
    size: size_of::<abi::ContainerArchiveInsertV1>(),
    insert: insert::<false>,
};

pub static ARCHIVE_SLOT_TRANSFER: abi::ContainerArchiveInsertV2 = abi::ContainerArchiveInsertV2 {
    base: abi::ContainerArchiveInsertV1 {
        size: size_of::<abi::ContainerArchiveInsertV2>(),
        insert: insert::<false>,
    },
    checkpointable: checkpointable::<false>,
    extract: extract::<false>,
};

pub static ARCHIVE_SLOT_TRANSFER_V3: abi::ContainerArchiveInsertV3 =
    abi::ContainerArchiveInsertV3 {
        base: abi::ContainerArchiveInsertV1 {
            size: size_of::<abi::ContainerArchiveInsertV3>(),
            insert: insert::<true>,
        },
        checkpointable: checkpointable::<true>,
        extract: extract::<true>,
    };

pub static ARCHIVE_STACKED_INSERT: abi::ContainerArchiveStackedInsertV1 =
    abi::ContainerArchiveStackedInsertV1 {
        size: size_of::<abi::ContainerArchiveStackedInsertV1>(),
        insert_stacked,
    };

// Inventory edits require a stable, complete Items image. Hopper cooldown
// remains native and is copied unchanged into each persisted inventory decision.
pub(super) fn supported(tag: &NbtCompound) -> bool {
    matches!(
        tag.get_string("id"),
        Some(
            "minecraft:chest"
                | "minecraft:trapped_chest"
                | "minecraft:barrel"
                | "minecraft:shulker_box"
                | "minecraft:dispenser"
                | "minecraft:dropper"
                | "minecraft:hopper"
        )
    ) && tag.get("LootTable").is_none()
        && tag.get("PumpkinCustomData").is_none()
        && tag.get("BukkitValues").is_none()
}

pub(super) fn items(stacks: &[ItemStack]) -> Vec<NbtTag> {
    stacks
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let mut tag = stack.to_nbt()?;
            tag.put_byte("Slot", slot as i8);
            Some(NbtTag::Compound(tag))
        })
        .collect()
}

pub(super) fn insert_trial(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    offered: &ItemStack,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if !supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
        || !insert_delta(handler, slot, expected, offered, current, trial, true)
    {
        return None;
    }
    let mut after = before.clone();
    after.put("Items", NbtTag::List(items(trial)));
    Some(after)
}

pub(super) fn insert_delta(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    offered: &ItemStack,
    current: &[ItemStack],
    trial: &mut [ItemStack],
    check_face_hook: bool,
) -> bool {
    if !current
        .get(slot)
        .is_some_and(|stack| same_stack(stack, expected))
        || !handler
            .container
            .is_valid_slot_for_inventory(slot, offered, current)
        || (check_face_hook
            && handler.container.is_sided()
            && !handler
                .container
                .can_place_item_through_face(slot, offered, handler.side))
        || offered.is_empty()
        || handler.room(slot, &current[slot], offered) != offered.item_count
    {
        return false;
    }
    if trial[slot].is_empty() {
        trial[slot] = offered.clone();
    } else {
        trial[slot].increment(offered.item_count);
    }
    true
}

fn stacked_trial(
    handler: &Handler,
    offered: &ItemStack,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if !supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
        || offered.is_empty()
    {
        return None;
    }
    let slots = u32::try_from(handler.slots()).ok()?;
    let mut rest = offered.clone();
    // Match the legacy stacked order: merge compatible stacks before empty slots.
    for empty in [false, true] {
        if !empty && !offered.is_stackable() {
            continue;
        }
        for logical in 0..slots {
            let slot = handler.slot(logical)?;
            let stack = trial.get(slot)?;
            if stack.is_empty() != empty
                || !handler
                    .container
                    .is_valid_slot_for_inventory(slot, &rest, trial)
                || (handler.container.is_sided()
                    && !handler
                        .container
                        .can_place_item_through_face(slot, &rest, handler.side))
            {
                continue;
            }
            let moved = handler.room(slot, stack, &rest);
            if moved == 0 {
                continue;
            }
            if empty {
                trial[slot] = rest.copy_with_count(moved);
            } else {
                trial[slot].increment(moved);
            }
            rest.decrement(moved);
            if rest.is_empty() {
                let mut after = before.clone();
                after.put("Items", NbtTag::List(items(trial)));
                return Some(after);
            }
        }
    }
    None
}

pub(super) fn extract_trial(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    amount: u8,
    before: &NbtCompound,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> Option<NbtCompound> {
    if !supported(before)
        || before.get_list("Items") != Some(items(current).as_slice())
        || !extract_delta(handler, slot, expected, amount, current, trial)
    {
        return None;
    }
    let mut after = before.clone();
    after.put("Items", NbtTag::List(items(trial)));
    Some(after)
}

pub(super) fn extract_delta(
    handler: &Handler,
    slot: usize,
    expected: &ItemStack,
    amount: u8,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> bool {
    if expected.is_empty()
        || amount == 0
        || amount > expected.item_count
        || !current
            .get(slot)
            .is_some_and(|stack| same_stack(stack, expected))
        || handler.face().is_some_and(|side| {
            !handler
                .container
                .can_take_item_through_face(slot, expected, side)
        })
    {
        return false;
    }
    trial[slot].decrement(amount);
    true
}

// The inventory lock protects the real slot while the world checkpoint
// excludes replacement and snapshots. Flush the complete block preimage
// before deciding; publish the private inventory trial only after retirement.
pub(super) struct NativeStorage<'a, 'b, 'c, S: ?Sized> {
    pub(super) server: &'a Server,
    pub(super) checkpoint: &'a BlockCellCheckpoint<'b>,
    pub(super) chunk: &'a SyncChunk,
    pub(super) position: BlockPos,
    pub(super) target: Target,
    pub(super) other: &'c mut S,
}

impl<S: Storage + ?Sized> Storage for NativeStorage<'_, '_, '_, S> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if target != &self.target {
            return self.other.read(target);
        }
        let records = self
            .chunk
            .pending_block_entities
            .lock()
            .map_err(|_| ReplayError::Unavailable)?;
        Ok(records
            .get(&self.position)
            .map(|tag| Nbt::from(tag.clone()).write_canonical().to_vec()))
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target != self.target {
            return self.other.apply(edit);
        }
        if self.read(&edit.target)? != edit.before {
            return Err(ReplayError::Stale);
        }
        let after = edit
            .after
            .as_deref()
            .and_then(crate::content::read_nbt)
            .ok_or(ReplayError::Stale)?;
        self.chunk
            .pending_block_entities
            .lock()
            .map_err(|_| ReplayError::Unavailable)?
            .insert(self.position, after);
        wait(self.server, self.checkpoint.flush()).map_err(|_| ReplayError::Unavailable)
    }
}

pub fn transfer(
    archive: Edit,
    target: Target,
    before: NbtCompound,
    after: NbtCompound,
) -> Transfer {
    Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            archive,
            Edit {
                target,
                before: Some(Nbt::from(before).write_canonical().to_vec()),
                after: Some(Nbt::from(after).write_canonical().to_vec()),
            },
        ],
    }
}

unsafe extern "C" fn insert<const TICKING: bool>(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    expected: Str,
    offered: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if (expected.len != 0 && expected.ptr.is_null()) || offered.len == 0 || offered.ptr.is_null() {
        return false;
    }
    let expected = if expected.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = read_stack(expected) {
        stack
    } else {
        return false;
    };
    // SAFETY: the caller borrows the world and archive descriptor for this call.
    unsafe {
        insert_native::<TICKING>(
            raw,
            position,
            face,
            Some((slot, expected)),
            offered,
            archive,
        )
    }
}

unsafe extern "C" fn insert_stacked(
    raw: WorldRef,
    position: Pos,
    face: u8,
    offered: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the caller borrows the world and archive descriptor for this call.
    unsafe { insert_native::<false>(raw, position, face, None, offered, archive) }
}

unsafe extern "C" fn checkpointable<const TICKING: bool>(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
) -> bool {
    // SAFETY: the world is borrowed for this read-only call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(position);
    let Some((physical, state, _)) = physical_slot(world, pos, Some(slot)) else {
        return false;
    };
    (face == NO_FACE || face < 6)
        && world.get_block_state_id_if_loaded(&physical) == Some(state)
        && world.get_block_entity(&physical).is_some_and(|entity| {
            if TICKING && super::mixed::ticking_inventory(entity.resource_location()) {
                return !entity.has_loot_table();
            }
            let mut tag = NbtCompound::new();
            entity.write_internal(&mut tag);
            supported(&tag)
        })
        && world
            .custom_block_entity_data
            .get(&physical)
            .is_none_or(|data| data.is_empty())
}

unsafe extern "C" fn extract<const TICKING: bool>(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    slot: u32,
    expected: Str,
    amount: u8,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if amount == 0 || expected.len == 0 || expected.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the world and descriptor for the call.
    let (Some(world), Some(archive), Some(stack)) = (
        unsafe { world(raw) },
        unsafe { archive.as_ref() }.and_then(archive_edit),
        read_stack(expected),
    ) else {
        return false;
    };
    if !crate::content::in_world_tick(raw) || stack.item_count < amount {
        return false;
    }
    let (Some(server), Some(gate)) = (world.server.upgrade(), world.try_entity_checkpoint()) else {
        return false;
    };
    let mut other = BlockStorage {
        server: &server,
        root: &world.level.level_folder.root_folder,
    };
    change_native::<TICKING>(
        world,
        &server,
        &gate,
        pos,
        face,
        Some((slot, stack)),
        ItemStack::EMPTY,
        Some(amount),
        archive,
        &mut other,
    )
}

fn physical_slot(
    world: &pumpkin_core::world::World,
    mut pos: BlockPos,
    mut slot: Option<u32>,
) -> Option<(BlockPos, pumpkin_data::BlockStateId, Option<u32>)> {
    let mut state = world.get_block_state_id_if_loaded(&pos)?;
    let block = Block::from_state_id(state);
    if ChestLikeProperties::handles_block_id(block.id)
        && ChestLikeProperties::from_state_id(state).r#type != ChestType::Single
    {
        let index = slot.as_mut()?;
        let positions = super::chest_positions(world, pos)?;
        if positions.len() != 2 || *index >= 54 {
            return None;
        }
        pos = positions[(*index / 27) as usize];
        *index %= 27;
        state = world.get_block_state_id_if_loaded(&pos)?;
    }
    Some((pos, state, slot))
}

#[allow(clippy::too_many_lines)]
unsafe fn insert_native<const TICKING: bool>(
    raw: WorldRef,
    position: Pos,
    face: u8,
    exact: Option<(u32, ItemStack)>,
    offered: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if offered.len == 0 || offered.ptr.is_null() {
        return false;
    }
    let Some(offered) = read_stack(offered).filter(|stack| !stack.is_empty()) else {
        return false;
    };
    // SAFETY: the caller borrows the world and archive descriptor for this call.
    let (Some(world), Some(archive)) = (unsafe { world(raw) }, unsafe { archive.as_ref() }) else {
        return false;
    };
    let Some(archive) = archive_edit(archive) else {
        return false;
    };
    let (Some(server), Some(gate)) = (world.server.upgrade(), world.try_entity_checkpoint()) else {
        return false;
    };
    let mut other = BlockStorage {
        server: &server,
        root: &world.level.level_folder.root_folder,
    };
    change_native::<TICKING>(
        world, &server, &gate, position, face, exact, &offered, None, archive, &mut other,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
#[allow(clippy::needless_pass_by_value)]
pub(super) fn insert_from(
    world: &pumpkin_core::world::World,
    server: &Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    position: Pos,
    face: u8,
    exact: Option<(u32, ItemStack)>,
    offered: &ItemStack,
    source: Edit,
    other: &mut impl Storage,
) -> bool {
    change_native::<false>(
        world, server, gate, position, face, exact, offered, None, source, other,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn extract_to(
    world: &pumpkin_core::world::World,
    server: &Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    position: Pos,
    face: u8,
    slot: u32,
    expected: ItemStack,
    amount: u8,
    destination: Edit,
    other: &mut impl Storage,
) -> bool {
    change_native::<false>(
        world,
        server,
        gate,
        position,
        face,
        Some((slot, expected)),
        ItemStack::EMPTY,
        Some(amount),
        destination,
        other,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
#[allow(clippy::needless_pass_by_value)]
fn change_native<const TICKING: bool>(
    world: &pumpkin_core::world::World,
    server: &Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    position: Pos,
    face: u8,
    exact: Option<(u32, ItemStack)>,
    offered: &ItemStack,
    extraction: Option<u8>,
    source: Edit,
    other: &mut impl Storage,
) -> bool {
    let side = if face == NO_FACE {
        None
    } else if let Some(side) = BlockDirection::all().get(usize::from(face)) {
        Some(*side)
    } else {
        return false;
    };
    let Some(dimension) = dimension_key(world) else {
        return false;
    };
    let Some((pos, state, slot)) = physical_slot(
        world,
        block_pos(position),
        exact.as_ref().map(|(slot, _)| *slot),
    ) else {
        return false;
    };
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let ticks =
        TICKING && exact.is_some() && super::mixed::ticking_inventory(entity.resource_location());
    let _tick_gate = if ticks {
        let Some(gate) = world.try_block_entity_tick_checkpoint() else {
            return false;
        };
        Some(gate)
    } else {
        None
    };
    let Some(container) = entity.clone().get_container() else {
        return false;
    };
    let handler = Handler { container, side };
    let exact = if let Some((slot, (_, expected))) = slot.zip(exact) {
        let Some(slot) = handler.slot(slot) else {
            return false;
        };
        Some((slot, expected))
    } else {
        None
    };
    let chunk_pos = pos.chunk_position();
    let Some(chunk) = world.level.read_chunk_sync(&chunk_pos, Arc::clone) else {
        return false;
    };
    let target = Target::Block {
        dimension,
        pos: [pos.0.x, pos.0.y, pos.0.z],
    };
    let path = saved_data::world_save_path(world);
    world
        .with_block_checkpoint(gate, pos, |checkpoint| {
            // The entity lifecycle gate prevents unload; the block gate prevents
            // replacement or a competing block snapshot while we edit this chunk.
            let (_, relative) = pos.chunk_and_chunk_relative_position();
            if chunk.section.get_block_absolute_y(
                relative.x as usize,
                relative.y,
                relative.z as usize,
            ) != Some(state)
                || !world
                    .block_entities
                    .get(&chunk_pos)
                    .and_then(|entities| entities.get(&pos).cloned())
                    .is_some_and(|live| Arc::ptr_eq(&live, &entity))
                || world
                    .custom_block_entity_data
                    .get(&pos)
                    .is_some_and(|data| !data.is_empty())
            {
                return None;
            }
            let mut persist = |before: &NbtCompound, after: &NbtCompound| {
                let decision = transfer(
                    source.clone(),
                    target.clone(),
                    before.clone(),
                    after.clone(),
                );
                // Refresh the pending record under both fences, then force it to disk
                // before the archive decision. No live inventory write has occurred.
                let Ok(mut records) = chunk.pending_block_entities.lock() else {
                    return false;
                };
                records.insert(pos, before.clone());
                drop(records);
                if wait(server, checkpoint.flush()).is_err() {
                    return false;
                }
                let mut storage = NativeStorage {
                    server,
                    checkpoint,
                    chunk: &chunk,
                    position: pos,
                    target: target.clone(),
                    other: &mut *other,
                };
                match saved_data::commit_transfer(&path, &decision, &mut storage) {
                    TransferOutcome::Rejected(_) => false,
                    TransferOutcome::Applied => true,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("native container transfer requires recovery")
                    }
                }
            };
            let changed = if ticks {
                let (slot, expected) = exact.as_ref()?;
                if entity.has_loot_table() {
                    return None;
                }
                entity.try_inventory_checkpoint(
                    &mut |current, trial| {
                        if let Some(amount) = extraction {
                            extract_delta(&handler, *slot, expected, amount, current, trial)
                        } else {
                            insert_delta(&handler, *slot, expected, offered, current, trial, false)
                        }
                    },
                    &mut persist,
                )
            } else {
                let mut before = NbtCompound::new();
                entity.write_internal(&mut before);
                if !supported(&before) {
                    return None;
                }
                handler
                    .container
                    .try_update_inventory(&mut |current, trial| {
                        let after = if let Some((slot, expected)) = &exact {
                            if let Some(amount) = extraction {
                                extract_trial(
                                    &handler, *slot, expected, amount, &before, current, trial,
                                )
                            } else {
                                insert_trial(
                                    &handler, *slot, expected, offered, &before, current, trial,
                                )
                            }
                        } else {
                            stacked_trial(&handler, offered, &before, current, trial)
                        };
                        after.is_some_and(|after| persist(&before, &after))
                    })
            };
            if changed {
                handler.container.mark_dirty();
            }
            changed.then_some(())
        })
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_core::block::entities::{BlockEntity, chest::ChestBlockEntity};
    use pumpkin_data::item::Item;
    use pumpkin_inventory::inventory::Inventory;

    #[test]
    fn exact_native_insert_plans_only_matching_complete_preimages() {
        let pos = BlockPos::new(1, 64, 2);
        let chest = Arc::new(ChestBlockEntity::new(pos));
        let expected = ItemStack::new(60, &Item::DIAMOND);
        chest.set_stack(0, expected.clone());
        chest.set_stack(1, ItemStack::new(9, &Item::IRON_INGOT));
        let mut before = NbtCompound::new();
        chest.write_internal(&mut before);
        let handler = Handler {
            container: chest.clone(),
            side: None,
        };
        let offered = ItemStack::new(4, &Item::DIAMOND);
        let changed = chest.try_update_inventory(&mut |current, trial| {
            assert!(
                insert_trial(
                    &handler,
                    0,
                    &expected,
                    &ItemStack::new(5, &Item::DIAMOND),
                    &before,
                    current,
                    trial
                )
                .is_none()
            );
            assert!(
                insert_trial(
                    &handler,
                    0,
                    &ItemStack::new(59, &Item::DIAMOND),
                    &offered,
                    &before,
                    current,
                    trial
                )
                .is_none()
            );
            let Some(after) =
                insert_trial(&handler, 0, &expected, &offered, &before, current, trial)
            else {
                return false;
            };
            assert_eq!(after.get_list("Items"), Some(items(trial).as_slice()));
            assert_eq!(trial[0].item_count, 64);
            assert_eq!(trial[1].item_count, 9);
            true
        });
        assert!(changed);
        assert_eq!(chest.get_stack(0).item_count, 64);
        assert_eq!(chest.get_stack(1).item_count, 9);
    }

    #[test]
    fn exact_native_extract_preserves_components_and_rejects_stale_slots() {
        let chest = Arc::new(ChestBlockEntity::new(BlockPos::new(1, 64, 2)));
        let expected = ItemStack::new(9, &Item::DIAMOND);
        chest.set_stack(0, expected.clone());
        chest.set_stack(1, ItemStack::new(2, &Item::IRON_INGOT));
        let mut before = NbtCompound::new();
        chest.write_internal(&mut before);
        let handler = Handler {
            container: chest.clone(),
            side: None,
        };
        assert!(chest.try_update_inventory(&mut |current, trial| {
            assert!(
                extract_trial(
                    &handler,
                    0,
                    &ItemStack::new(8, &Item::DIAMOND),
                    3,
                    &before,
                    current,
                    trial
                )
                .is_none()
            );
            assert!(extract_trial(&handler, 0, &expected, 10, &before, current, trial).is_none());
            let Some(after) = extract_trial(&handler, 0, &expected, 3, &before, current, trial)
            else {
                return false;
            };
            assert_eq!(after.get_list("Items"), Some(items(trial).as_slice()));
            true
        }));
        assert_eq!(chest.get_stack(0).item_count, 6);
        assert_eq!(chest.get_stack(1).item_count, 2);
    }

    #[test]
    fn native_stacked_insert_plans_matching_then_empty_slots() {
        let chest = Arc::new(ChestBlockEntity::new(BlockPos::new(1, 64, 2)));
        chest.set_stack(0, ItemStack::new(60, &Item::DIAMOND));
        chest.set_stack(2, ItemStack::new(62, &Item::DIAMOND));
        chest.set_stack(3, ItemStack::new(9, &Item::IRON_INGOT));
        let mut before = NbtCompound::new();
        chest.write_internal(&mut before);
        let handler = Handler {
            container: chest.clone(),
            side: None,
        };
        assert!(chest.try_update_inventory(&mut |current, trial| {
            let Some(after) = stacked_trial(
                &handler,
                &ItemStack::new(10, &Item::DIAMOND),
                &before,
                current,
                trial,
            ) else {
                return false;
            };
            assert_eq!(after.get_list("Items"), Some(items(trial).as_slice()));
            assert_eq!(trial[0].item_count, 64);
            assert_eq!(trial[1].item_count, 4);
            assert_eq!(trial[2].item_count, 64);
            assert_eq!(trial[3].item_count, 9);
            true
        }));
        assert_eq!(chest.get_stack(1).item_count, 4);
    }
}
