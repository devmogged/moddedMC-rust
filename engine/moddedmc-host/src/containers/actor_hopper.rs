//! Native hopper storage and an opaque actor archive move in one decision.
use std::{
    cell::Cell,
    ffi::c_void,
    ptr,
    sync::{Arc, atomic::Ordering},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    block::entities::{BlockEntity, hopper::HopperBlockEntity},
    entity::EntityBase,
    plugin::api::events::inventory::inventory_move_item::InventoryMoveItemEvent,
    world::World,
};
use pumpkin_data::{Block, item_stack::ItemStack};
use pumpkin_inventory::inventory::Inventory;
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos};

use super::archive_insert::{NativeStorage, transfer as decision};
use crate::{
    block_output::archive_edit,
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Edit, Target,
            block::{BlockStorage, wait},
        },
    },
    native_entity,
    saved_data::{self, TransferOutcome},
    stacks::read_exact_stack,
};

pub static ACTOR_HOPPER: abi::ActorHopperV1 = abi::ActorHopperV1 {
    size: size_of::<abi::ActorHopperV1>(),
    register: native_entity::stage_hopper,
    transfer,
};

struct Context<'a> {
    world: &'a World,
    hopper: &'a HopperBlockEntity,
    actor: &'a dyn EntityBase,
    target: BlockPos,
    bounds: BoundingBox,
    push: bool,
    moved: Cell<bool>,
}

pub fn move_item(
    world: &Arc<World>,
    hopper: &HopperBlockEntity,
    target: BlockPos,
    push: bool,
) -> Option<bool> {
    let bounds = BoundingBox::new_array([0.0; 3], [1.0; 3]).at_pos(target);
    for actor in world.get_entities_at_box(&bounds) {
        let Some(callback) = native_entity::hopper_callback(actor.as_ref()) else {
            continue;
        };
        let actor = actor.as_ref();
        let context = Context {
            world,
            hopper,
            actor,
            target,
            bounds,
            push,
            moved: Cell::new(false),
        };
        let position = hopper.position.0;
        let event = abi::ActorHopperEvent {
            world: ptr::from_ref(world.as_ref()).cast(),
            actor: ptr::from_ref(&actor).cast(),
            hopper: abi::Pos {
                x: position.x,
                y: position.y,
                z: position.z,
            },
            push,
            transaction: ptr::from_ref(&context).cast(),
        };
        // SAFETY: all handles and the transaction token are borrowed until the hook returns.
        let status = unsafe { callback(&raw const event) };
        if context.moved.get() || status != 0 {
            return Some(context.moved.get());
        }
    }
    None
}

unsafe extern "C" fn transfer(
    token: *const c_void,
    slot: u32,
    stack: Str,
    payload: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the ABI restricts the token and archive to the synchronous hopper hook.
    let (Some(context), Some(archive), Some(stack)) = (
        unsafe { token.cast::<Context<'_>>().as_ref() },
        unsafe { archive.as_ref() }.and_then(archive_edit),
        read_exact_stack(stack).filter(|stack| !stack.is_empty()),
    ) else {
        return false;
    };
    if context.moved.get()
        || payload.len > abi::MAX_ENTITY_DATA_BYTES
        || payload.ptr.is_null()
        || (!context.push && stack.item_count != 1)
    {
        return false;
    }
    // SAFETY: the bounded payload is borrowed for this call.
    let payload = unsafe { payload.bytes() };
    let from = context.hopper.position;
    let (source, destination) = if context.push {
        (from, context.target)
    } else {
        (context.target, from)
    };
    if context.world.cancelled_by_plugin(|| {
        InventoryMoveItemEvent::new(source, destination, stack.item.registry_key.to_string(), 1)
    }) {
        return false;
    }
    let moved = settle(context, slot as usize, &stack, payload, archive);
    context.moved.set(moved);
    moved
}

fn settle(
    context: &Context<'_>,
    slot: usize,
    stack: &ItemStack,
    payload: &[u8],
    archive: Edit,
) -> bool {
    let world = context.world;
    let hopper = context.hopper;
    let pos = hopper.position;
    let chunk_pos = pos.chunk_position();
    let (Some(server), Some(gate), Some(dimension), Some(chunk)) = (
        world.server.upgrade(),
        world.try_entity_checkpoint(),
        dimension_key(world),
        world.level.read_chunk_sync(&chunk_pos, Arc::clone),
    ) else {
        return false;
    };
    let entity = context.actor.get_entity();
    let Some(_actor_gate) = entity.try_checkpoint_mutation() else {
        return false;
    };
    if !entity.is_alive()
        || !entity.bounding_box.load().intersects(&context.bounds)
        || !native_entity::payload_matches(entity, payload)
    {
        return false;
    }
    let target = Target::Block {
        dimension,
        pos: [pos.0.x, pos.0.y, pos.0.z],
    };
    let path = saved_data::world_save_path(world);
    world
        .with_block_checkpoint(&gate, pos, |checkpoint| {
            let (_, relative) = pos.chunk_and_chunk_relative_position();
            if !chunk
                .section
                .get_block_absolute_y(relative.x as usize, pos.0.y, relative.z as usize)
                .is_some_and(|state| Block::from_state_id(state) == &Block::HOPPER)
                || !world
                    .block_entities
                    .get(&chunk_pos)
                    .and_then(|entities| entities.get(&pos).cloned())
                    .and_then(|entity| {
                        entity
                            .as_any()
                            .downcast_ref::<HopperBlockEntity>()
                            .map(|live| ptr::eq(live, hopper))
                    })
                    .unwrap_or(false)
                || world
                    .custom_block_entity_data
                    .get(&pos)
                    .is_some_and(|data| !data.is_empty())
                || (context.push && hopper.cooldown_time.load(Ordering::Relaxed) > 0)
            {
                return None;
            }
            let mut archive = Some(archive);
            let changed = hopper.try_inventory_checkpoint(
                &mut |current, trial| edit_hopper(context.push, slot, stack, current, trial),
                &mut |before, after| {
                    let Ok(mut records) = chunk.pending_block_entities.lock() else {
                        return false;
                    };
                    records.insert(pos, before.clone());
                    drop(records);
                    if wait(&server, checkpoint.flush()).is_err() {
                        return false;
                    }
                    let Some(archive) = archive.take() else {
                        return false;
                    };
                    let decision = decision(archive, target.clone(), before.clone(), after.clone());
                    let mut other = BlockStorage {
                        server: &server,
                        root: &world.level.level_folder.root_folder,
                    };
                    let mut storage = NativeStorage {
                        server: &server,
                        checkpoint,
                        chunk: &chunk,
                        position: pos,
                        target: target.clone(),
                        other: &mut other,
                    };
                    match saved_data::commit_transfer(&path, &decision, &mut storage) {
                        TransferOutcome::Rejected(_) => false,
                        TransferOutcome::Applied => true,
                        TransferOutcome::CommittedPending(_) => {
                            saved_data::fail_stop("actor hopper transfer requires recovery")
                        }
                    }
                },
            );
            if changed {
                hopper.mark_dirty();
            }
            Some(changed)
        })
        .is_some_and(|(changed, _)| changed)
}

fn edit_hopper(
    push: bool,
    slot: usize,
    stack: &ItemStack,
    current: &[ItemStack],
    trial: &mut [ItemStack],
) -> bool {
    if push {
        if !current
            .get(slot)
            .is_some_and(|item| super::same_stack(item, stack))
        {
            return false;
        }
        trial[slot].decrement(1);
        return true;
    }

    let Some(item) = trial.get_mut(slot) else {
        return false;
    };
    if item.is_empty() {
        *item = stack.clone();
        return true;
    }
    if item.are_items_and_components_equal(stack) && item.item_count < item.get_max_stack_size() {
        item.increment(1);
        return true;
    }
    false
}
