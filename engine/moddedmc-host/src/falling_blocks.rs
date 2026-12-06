//! Durable transitions between a loaded content cell and its native falling actor.
use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, atomic::Ordering},
};

use moddedmc_api::abi::{self, Pos, Str};
use pumpkin_core::{
    block::blocks::falling::FallingBlock,
    entity::{
        EntityBase,
        falling::{ContentLanding, FallingEntity},
    },
    world::{BlockCellChange, BlockCellSnapshot, DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::Block;
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::tick::TickPriority;
use uuid::Uuid;

use crate::{
    block_output::{self, OutputAbsence},
    content,
    menu_checkpoint::{
        self, DropPlan,
        transfer::{
            Edit, Target, Transfer,
            block::{LiveCellStorage, wait},
            entity::{self, LiveEntityStorage},
        },
    },
    saved_data::{self, TransferOutcome},
};

pub fn takeoff(world: &Arc<World>, position: BlockPos, block: &Block) {
    let Some(below) = world.get_block_state_id_if_loaded(&position.down()) else {
        return;
    };
    if !FallingBlock::can_fall_through(below.to_state(), below.to_block()) {
        return;
    }
    let Some((state, incarnation, data)) = world.content_entity_snapshot(&position) else {
        return;
    };
    if state.to_block().id != block.id {
        return;
    }
    let Some((falling, leftover)) =
        FallingEntity::prepare_content_fall(world, position, state, data.clone())
    else {
        return;
    };
    let expected = BlockCellSnapshot {
        state,
        incarnation,
        entity: Some(data),
    };
    if publish_fall(world, position, expected, leftover, &falling).is_none() {
        world.schedule_block_tick(block, position, 2, TickPriority::Normal);
    }
}

fn publish_fall(
    world: &World,
    position: BlockPos,
    expected: BlockCellSnapshot,
    leftover: pumpkin_data::BlockStateId,
    falling: &FallingEntity,
) -> Option<()> {
    let server = world.server.upgrade()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let mut record = NbtCompound::new();
    falling.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    let plan = DropPlan {
        dimension: dimension.clone(),
        record,
    };
    let ids = [plan.id()?];
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
        let (mut storage, cell) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            coordinates(position),
            expected,
            leftover,
            None,
            OutputAbsence {
                server: &server,
                world,
                ids: &ids,
            },
        )?;
        let transfer = block_output::cell_drop_transfer(cell?, None, &[plan])?;
        settle(saved_data::commit_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ))
    })?;
    drop(gate);
    if let Some(change) = change {
        change.publish(world);
    }
    Some(())
}

pub fn land(world: &World, landing: ContentLanding<'_>) -> bool {
    let Some((owner, callback)) = content::falling_landing(landing.state) else {
        return false;
    };
    let nbt = Nbt::from(landing.block_data.clone()).write_canonical();
    if nbt.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return false;
    }
    let from = pos(landing.source);
    let to = pos(landing.position);
    let state = landing.state.as_u32();
    let mut context = LandingContext {
        world,
        landing,
        owner,
        committed: None,
    };
    let raw = abi::FallingLanding {
        world: ptr::from_ref(world).cast(),
        from,
        to,
        state,
        nbt: Str::new(&nbt),
        context: ptr::from_mut(&mut context).cast(),
        commit,
    };
    // SAFETY: the mod stays loaded and all context data is borrowed synchronously.
    unsafe { callback(&raw const raw) };
    let Some(change) = context.committed else {
        return false;
    };
    change.publish(world);
    true
}

struct LandingContext<'a> {
    world: &'a World,
    landing: ContentLanding<'a>,
    owner: &'static str,
    committed: Option<BlockCellChange>,
}

unsafe extern "C" fn commit(raw: *mut c_void, archive: *const abi::OutputArchiveEdit) -> bool {
    // SAFETY: the host lends this exclusive context for the synchronous callback.
    let context = unsafe { &mut *raw.cast::<LandingContext<'_>>() };
    if context.committed.is_some() {
        return false;
    }
    // SAFETY: the mod borrows the optional edit and its slices until return.
    let archive = if let Some(archive) = unsafe { archive.as_ref() } {
        let Some(edit) = block_output::archive_edit(archive) else {
            return false;
        };
        if !matches!(&edit.target, Target::Archive(key)
            if key.split_once(':').is_some_and(|(owner, _)| owner == context.owner))
        {
            return false;
        }
        Some(edit)
    } else {
        None
    };
    context.committed = commit_landing(context.world, &context.landing, archive);
    context.committed.is_some()
}

fn commit_landing(
    world: &World,
    landing: &ContentLanding<'_>,
    archive: Option<Edit>,
) -> Option<BlockCellChange> {
    if saved_data::external_checkpoint().is_some() {
        return None;
    }
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let actor = landing.actor.get_entity();
    let mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || actor.get_vehicle().is_some()
        || actor.has_passengers()
        || actor.block_pos.load() != landing.position
        || !actor.on_ground.load(Ordering::Relaxed)
        || !ptr::eq(world, actor.world.load().as_ref())
    {
        return None;
    }
    let id = actor.entity_uuid;
    let chunk = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|w| w.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [chunk]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    wait(&server, world.flush_entity_checkpoint(&gate, chunk)).ok()?;
    let record = world.checkpointed_entity_record(&gate, chunk, id)?;
    if !FallingEntity::is_journaled_content_record(&record) {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let source = Edit {
        target: Target::Entity(id),
        before: Some(entity::encode(&dimension, id, &record)?),
        after: None,
    };
    let ((), change) = world.with_block_checkpoint(&gate, landing.position, |checkpoint| {
        let expected = BlockCellSnapshot {
            state: landing.expected,
            incarnation: 0,
            entity: None,
        };
        let (mut storage, cell) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension.clone(),
            coordinates(landing.position),
            expected,
            landing.state,
            Some(landing.block_data.clone()),
            LiveEntityStorage {
                server: &server,
                world,
                gate: &gate,
                pos: chunk,
                id,
                dimension,
            },
        )?;
        let transfer = landing_transfer(source, cell?, archive);
        settle(saved_data::commit_persisted_archive_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ))
    })?;
    // Keep the consumed actor out of saves before releasing either fence.
    actor.removed.store(true, Ordering::Release);
    drop(mutation);
    drop(gate);
    change
}

pub fn landing_transfer(source: Edit, cell: Edit, archive: Option<Edit>) -> Transfer {
    let mut edits = Vec::with_capacity(3);
    edits.extend(archive);
    edits.extend([source, cell]);
    Transfer {
        id: Uuid::new_v4(),
        edits,
    }
}

fn settle(result: TransferOutcome) -> Option<()> {
    match result {
        TransferOutcome::Applied => Some(()),
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("falling block requires recovery")
        }
    }
}

const fn coordinates(position: BlockPos) -> [i32; 3] {
    [position.0.x, position.0.y, position.0.z]
}

const fn pos(position: BlockPos) -> Pos {
    let [x, y, z] = coordinates(position);
    Pos { x, y, z }
}
