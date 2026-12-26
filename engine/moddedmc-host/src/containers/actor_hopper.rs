//! Native hopper storage and an opaque actor archive move in one decision.
use std::{
    cell::Cell,
    ffi::c_void,
    ptr,
    sync::{Arc, atomic::Ordering},
};

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_core::{
    block::entities::{BlockEntity, hopper::ActorTransferSource},
    entity::EntityBase,
    plugin::api::events::inventory::inventory_move_item::InventoryMoveItemEvent,
    world::World,
};
use pumpkin_data::{
    Block, FacingExt, block_properties::DispenserLikeProperties, item_stack::ItemStack,
};
use pumpkin_inventory::inventory::Inventory;
use pumpkin_nbt::{Nbt, tag::NbtTag};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos};

use super::archive_insert::{NativeStorage, items, transfer as decision};
use crate::{
    block_output::archive_edit,
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Edit, Target, Transfer,
            block::{BlockStorage, wait},
            entity as records,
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

pub static ACTOR_HOPPER_V2: abi::ActorHopperV2 = abi::ActorHopperV2 {
    base: abi::ActorHopperV1 {
        size: size_of::<abi::ActorHopperV2>(),
        register: native_entity::stage_hopper_v2,
        transfer,
    },
    slots,
    stack: stack_at,
    accepts,
};

struct Context<'a> {
    world: &'a World,
    source: &'a ActorTransferSource<'a>,
    inventory: &'a dyn Inventory,
    position: BlockPos,
    actor: &'a dyn EntityBase,
    target: BlockPos,
    bounds: BoundingBox,
    push: bool,
    moved: Cell<bool>,
}

pub fn move_item(
    world: &Arc<World>,
    source: ActorTransferSource<'_>,
    target: BlockPos,
    bounds: BoundingBox,
) -> Option<bool> {
    let minecart_inventory;
    let (inventory, position, push): (&dyn Inventory, _, _) = match &source {
        ActorTransferSource::Hopper(hopper, push) => (*hopper, hopper.position, *push),
        ActorTransferSource::Dropper(dropper, _, _) => (*dropper, dropper.position, true),
        ActorTransferSource::Minecart(cart) => {
            minecart_inventory = cart.checkpoint_container_inventory()?;
            let pos = cart.get_entity().pos.load();
            (
                minecart_inventory.as_ref(),
                BlockPos::floored(pos.x, pos.y, pos.z),
                false,
            )
        }
    };
    let extended = !matches!(source, ActorTransferSource::Hopper(..));
    for actor in world.get_entities_at_box(&bounds) {
        let Some(callback) = native_entity::hopper_callback(actor.as_ref(), extended) else {
            continue;
        };
        let actor = actor.as_ref();
        let context = Context {
            world,
            source: &source,
            inventory,
            position,
            actor,
            target,
            bounds,
            push,
            moved: Cell::new(false),
        };
        let event = abi::ActorHopperEvent {
            world: ptr::from_ref(world.as_ref()).cast(),
            actor: ptr::from_ref(&actor).cast(),
            hopper: abi::Pos {
                x: position.0.x,
                y: position.0.y,
                z: position.0.z,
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

unsafe extern "C" fn slots(token: *const c_void) -> u32 {
    // SAFETY: this token is borrowed from the synchronous automation hook.
    unsafe { token.cast::<Context<'_>>().as_ref() }
        .map_or(0, |context| context.inventory.size() as u32)
}

unsafe extern "C" fn stack_at(token: *const c_void, slot: u32, sink: Sink) -> bool {
    // SAFETY: this token and the result sink are borrowed from the synchronous hook.
    let Some(context) = (unsafe { token.cast::<Context<'_>>().as_ref() }) else {
        return false;
    };
    let slot = slot as usize;
    if !context.push || slot >= context.inventory.size() {
        return false;
    }
    let stack = match context.source {
        ActorTransferSource::Dropper(_, selected, stack) if *selected == slot => (*stack).clone(),
        ActorTransferSource::Dropper(..) => return false,
        _ => context.inventory.get_stack(slot),
    };
    let Some(tag) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(tag).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the descriptor and stack bytes are valid through this synchronous call.
    unsafe { (sink.put)(sink.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn accepts(token: *const c_void, slot: u32, stack: Str) -> bool {
    // SAFETY: the token and stack are borrowed from the synchronous hook.
    let (Some(context), Some(stack)) = (
        unsafe { token.cast::<Context<'_>>().as_ref() },
        read_exact_stack(stack),
    ) else {
        return false;
    };
    !context.push
        && stack.item_count == 1
        && (slot as usize) < context.inventory.size()
        && fits(&context.inventory.get_stack(slot as usize), &stack)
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
    if let ActorTransferSource::Dropper(_, selected, offered) = context.source
        && (*selected != slot as usize || !super::same_stack(offered, &stack))
    {
        return false;
    }
    let from = context.position;
    let (source, destination) = if context.push {
        (from, context.target)
    } else {
        (context.target, from)
    };
    let Some(world) = crate::content::shared(context.world) else {
        return false;
    };
    if context.world.cancelled_by_plugin(|| {
        InventoryMoveItemEvent::new(
            world,
            source,
            destination,
            stack.item.registry_key.to_string(),
            1,
        )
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
    let (Some(server), Some(gate)) = (world.server.upgrade(), world.try_entity_checkpoint()) else {
        return false;
    };
    let entity = context.actor.get_entity();
    let Some(_actor_gate) = entity.try_checkpoint_mutation() else {
        return false;
    };
    if !entity.is_alive()
        || !ptr::eq(entity.world.load().as_ref(), world)
        || !entity.bounding_box.load().intersects(&context.bounds)
        || !native_entity::payload_matches(entity, payload)
    {
        return false;
    }
    let (block, inventory): (&Block, &dyn BlockEntity) = match context.source {
        ActorTransferSource::Hopper(hopper, _) => (&Block::HOPPER, *hopper),
        ActorTransferSource::Dropper(dropper, ..) => (&Block::DROPPER, *dropper),
        ActorTransferSource::Minecart(cart) => {
            return settle_minecart(context, *cart, &server, &gate, slot, stack, archive);
        }
    };
    let pos = context.position;
    let chunk_pos = pos.chunk_position();
    let (Some(dimension), Some(chunk)) = (
        dimension_key(world),
        world.level.read_chunk_sync(&chunk_pos, Arc::clone),
    ) else {
        return false;
    };
    let target = Target::Block {
        dimension,
        pos: [pos.0.x, pos.0.y, pos.0.z],
    };
    let path = saved_data::world_save_path(world);
    world
        .with_block_checkpoint(&gate, pos, |checkpoint| {
            let (_, relative) = pos.chunk_and_chunk_relative_position();
            let state = chunk.section.get_block_absolute_y(relative.x as usize, pos.0.y, relative.z as usize)?;
            if Block::from_state_id(state) != block
                || !world
                    .block_entities
                    .get(&chunk_pos)
                    .and_then(|entities| entities.get(&pos).cloned())
                    .is_some_and(|live| ptr::addr_eq(live.as_ref(), inventory))
                || world
                    .custom_block_entity_data
                    .get(&pos)
                    .is_some_and(|data| !data.is_empty())
                || matches!(context.source, ActorTransferSource::Hopper(hopper, true)
                    if hopper.cooldown_time.load(Ordering::Relaxed) > 0)
                || matches!(context.source, ActorTransferSource::Dropper(..)
                    if pos.offset(DispenserLikeProperties::from_state_id(state).facing.to_block_direction().to_offset()) != context.target)
            {
                return None;
            }
            let mut archive = Some(archive);
            let changed = inventory.try_inventory_checkpoint(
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
                context.inventory.mark_dirty();
            }
            Some(changed)
        })
        .is_some_and(|(changed, _)| changed)
}

fn settle_minecart(
    context: &Context<'_>,
    cart: &dyn EntityBase,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    slot: usize,
    stack: &ItemStack,
    archive: Edit,
) -> bool {
    let entity = cart.get_entity();
    let Some(_cart_gate) = entity.try_checkpoint_mutation() else {
        return false;
    };
    let pos = entity.pos.load();
    if !entity.is_alive()
        || entity.has_vehicle()
        || !ptr::eq(entity.world.load().as_ref(), context.world)
        || BlockPos::floored(pos.x, pos.y + 1.5, pos.z) != context.target
    {
        return false;
    }
    let Some((mut storage, record)) = records::checkpoint_root(server, context.world, gate, entity)
    else {
        return false;
    };
    let (Some(before), Some(saved_items)) = (
        records::encode(&storage.dimension, storage.id, &record),
        record.get_list("Items"),
    ) else {
        return false;
    };
    if !record.get_bool("Enabled").unwrap_or(true) {
        return false;
    }
    let mut archive = Some(archive);
    let committed = context
        .inventory
        .try_update_inventory(&mut |current, trial| {
            if saved_items != items(current).as_slice()
                || !edit_hopper(false, slot, stack, current, trial)
            {
                return false;
            }
            let mut next = record.clone();
            next.put("Items", NbtTag::List(items(trial)));
            let (Some(after), Some(archive)) = (
                records::encode(&storage.dimension, storage.id, &next),
                archive.take(),
            ) else {
                return false;
            };
            let transfer = Transfer {
                id: uuid::Uuid::new_v4(),
                edits: vec![
                    archive,
                    Edit {
                        target: Target::Entity(storage.id),
                        before: Some(before.clone()),
                        after: Some(after),
                    },
                ],
            };
            match saved_data::commit_transfer(
                &saved_data::world_save_path(context.world),
                &transfer,
                &mut storage,
            ) {
                TransferOutcome::Rejected(_) => false,
                TransferOutcome::Applied => true,
                TransferOutcome::CommittedPending(_) => {
                    saved_data::fail_stop("actor minecart transfer requires recovery")
                }
            }
        });
    if committed {
        context.inventory.mark_dirty();
    }
    committed
}

fn fits(slot: &ItemStack, stack: &ItemStack) -> bool {
    slot.is_empty()
        || (slot.are_items_and_components_equal(stack)
            && slot.item_count < slot.get_max_stack_size())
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
    if fits(item, stack) {
        item.increment(1);
        return true;
    }
    false
}
