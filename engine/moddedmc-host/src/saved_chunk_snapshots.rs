//! Bounded, read-only native snapshots. Never acquire a chunk ticket.

use std::ffi::c_void;
use std::time::Duration;

use moddedmc_api::abi::{self, Pos, SavedChunkCell, SavedChunkCompletion, Str};
use pumpkin_core::world::World;
use pumpkin_data::{BlockStateId, block_properties::BLOCK_ENTITY_TYPES, chunk::ChunkStatus};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::{block::BlockStateCodec, chunk::ChunkData};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::{interfaces::STOP, lock, native::SERVER};

pub static TABLE: abi::SavedChunkSnapshotsV1 = abi::SavedChunkSnapshotsV1 {
    size: size_of::<abi::SavedChunkSnapshotsV1>(),
    request,
};

static ADMISSION: Semaphore = Semaphore::const_new(abi::SAVED_CHUNK_MAX_IN_FLIGHT);
const MAX_BATCH_BYTES: usize = 4 << 20;
const LIVE_READ_ATTEMPTS: usize = 8;
const LIVE_READ_BACKOFF: Duration = Duration::from_millis(10);

#[derive(Default)]
struct Cell {
    status: u32,
    state: Vec<u8>,
    entity: Vec<u8>,
}

struct Pending {
    dimension: String,
    positions: Vec<Pos>,
    cells: Vec<Cell>,
    ctx: *mut c_void,
    completed: SavedChunkCompletion,
    _permit: SemaphorePermit<'static>,
}

// SAFETY: accepting the request transfers its opaque completion context to this task.
unsafe impl Send for Pending {}

impl Drop for Pending {
    fn drop(&mut self) {
        let cells: Vec<_> = self
            .positions
            .iter()
            .zip(&self.cells)
            .map(|(&pos, cell)| SavedChunkCell {
                pos,
                status: cell.status,
                state: Str::new(&cell.state),
                entity: Str::new(&cell.entity),
            })
            .collect();
        // SAFETY: the accepted callback and context live until this one completion;
        // all data is borrowed until it returns. Dropped tasks report unknown.
        unsafe {
            (self.completed)(
                self.ctx,
                Str::from(self.dimension.as_str()),
                cells.as_ptr(),
                cells.len(),
            );
        }
    }
}

unsafe extern "C" fn request(
    dimension: Str,
    positions: *const Pos,
    count: usize,
    ctx: *mut c_void,
    completed: SavedChunkCompletion,
) -> bool {
    if positions.is_null()
        || !(1..=abi::SAVED_CHUNK_MAX_POSITIONS).contains(&count)
        || dimension.len > 256
    {
        return false;
    }
    // SAFETY: the input slice and dimension are borrowed for submission only.
    let positions = unsafe { std::slice::from_raw_parts(positions, count) };
    // SAFETY: the dimension is borrowed for submission only.
    let dimension = unsafe { dimension.str() };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load();
    let mut matching = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == dimension);
    let Some(world) = matching.next().cloned() else {
        return false;
    };
    if matching.next().is_some() {
        return false;
    }
    let first = block_pos(positions[0]).chunk_position();
    if positions.iter().any(|&pos| {
        let pos = block_pos(pos);
        !world.is_in_build_limit(pos) || pos.chunk_position() != first
    }) {
        return false;
    }
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let Ok(permit) = ADMISSION.try_acquire() else {
        return false;
    };
    let mut pending = Pending {
        dimension: dimension.to_owned(),
        positions: positions.to_vec(),
        cells: (0..count).map(|_| Cell::default()).collect(),
        ctx,
        completed,
        _permit: permit,
    };
    server.spawn_task(async move {
        for attempt in 0..LIVE_READ_ATTEMPTS {
            match world
                .level
                .read_chunk_snapshot(first, |chunk, live| {
                    capture(&world, chunk, &pending.positions, live)
                })
                .await
            {
                Ok(Some(Some(cells))) => pending.cells = cells,
                Ok(None) => {
                    for cell in &mut pending.cells {
                        cell.status = abi::SAVED_CHUNK_MISSING;
                    }
                }
                // A live mutation fence can be busy during normal player ticks.
                // Release every map/fence guard before the bounded retry, and
                // resolve live versus saved again rather than reuse a stale image.
                Ok(Some(None)) if attempt + 1 < LIVE_READ_ATTEMPTS => {
                    tokio::time::sleep(LIVE_READ_BACKOFF).await;
                    continue;
                }
                Ok(Some(None)) | Err(_) => {}
            }
            break;
        }
        drop(pending);
    });
    drop(gate);
    true
}

const fn block_pos(pos: Pos) -> BlockPos {
    BlockPos::new(pos.x, pos.y, pos.z)
}

fn capture(world: &World, chunk: &ChunkData, positions: &[Pos], live: bool) -> Option<Vec<Cell>> {
    if chunk.status != ChunkStatus::Full {
        return Some(positions.iter().map(|_| Cell::default()).collect());
    }
    let mut remaining = MAX_BATCH_BYTES;
    let mut encode_cell = |pos, record: Option<(BlockStateId, Option<NbtCompound>)>| {
        let cell = record
            .and_then(|(state, entity)| encode(state, pos, entity, remaining))
            .unwrap_or_default();
        remaining -= cell.state.len() + cell.entity.len();
        cell
    };
    let positions = positions.iter().copied().map(block_pos);
    if live {
        return world.try_capture_block_snapshots(chunk, positions, encode_cell);
    }
    Some(
        positions
            .map(|pos| {
                let (_, rel) = pos.chunk_and_chunk_relative_position();
                let read = || {
                    let pending = chunk.pending_block_entities.lock().ok()?;
                    let state = chunk.section.get_block_absolute_y(
                        rel.x as usize,
                        rel.y,
                        rel.z as usize,
                    )?;
                    Some((state, pending.get(&pos).cloned()))
                };
                encode_cell(pos, read())
            })
            .collect(),
    )
}

fn encode(
    state: BlockStateId,
    pos: BlockPos,
    entity: Option<NbtCompound>,
    remaining: usize,
) -> Option<Cell> {
    let native = pumpkin_data::content::state(state.as_u32());
    let entity_type = if let Some(native) = native {
        native.entity.map(str::to_owned)
    } else if state.to_state().has_block_entity() {
        let name = BLOCK_ENTITY_TYPES.get(state.to_state().block_entity_type as usize)?;
        Some(format!("minecraft:{name}"))
    } else {
        None
    };
    let entity = match (entity_type, entity) {
        (None, None) => Vec::new(),
        (Some(expected), Some(entity))
            if entity.get_string("id") == Some(expected.as_str())
                && entity.get_int("x") == Some(pos.0.x)
                && entity.get_int("y") == Some(pos.0.y)
                && entity.get_int("z") == Some(pos.0.z) =>
        {
            Nbt::from(entity).write_canonical().to_vec()
        }
        _ => return None,
    };
    let state = Nbt::from(BlockStateCodec::state_to_nbt(state))
        .write_canonical()
        .to_vec();
    if entity.len() > abi::MAX_BLOCK_ENTITY_BYTES || state.len() + entity.len() > remaining {
        return None;
    }
    Some(Cell {
        status: abi::SAVED_CHUNK_PRESENT,
        state,
        entity,
    })
}
