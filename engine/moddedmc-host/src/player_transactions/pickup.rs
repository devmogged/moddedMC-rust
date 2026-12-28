//! Existing pickup and block-pick hook dispatch and settlement.

use super::{
    ACTIVE_PICKUP, ActivePickup, Arc, BLOCK_PICK, BlockPickHook, EntityBase, EntityRef, ItemStack,
    LiveEntityStorage, NbtCompound, PICKUP, PickupHook, Player, Str, Target, Transfer,
    TransferEdit, Uuid, WorldRef, abi, compare_archive_impl, complete_archive, debit_record,
    entity, menu_checkpoint, parse_stack, same, saved_data,
};

pub fn register_transfer_hooks(
    owner: &'static str,
    pickup: Option<PickupHook>,
    pick: Option<abi::BlockPickFn>,
    journaled_pick: Option<abi::JournaledBlockPickFn>,
) {
    if let Some(callback) = pickup {
        PICKUP.push((owner, callback));
        let _ = pumpkin_core::entity::item::install_item_pickup_hook(dispatch_pickup);
    }
    if let Some(callback) = pick {
        BLOCK_PICK.push(BlockPickHook::Legacy(callback));
        let _ = pumpkin_core::net::java::play::pick_item::install_block_pick_hook(dispatch_pick);
    }
    if let Some(callback) = journaled_pick {
        BLOCK_PICK.push(BlockPickHook::Journaled(callback));
        let _ = pumpkin_core::net::java::play::pick_item::install_block_pick_hook(dispatch_pick);
    }
}

fn pickup_stack_image(stack: &ItemStack) -> Option<Vec<u8>> {
    Some(
        pumpkin_nbt::Nbt::from(stack.to_nbt()?)
            .write_canonical()
            .to_vec(),
    )
}

/// Both images are derived by the host; the callback supplies only a destination.
pub fn journaled_pickup_transfer(
    dimension: &str,
    id: Uuid,
    record: &NbtCompound,
    owner: String,
    expected: &[u8],
    destination: &[u8],
) -> Option<(Transfer, ItemStack)> {
    let source = ItemStack::read_item_stack(record.get_compound("Item")?)?;
    if source.is_empty() || pickup_stack_image(&source)?.as_slice() != expected {
        return None;
    }
    if debit_record(record, id, &source, ItemStack::EMPTY, false)
        .ok()?
        .is_some()
    {
        return None;
    }
    let credit = if destination.is_empty() {
        source.clone()
    } else {
        let mut existing = crate::stacks::read_stack(Str::new(destination))?;
        if existing.is_empty()
            || !existing.are_items_and_components_equal(&source)
            || pickup_stack_image(&existing)?.as_slice() != destination
        {
            return None;
        }
        let total = existing.item_count.checked_add(source.item_count)?;
        if total > existing.get_max_stack_size() {
            return None;
        }
        existing.set_count(total);
        existing
    };
    if credit.item_count > credit.get_max_stack_size() {
        return None;
    }
    let after = pickup_stack_image(&credit)?;
    if after.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    Some((
        Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Entity(id),
                    before: Some(entity::encode(dimension, id, record)?),
                    after: None,
                },
                TransferEdit {
                    target: Target::Archive(owner),
                    before: Some(destination.to_vec()),
                    after: Some(after),
                },
            ],
        },
        source,
    ))
}

fn journaled_pickup(
    item: &pumpkin_core::entity::item::ItemEntity,
    player: &Player,
    key: u64,
    expected: &[u8],
) -> Option<()> {
    let owner = saved_data::output_archive_key(key)?;
    let base = item.get_entity();
    let world = player.world();
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let path = saved_data::world_save_path(&world);
    let destination = saved_data::pickup_archive_image(&path, &owner)?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = base.try_checkpoint_mutation()?;
    let id = base.entity_uuid;
    let pos = base.chunk_pos.load();
    if base.is_removed()
        || base.get_vehicle().is_some()
        || item.get_pickup_delay() != 0
        || !std::ptr::eq(world.as_ref(), base.world.load().as_ref())
    {
        return None;
    }
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let (transfer, source) =
        journaled_pickup_transfer(&dimension, id, &record, owner, expected, &destination)?;
    let mut live = item.get_item_stack().try_lock().ok()?;
    if pickup_stack_image(&live)?.as_slice() != expected {
        return None;
    }
    let mut storage = LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    complete_archive(saved_data::commit_persisted_archive_transfer(
        &path,
        &transfer,
        &mut storage,
    ))?;
    *live = ItemStack::EMPTY.clone();
    drop(live);
    drop(mutation);
    item.finish_transfer_pickup(player, &source, 0);
    drop(gate);
    Some(())
}

fn dispatch_pickup(
    item: &pumpkin_core::entity::item::ItemEntity,
    player: &std::sync::Arc<pumpkin_core::entity::player::Player>,
) -> bool {
    let Some(callbacks) = PICKUP.snapshot() else {
        return false;
    };
    let world = player.world();
    let live_player = player.as_ref();
    let player: &dyn EntityBase = live_player;
    let entity: &dyn EntityBase = item;
    for &(owner, callback) in callbacks.iter() {
        let Some(nbt) = item
            .get_item_stack()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .to_nbt()
        else {
            return false;
        };
        let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
        let handled = match callback {
            PickupHook::Legacy(callback) => {
                let active = ActivePickup {
                    owner,
                    world: Arc::as_ptr(&world).cast(),
                    entity: (&raw const entity).cast(),
                };
                let previous = ACTIVE_PICKUP.replace(Some(active));
                // SAFETY: all borrowed handles and stack bytes remain live during dispatch.
                let result = unsafe {
                    callback(
                        active.world,
                        (&raw const player).cast(),
                        active.entity,
                        Str::new(&bytes),
                    )
                };
                ACTIVE_PICKUP.set(previous);
                result
            }
            PickupHook::Journaled(callback) => {
                // SAFETY: borrowed handles and stack bytes remain live during dispatch.
                let key = unsafe {
                    callback(
                        std::sync::Arc::as_ptr(&world).cast(),
                        (&raw const player).cast(),
                        Str::new(&bytes),
                    )
                };
                key != 0 && journaled_pickup(item, live_player, key, &bytes).is_some()
            }
        };
        if handled {
            return true;
        }
        // A committed debit must not fall through to vanilla even if a mod
        // panics after commit or another contact changed the source.
        if item.get_entity().is_removed()
            || item
                .get_item_stack()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .to_nbt()
                .is_none_or(|current| pumpkin_nbt::Nbt::from(current).write_canonical() != bytes)
        {
            return true;
        }
    }
    false
}

fn dispatch_pick(
    player: &std::sync::Arc<pumpkin_core::entity::player::Player>,
    stack: &ItemStack,
) -> bool {
    let Some(callbacks) = BLOCK_PICK.snapshot() else {
        return false;
    };
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
    let world = player.world();
    let player: &dyn EntityBase = player.as_ref();
    let raw_world = std::sync::Arc::as_ptr(&world).cast();
    let raw_player = (&raw const player).cast();
    for &callback in callbacks.iter() {
        match callback {
            BlockPickHook::Legacy(callback) => {
                // SAFETY: all borrowed handles and stack bytes remain live during dispatch.
                if unsafe { callback(raw_world, raw_player, Str::new(&bytes)) } {
                    return true;
                }
            }
            BlockPickHook::Journaled(callback) => {
                let mut context = BlockPickContext {
                    world: raw_world,
                    player: raw_player,
                    picked_stack: &bytes,
                    attempted: false,
                    committed: false,
                };
                // SAFETY: context, handles and stack bytes remain live for this synchronous callback.
                let _handled = unsafe {
                    callback(
                        raw_world,
                        raw_player,
                        Str::new(&bytes),
                        (&raw mut context).cast(),
                        commit_block_pick,
                    )
                };
                // A durable decision suppresses vanilla even if the mod panics
                // or returns false after the host has committed it.
                if context.committed {
                    return true;
                }
            }
        }
    }
    false
}

struct BlockPickContext<'a> {
    world: WorldRef,
    player: EntityRef,
    picked_stack: &'a [u8],
    attempted: bool,
    committed: bool,
}

unsafe extern "C" fn commit_block_pick(
    raw: *mut std::ffi::c_void,
    edit: *const abi::ArchiveItemEdit,
) -> bool {
    // SAFETY: the dispatcher supplies this stack context for the active callback.
    let Some(context) = (unsafe { raw.cast::<BlockPickContext<'_>>().as_mut() }) else {
        return false;
    };
    if context.attempted {
        return false;
    }
    context.attempted = true;
    // SAFETY: the plan is borrowed only for this synchronous commit call.
    let Some(edit) = (unsafe { edit.as_ref() }) else {
        return false;
    };
    if !edit.expected_present
        || !(-1..=8).contains(&edit.selected)
        || edit.selected < 0
        || !(0..=8).contains(&edit.selected_after)
        || !edit.cursor.is_null()
        || !edit.item.is_null()
        || edit.slot_count == 0
        || edit.slot_count > 36
        || edit.slots.is_null()
    {
        return false;
    }
    // SAFETY: the bounded, nonempty slot array is borrowed for this call.
    let slots = unsafe { std::slice::from_raw_parts(edit.slots, edit.slot_count) };
    if slots.iter().any(|slot| slot.slot >= 36) {
        return false;
    }
    let destination = edit.selected_after as u32;
    let Some(target) = slots.iter().find(|slot| slot.slot == destination) else {
        return false;
    };
    let (Some(before), Some(after), Some(picked)) = (
        parse_stack(target.expected),
        parse_stack(target.replacement),
        parse_stack(Str::new(context.picked_stack)),
    ) else {
        return false;
    };
    if same(&before, &after) || !same(&after, &picked) {
        return false;
    }
    let committed = compare_archive_impl(context.world, context.player, edit, None, false);
    context.committed = committed;
    committed
}
