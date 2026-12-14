//! Ground-to-container transfers commit the source and receiver under one journal.
use super::{PlannedEntity, archive_insert, collect_plan, content_handler, dispatch_content};
use crate::{
    content::{entity, world},
    menu_checkpoint::{
        self,
        transfer::{
            Edit, Target, Transfer,
            block::{LiveCellStorage, decode_participant, wait},
            entity as records,
        },
    },
    saved_data::{self, TransferOutcome},
    stacks::read_stack,
};
use moddedmc_api::abi::{self, EntityRef, Pos, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::EntityBase,
    world::{BlockCellChange, BlockCellSnapshot},
};
use pumpkin_data::{Block, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

pub static GROUND_INSERT: abi::GroundContainerInsertV1BlockEntity =
    abi::GroundContainerInsertV1BlockEntity {
        base: abi::GroundContainerInsertV1 {
            size: size_of::<abi::GroundContainerInsertV1BlockEntity>(),
            native,
            custom,
        },
        block_entity,
    };

fn image(stack: &ItemStack) -> Option<Vec<u8>> {
    Some(Nbt::from(stack.to_nbt()?).write_canonical().to_vec())
}

/// The debit and offered stack are derived from the same canonical entity preimage.
pub fn debit(
    dimension: &str,
    id: Uuid,
    record: &NbtCompound,
    expected: &[u8],
    amount: u32,
) -> Option<(Edit, ItemStack, ItemStack)> {
    let before = ItemStack::read_item_stack(record.get_compound("Item")?)?;
    let amount = u8::try_from(amount).ok()?;
    if amount == 0 || amount > before.item_count || image(&before)?.as_slice() != expected {
        return None;
    }
    let offered = before.copy_with_count(amount);
    let mut remaining = before.clone();
    remaining.decrement(amount);
    let after =
        crate::player_transactions::debit_record(record, id, &before, &remaining, true).ok()?;
    let after = match after.as_ref() {
        Some(record) => Some(records::encode(dimension, id, record)?),
        None => None,
    };
    Some((
        Edit {
            target: Target::Entity(id),
            before: Some(records::encode(dimension, id, record)?),
            after,
        },
        offered,
        remaining,
    ))
}

pub(super) fn with_ground<T>(
    raw: WorldRef,
    source: EntityRef,
    expected: Str,
    amount: u32,
    apply: impl FnOnce(records::LiveEntityStorage<'_, '_>, Edit, &ItemStack) -> Option<T>,
) -> Option<T> {
    if expected.len == 0 || expected.ptr.is_null() || expected.len > abi::MAX_STACK_BYTES {
        return None;
    }
    // SAFETY: the world, entity and bounded stack image are borrowed for this call.
    let (world, item, expected) = unsafe {
        (
            world(raw)?,
            entity(source)?.get_item_entity()?,
            expected.bytes(),
        )
    };
    let base = item.get_entity();
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let gate = world.try_entity_checkpoint()?;
    let mutation = base.try_checkpoint_mutation()?;
    let id = base.entity_uuid;
    let pos = base.chunk_pos.load();
    if base.is_removed()
        || base.get_vehicle().is_some()
        || !std::ptr::eq(world, base.world.load().as_ref())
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
            || if std::ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    wait(&server, world.flush_entity_checkpoint(&gate, pos)).ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let (edit, offered, remaining) = debit(&dimension, id, &record, expected, amount)?;
    let mut live = item.get_item_stack().try_lock().ok()?;
    if image(&live)?.as_slice() != expected {
        return None;
    }
    let storage = records::LiveEntityStorage {
        server: &server,
        world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    let result = apply(storage, edit, &offered)?;
    let empty = remaining.is_empty();
    *live = remaining;
    drop(live);
    drop(mutation);
    if empty {
        base.remove();
    } else {
        item.init_data_tracker();
    }
    drop(gate);
    Some(result)
}

unsafe extern "C" fn native(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    slot: u32,
    source: EntityRef,
    expected: Str,
    receiver: Str,
    amount: u32,
) -> bool {
    if receiver.len != 0 && receiver.ptr.is_null() {
        return false;
    }
    let receiver = if receiver.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = read_stack(receiver) {
        stack
    } else {
        return false;
    };
    with_ground(
        raw,
        source,
        expected,
        amount,
        |mut storage, edit, offered| {
            archive_insert::insert_from(
                storage.world,
                storage.server,
                storage.gate,
                pos,
                face,
                Some((slot, receiver.clone())),
                offered,
                edit,
                &mut storage,
            )
            .then_some(())
        },
    )
    .is_some()
}

// Outer None rejects the insert; inner None means no block cell change.
#[allow(clippy::option_option)]
fn custom_plan(
    raw: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    storage: records::LiveEntityStorage<'_, '_>,
    debit: Edit,
    offered: &ItemStack,
) -> Option<Option<BlockCellChange>> {
    let handler = content_handler(raw, position, face)?;
    if !handler.input || (slot != u32::MAX && slot != handler.outputs) {
        return None;
    }
    let callback = crate::content::item_insert_plan(Block::from_state_id(handler.state))?;
    let (world, gate) = (storage.world, storage.gate);
    let (before, _) =
        world.with_block_checkpoint(gate, handler.position, |checkpoint| checkpoint.snapshot())?;
    if before.state != handler.state || before.incarnation == 0 {
        return None;
    }
    let original = Nbt::from(before.entity.clone()?).write_canonical();
    let mut current = original.to_vec();
    let single = image(&offered.copy_with_count(1))?;
    if single.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    for _ in 0..offered.item_count {
        if current.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return None;
        }
        let mut plan = PlannedEntity::default();
        let sink = Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_plan,
        };
        // SAFETY: the registered pure callback borrows only these images and synchronous sink.
        let accepted = dispatch_content(|| unsafe {
            callback(
                handler.state.as_u32(),
                handler.face.to_index(),
                Str::new(&current),
                Str::new(&single),
                sink,
            )
        });
        if !accepted || plan.invalid {
            return None;
        }
        let next = plan.bytes?;
        if next == current {
            return None;
        }
        current = next;
    }
    let after = crate::content::read_nbt(&current)?;
    credit_block(storage, debit, handler.position, before, after)
}

// Outer None rejects the insert; inner None means no block state change.
#[allow(clippy::option_option)]
fn credit_block(
    storage: records::LiveEntityStorage<'_, '_>,
    debit: Edit,
    position: BlockPos,
    before: BlockCellSnapshot,
    after: NbtCompound,
) -> Option<Option<BlockCellChange>> {
    let (server, world, gate) = (storage.server, storage.world, storage.gate);
    let pos = [position.0.x, position.0.y, position.0.z];
    let state = before.state;
    let ((), change) = world.with_block_checkpoint(gate, position, |checkpoint| {
        let dimension = storage.dimension.clone();
        let (mut storage, edit) = LiveCellStorage::prepare(
            server,
            checkpoint,
            dimension,
            pos,
            before,
            state,
            Some(after),
            storage,
        )?;
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![debit, edit?],
        };
        match saved_data::commit_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("ground container insert requires recovery")
            }
        }
    })?;
    Some(change)
}

unsafe extern "C" fn block_entity(
    raw: WorldRef,
    source: EntityRef,
    expected: Str,
    amount: u32,
    edit: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the ABI borrows the descriptor and its slices for this call.
    let Some(edit) = unsafe { edit.as_ref() }.and_then(decode_participant) else {
        return false;
    };
    if !crate::content::owns_block_in_tick(raw, edit.expected.state) {
        return false;
    }
    let result = with_ground(raw, source, expected, amount, |storage, debit, _| {
        credit_block(
            storage,
            debit,
            edit.position,
            edit.expected,
            edit.replacement,
        )
    });
    publish_credit(raw, result)
}

unsafe extern "C" fn custom(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    slot: u32,
    source: EntityRef,
    expected: Str,
    amount: u32,
) -> bool {
    let result = with_ground(raw, source, expected, amount, |storage, debit, offered| {
        custom_plan(raw, pos, face, slot, storage, debit, offered)
    });
    publish_credit(raw, result)
}

#[allow(clippy::option_option)]
fn publish_credit(raw: WorldRef, result: Option<Option<BlockCellChange>>) -> bool {
    let Some(change) = result else {
        return false;
    };
    if let Some(change) = change {
        // SAFETY: the world is borrowed for the synchronous ABI call.
        if let Some(world) = unsafe { world(raw) } {
            change.publish(world);
        }
    }
    true
}
