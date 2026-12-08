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
            ContentEntitySettlement, MixedDestination, decode_participant, wait,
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
    world::World,
};
use pumpkin_data::{Block, BlockDirection, BlockStateId, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::level::SyncChunk;
use std::sync::Arc;

pub static MIXED_ITEM_TRANSFER: abi::MixedItemTransferV1 = abi::MixedItemTransferV1 {
    size: size_of::<abi::MixedItemTransferV1>(),
    compare: compare::<false>,
};

// Version 2 extends admission and has the same table layout as version 1.
pub static MIXED_ITEM_TRANSFER_V2: abi::MixedItemTransferV2 = abi::MixedItemTransferV2 {
    size: size_of::<abi::MixedItemTransferV2>(),
    compare: compare::<true>,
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
        withdraw,
    };

pub static NATIVE_CONTAINER_WITHDRAW_V2: abi::NativeContainerWithdrawV2 =
    abi::NativeContainerWithdrawV2 {
        base: abi::NativeContainerWithdrawV1 {
            size: size_of::<abi::NativeContainerWithdrawV2>(),
            withdraw,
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
            base: abi::NativeContainerWithdrawV1 { size, withdraw },
            withdraw_to_inventory,
        },
        withdraw_to_cell,
    }
}

pub struct NativeWithdrawal {
    pub debit: abi::NativeContainerDebit,
    pub expected: ItemStack,
}

fn decode_withdrawal(debit: &abi::NativeContainerDebit) -> Option<NativeWithdrawal> {
    let expected = read_exact_stack(debit.expected)?;
    (!expected.is_empty() && (1..=expected.item_count).contains(&debit.count)).then_some(
        NativeWithdrawal {
            debit: *debit,
            expected,
        },
    )
}

unsafe extern "C" fn withdraw(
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
        decode_withdrawal(debit),
        if cursor.len == 0 {
            Some(ItemStack::EMPTY.clone())
        } else {
            read_exact_stack(cursor)
        },
    ) else {
        return false;
    };
    crate::player_transactions::withdraw_native::<false>(
        world,
        player,
        Some(((kind, inventory), &cursor)),
        &withdrawal,
        into_inventory,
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
    let Some(withdrawal) = decode_withdrawal(debit) else {
        return false;
    };
    crate::player_transactions::withdraw_native::<REMOTE>(world, player, None, &withdrawal, true)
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
        decode_withdrawal(debit),
        BlockStateId::from_runtime_id(before),
        BlockStateId::from_runtime_id(after),
    ) else {
        return false;
    };
    let position = block_pos(position);
    let previous = before.to_state();
    if debit.count != 1
        || !(previous.is_air() || previous.is_liquid())
        || previous.has_block_entity()
        || (DEFAULT_ENTITY && !after.is_vanilla())
        || (!DEFAULT_ENTITY && after.to_state().has_block_entity())
        || after.to_block().item_id != withdrawal.expected.item.id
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
        return false;
    }
    let entity = if after.to_state().has_block_entity() {
        let Some(entity) =
            pumpkin_core::block::entities::create_block_entity_for_state(after, position)
        else {
            return false;
        };
        let mut saved = NbtCompound::new();
        entity.write_internal(&mut saved);
        Some(saved)
    } else {
        None
    };
    let placement = JournaledPlacementCell {
        position,
        before,
        after,
        entity,
    };
    settle_native::<false>(
        world,
        block_pos(debit.position),
        debit.state,
        debit.face,
        debit.slot,
        &withdrawal.expected,
        NativeDelta::Extract(&withdrawal.expected.copy_with_count(1)),
        MixedDestination::Placement(&placement),
    )
}

/// The caller owns the player and entity fences. Keep the source locked and
/// publish its trial only after the combined native/player decision retires.
pub fn settle_withdrawal(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    withdrawal: &NativeWithdrawal,
    other: &mut impl super::Storage,
    commit: impl FnOnce(Edit, &mut dyn super::Storage) -> bool,
) -> bool {
    let debit = &withdrawal.debit;
    let Some((cells, index, handler, physical)) = resolve(
        world,
        block_pos(debit.position),
        debit.state,
        debit.face,
        debit.slot,
        false,
    ) else {
        return false;
    };
    let Some(dimension) = crate::menu_checkpoint::dimension_key(world) else {
        return false;
    };
    let cell = &cells[index];
    let positions = cells.iter().map(|cell| cell.position).collect::<Vec<_>>();
    let target = Target::Block {
        dimension,
        pos: [cell.position.0.x, cell.position.0.y, cell.position.0.z],
    };
    let mut commit = Some(commit);
    let result = world.with_block_checkpoints(gate, &positions, |checkpoints| {
        if !cells.iter().all(|cell| cell.still_live(world)) {
            return false;
        }
        let checkpoint = &checkpoints[index];
        let mut before = NbtCompound::new();
        cell.entity.write_internal(&mut before);
        handler
            .container
            .try_update_inventory(&mut |current, trial| {
                let Some(after) = archive_insert::extract_trial(
                    &handler,
                    physical,
                    &withdrawal.expected,
                    debit.count,
                    &before,
                    current,
                    trial,
                ) else {
                    return false;
                };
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
                    after: Some(Nbt::from(after).write_canonical().to_vec()),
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
    });
    let applied = result.is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    });
    if applied {
        handler.container.mark_dirty();
    }
    applied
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

struct NativeCell {
    position: BlockPos,
    state: BlockStateId,
    entity: Arc<dyn BlockEntity>,
    chunk: SyncChunk,
}

impl NativeCell {
    fn capture(world: &World, position: BlockPos, allow_ticking: bool) -> Option<Self> {
        let state = world.get_block_state_id_if_loaded(&position)?;
        let entity = world.get_block_entity(&position)?;
        // Do not unpack deferred loot or invoke a native placement/output hook.
        if !ticking_inventory(entity.resource_location()) || !allow_ticking {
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

/// Resolve the same right-before-left order as vanilla `CompoundContainer`,
/// without invoking the ordinary loot-generating chest handler.
fn resolve(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    face: u8,
    logical: u32,
    allow_ticking: bool,
) -> Option<(Vec<NativeCell>, usize, Handler, usize)> {
    let side = if face == NO_FACE {
        None
    } else {
        Some(*BlockDirection::all().get(usize::from(face))?)
    };
    let first = NativeCell::capture(world, position, allow_ticking)?;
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
            let cell = NativeCell::capture(world, pos, allow_ticking)?;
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
            return Some((cells, index, handler, physical));
        }
        logical -= count;
    }
    None
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
unsafe extern "C" fn compare<const TICKING: bool>(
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
    if raw.is_null()
        || entities.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || (expected.len != 0 && expected.ptr.is_null())
        || moved.len == 0
        || moved.ptr.is_null()
    {
        return false;
    }
    let expected = if expected.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = read_exact_stack(expected).filter(|stack| !stack.is_empty()) {
        stack
    } else {
        return false;
    };
    let Some(moved) = read_exact_stack(moved).filter(|stack| !stack.is_empty()) else {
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
    settle_native::<TICKING>(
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
        MixedDestination::Entities(&content),
    )
}

#[derive(Clone, Copy)]
enum NativeDelta<'a> {
    Insert(&'a ItemStack),
    Extract(&'a ItemStack),
    Replace(&'a ItemStack),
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
    settle_native::<false>(
        world,
        position,
        expected_state,
        NO_FACE,
        slot,
        expected,
        NativeDelta::Replace(replacement),
        MixedDestination::Entities(&[content]),
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn settle_native<const TICKING: bool>(
    world: &World,
    position: BlockPos,
    expected_state: u32,
    face: u8,
    slot: u32,
    expected: &ItemStack,
    delta: NativeDelta<'_>,
    destination: MixedDestination<'_>,
) -> bool {
    let Some((native, index, handler, physical)) =
        resolve(world, position, expected_state, face, slot, TICKING)
    else {
        return false;
    };
    let positions = native.iter().map(|cell| cell.position).collect::<Vec<_>>();
    let cell = &native[index];
    if matches!(delta, NativeDelta::Replace(_)) && cell.state.to_block().id != Block::DISPENSER.id {
        return false;
    }
    let ticks = ticking_inventory(cell.entity.resource_location());
    let _tick_gate = if ticks {
        let Some(gate) = world.try_block_entity_tick_checkpoint() else {
            return false;
        };
        Some(gate)
    } else {
        None
    };
    let path = saved_data::world_save_path(world);
    let applied = with_mixed_destination(
        world,
        &positions,
        destination,
        |server, dimension, _, checkpoints, edits, other| {
            if !native.iter().all(|cell| cell.still_live(world)) {
                return false;
            }
            let target = Target::Block {
                dimension: dimension.to_owned(),
                pos: [cell.position.0.x, cell.position.0.y, cell.position.0.z],
            };
            let checkpoint = &checkpoints[index];
            let mut persist = |before: &NbtCompound, after: &NbtCompound| {
                let mut decision = Transfer {
                    id: uuid::Uuid::new_v4(),
                    edits: edits.clone(),
                };
                decision.edits.push(Edit {
                    target: target.clone(),
                    before: Some(Nbt::from(before.clone()).write_canonical().to_vec()),
                    after: Some(Nbt::from(after.clone()).write_canonical().to_vec()),
                });
                let Ok(mut records) = cell.chunk.pending_block_entities.lock() else {
                    return false;
                };
                records.insert(cell.position, before.clone());
                drop(records);
                if wait(server, checkpoint.flush()).is_err() {
                    return false;
                }
                let mut storage = NativeStorage {
                    server,
                    checkpoint,
                    chunk: &cell.chunk,
                    position: cell.position,
                    target: target.clone(),
                    other: &mut *other,
                };
                match saved_data::commit_transfer(&path, &decision, &mut storage) {
                    TransferOutcome::Rejected(_) => false,
                    TransferOutcome::Applied => true,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("mixed native item transfer requires recovery")
                    }
                }
            };
            if ticks {
                return cell.entity.try_inventory_checkpoint(
                    &mut |current, trial| {
                        match delta {
                            NativeDelta::Insert(moved) => {
                                // For the admitted cooking inventories, slot() applied the face
                                // mapping and the inventory-aware check is the native placement rule.
                                archive_insert::insert_delta(
                                    &handler, physical, expected, moved, current, trial, false,
                                )
                            }
                            NativeDelta::Extract(moved) => {
                                expected.are_items_and_components_equal(moved)
                                    && archive_insert::extract_delta(
                                        &handler,
                                        physical,
                                        expected,
                                        moved.item_count,
                                        current,
                                        trial,
                                    )
                            }
                            NativeDelta::Replace(_) => false,
                        }
                    },
                    &mut persist,
                );
            }
            let mut before = NbtCompound::new();
            cell.entity.write_internal(&mut before);
            handler
                .container
                .try_update_inventory(&mut |current, trial| {
                    let after = match delta {
                        NativeDelta::Insert(moved) => insert_trial(
                            &handler, physical, expected, moved, &before, current, trial,
                        ),
                        NativeDelta::Extract(moved) => extract_trial(
                            &handler, physical, expected, moved, &before, current, trial,
                        ),
                        NativeDelta::Replace(replacement) => {
                            replace_trial(physical, expected, replacement, &before, current, trial)
                        }
                    };
                    after.is_some_and(|after| persist(&before, &after))
                })
        },
    );
    if applied {
        handler.container.mark_dirty();
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::containers::{archive_insert::items, same_stack};
    use pumpkin_core::block::entities::chest::ChestBlockEntity;
    use pumpkin_data::{data_component_impl::CustomNameImpl, item::Item};
    use pumpkin_inventory::inventory::Inventory;
    use pumpkin_util::text::TextComponent;

    #[test]
    #[expect(clippy::panic, reason = "asserts that persistence must not run")]
    fn ticking_furnace_uses_sided_slots_and_persists_native_timer_changes() {
        use pumpkin_core::block::entities::{
            furnace::FurnaceBlockEntity, furnace_like_block_entity::CookingBlockEntityBase,
        };
        let position = BlockPos::new(1, 64, 2);
        let furnace = Arc::new(FurnaceBlockEntity::new(position));
        furnace.set_stack(0, ItemStack::new(5, &Item::RAW_IRON));
        furnace.set_stack(2, ItemStack::new(7, &Item::IRON_INGOT));
        furnace.set_cooking_time_spent(123);
        furnace.set_lit_time_remaining(55);
        let from_below = Handler {
            container: furnace.clone(),
            side: Some(BlockDirection::Down),
        };
        let from_the_top = Handler {
            container: furnace.clone(),
            side: Some(BlockDirection::Up),
        };
        let fuel = Handler {
            container: furnace.clone(),
            side: Some(BlockDirection::North),
        };
        assert_eq!(from_below.slot(0), Some(2));
        assert_eq!(from_the_top.slot(0), Some(0));
        assert_eq!(fuel.slot(0), Some(1));
        let mut original = NbtCompound::new();
        furnace.write_internal(&mut original);
        assert!(!furnace.try_inventory_checkpoint(
            &mut |current, trial| archive_insert::extract_delta(
                &from_below,
                2,
                &ItemStack::new(6, &Item::IRON_INGOT),
                2,
                current,
                trial,
            ),
            &mut |_, _| panic!("stale slot reached persistence"),
        ));
        assert!(furnace.try_inventory_checkpoint(
            &mut |current, trial| archive_insert::insert_delta(
                &fuel,
                1,
                ItemStack::EMPTY,
                &ItemStack::new(1, &Item::BUCKET),
                current,
                trial,
                false,
            ),
            &mut |before, after| {
                assert_eq!(before, &original);
                assert_eq!(after.get_short("cooking_time_spent"), Some(123));
                assert_eq!(after.get_short("lit_time_remaining"), Some(55));
                true
            },
        ));
        assert_eq!(furnace.get_stack(1).item, &Item::BUCKET);
        let coal = ItemStack::new(1, &Item::COAL);
        furnace.set_stack(1, coal.clone());
        let mut attempted = false;
        assert!(!furnace.try_inventory_checkpoint(
            &mut |current, trial| archive_insert::extract_delta(
                &from_below,
                1,
                &coal,
                1,
                current,
                trial,
            ),
            &mut |_, _| {
                attempted = true;
                false
            },
        ));
        assert!(!attempted);
        assert!(furnace.try_inventory_checkpoint(
            &mut |current, trial| archive_insert::extract_delta(
                &from_the_top,
                0,
                &ItemStack::new(5, &Item::RAW_IRON),
                5,
                current,
                trial,
            ),
            &mut |_, after| {
                assert_eq!(after.get_short("cooking_time_spent"), Some(0));
                assert_eq!(after.get_short("lit_time_remaining"), Some(55));
                true
            },
        ));
        assert_eq!(furnace.get_cooking_time_spent(), 0);
        assert_eq!(furnace.get_stack(2).item_count, 7);
    }

    #[test]
    fn ticking_hopper_publishes_items_and_cooldown_only_on_commit() {
        use pumpkin_core::block::entities::hopper::HopperBlockEntity;
        let hopper = Arc::new(HopperBlockEntity::new(BlockPos::new(1, 64, 2)));
        let handler = Handler {
            container: hopper.clone(),
            side: Some(BlockDirection::Up),
        };
        let stack = ItemStack::new(3, &Item::DIAMOND);
        let mut expected = None;
        for commit in [false, true] {
            assert_eq!(
                hopper.try_inventory_checkpoint(
                    &mut |current, trial| archive_insert::insert_delta(
                        &handler,
                        0,
                        ItemStack::EMPTY,
                        &stack,
                        current,
                        trial,
                        false,
                    ),
                    &mut |before, after| {
                        assert_eq!(before.get_list("Items"), Some([].as_slice()));
                        assert_eq!(
                            after.get_int("TransferCooldown"),
                            Some(HopperBlockEntity::MOVE_ITEM_SPEED)
                        );
                        expected = Some(after.clone());
                        commit
                    },
                ),
                commit
            );
            assert_eq!(hopper.get_stack(0).item_count, if commit { 3 } else { 0 });
        }
        let mut actual = NbtCompound::new();
        hopper.write_internal(&mut actual);
        assert_eq!(expected, Some(actual));
    }

    #[test]
    fn dispenser_replacement_rejects_stale_tools_and_preserves_other_slots() {
        use pumpkin_core::block::entities::dispenser::DispenserBlockEntity;

        let dispenser = DispenserBlockEntity::new(BlockPos::new(1, 64, 2));
        let tool = ItemStack::new(1, &Item::IRON_AXE);
        let mut worn = tool.clone();
        let _ = worn.damage_item(1);
        let other = ItemStack::new(8, &Item::DIAMOND);
        dispenser.set_stack(3, tool.clone());
        dispenser.set_stack(4, other.clone());
        let mut before = NbtCompound::new();
        dispenser.write_internal(&mut before);
        assert!(!dispenser.try_update_inventory(&mut |current, trial| {
            replace_trial(3, &worn, ItemStack::EMPTY, &before, current, trial).is_some()
        }));
        assert!(same_stack(&dispenser.get_stack(3), &tool));
        assert!(dispenser.try_update_inventory(&mut |current, trial| {
            let Some(after) = replace_trial(3, &tool, &worn, &before, current, trial) else {
                return false;
            };
            assert_eq!(after.get_list("Items"), Some(items(trial).as_slice()));
            true
        }));
        assert!(same_stack(&dispenser.get_stack(3), &worn));
        let mut before = NbtCompound::new();
        dispenser.write_internal(&mut before);
        assert!(dispenser.try_update_inventory(&mut |current, trial| {
            replace_trial(3, &worn, ItemStack::EMPTY, &before, current, trial).is_some()
        }));
        assert!(dispenser.get_stack(3).is_empty());
        assert!(same_stack(&dispenser.get_stack(4), &other));
    }

    #[test]
    fn extraction_requires_exact_count_components_and_keeps_other_slots() {
        let chest = Arc::new(ChestBlockEntity::new(BlockPos::new(1, 64, 2)));
        let mut marked = ItemStack::new(11, &Item::DIAMOND);
        marked.set_data_component(CustomNameImpl {
            name: TextComponent::text("exact"),
        });
        chest.set_stack(0, marked.clone());
        chest.set_stack(1, ItemStack::new(8, &Item::IRON_INGOT));
        let mut before = NbtCompound::new();
        chest.write_internal(&mut before);
        let handler = Handler {
            container: chest.clone(),
            side: None,
        };
        assert!(chest.try_update_inventory(&mut |current, trial| {
            for (expected, moved) in [
                (marked.copy_with_count(10), marked.copy_with_count(4)),
                (marked.clone(), ItemStack::new(4, &Item::DIAMOND)),
                (marked.clone(), marked.copy_with_count(12)),
            ] {
                assert!(
                    extract_trial(&handler, 0, &expected, &moved, &before, current, trial)
                        .is_none()
                );
                assert!(same_stack(&trial[0], &marked));
            }
            let moved = marked.copy_with_count(4);
            let Some(after) = extract_trial(&handler, 0, &marked, &moved, &before, current, trial)
            else {
                return false;
            };
            assert_eq!(after.get_list("Items"), Some(items(trial).as_slice()));
            assert!(same_stack(&trial[0], &marked.copy_with_count(7)));
            assert_eq!(trial[1].item_count, 8);
            true
        }));
        assert!(same_stack(&chest.get_stack(0), &marked.copy_with_count(7)));
    }
}
