//! Stable block identity and complete, canonical block-entity NBT images.

use pumpkin_core::{
    server::Server,
    world::{BlockCellCheckpoint, BlockCellSnapshot, World},
};
use pumpkin_data::BlockStateId;
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::{block::BlockStateCodec, level::SyncChunk};
use std::{future::Future, path::Path, sync::Arc};

use super::{Edit, ReplayError, Storage, Target};

pub(crate) fn wait<T>(server: &Server, future: impl Future<Output = T>) -> T {
    let run = || server.runtime.block_on(future);
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::block_in_place(run)
    } else {
        run()
    }
}

pub(super) fn world_for(
    server: &Server,
    root: &Path,
    dimension: &str,
) -> Result<Arc<World>, ReplayError> {
    let worlds = server.worlds.load();
    let mut matching = worlds.iter().filter(|world| {
        world.level.level_folder.root_folder == root
            && crate::menu_checkpoint::dimension_key(world).as_deref() == Some(dimension)
    });
    let world = matching.next().ok_or(ReplayError::Unavailable)?;
    if matching.next().is_some() {
        return Err(ReplayError::Stale);
    }
    Ok(world.clone())
}

fn decode(pos: [i32; 3], bytes: &[u8]) -> Option<NbtCompound> {
    let tag = crate::content::read_nbt(bytes)?;
    if tag.get_string("id")?.is_empty()
        || [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?] != pos
        || Nbt::from(tag.clone()).write_canonical().as_ref() != bytes
    {
        return None;
    }
    Some(tag)
}

pub struct BlockStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

impl Storage for BlockStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let Target::Block { dimension, pos } = target else {
            return Err(ReplayError::Unavailable);
        };
        let world = world_for(self.server, self.root, dimension)?;
        let image = wait(
            self.server,
            world.durable_block_entity_image(BlockPos::new(pos[0], pos[1], pos[2])),
        )
        .map_err(|_| ReplayError::Unavailable)?;
        image
            .map(|tag| {
                let bytes = Nbt::from(tag).write_canonical().to_vec();
                decode(*pos, &bytes).ok_or(ReplayError::Stale)?;
                Ok(bytes)
            })
            .transpose()
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::Block { dimension, pos } = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        if before.get_string("id") != after.get_string("id") {
            return Err(ReplayError::Stale);
        }
        let world = world_for(self.server, self.root, dimension)?;
        wait(
            self.server,
            world.durable_replace_block_entity(
                BlockPos::new(pos[0], pos[1], pos[2]),
                &before,
                &after,
            ),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

/// Durable state names/properties rather than session-local registry IDs.
/// A cell always exists within a saved chunk; an empty block entity is not
/// an absent participant. Restrict entity-bearing cells to registered custom
/// entities, whose complete NBT is the authoritative saved representation.
#[derive(Clone, Debug, PartialEq)]
struct CellImage {
    state: BlockStateId,
    entity: Option<NbtCompound>,
}

impl CellImage {
    fn encode(&self, pos: [i32; 3]) -> Option<Vec<u8>> {
        let expected_entity =
            pumpkin_data::content::state(self.state.as_u32()).and_then(|entry| entry.entity);
        match &self.entity {
            Some(entity) => {
                if entity.get_string("id") != expected_entity
                    || expected_entity.is_none()
                    || entity.get("PumpkinCustomData").is_some()
                    || entity.get("BukkitValues").is_some()
                    || [
                        entity.get_int("x")?,
                        entity.get_int("y")?,
                        entity.get_int("z")?,
                    ] != pos
                {
                    return None;
                }
            }
            None if self.state.to_state().has_block_entity() || expected_entity.is_some() => {
                return None;
            }
            None => {}
        }
        let mut tag = NbtCompound::new();
        tag.put_compound("state", BlockStateCodec::state_to_nbt(self.state));
        if let Some(entity) = &self.entity {
            tag.put_compound("entity", entity.clone());
        }
        Some(Nbt::from(tag).write_canonical().to_vec())
    }

    fn decode(pos: [i32; 3], bytes: &[u8]) -> Option<Self> {
        let tag = crate::content::read_nbt(bytes)?;
        let state = BlockStateCodec::state_from_nbt(tag.get_compound("state")?)?;
        let image = Self {
            state,
            entity: tag.get_compound("entity").cloned(),
        };
        (image.encode(pos)?.as_slice() == bytes).then_some(image)
    }

    fn read_chunk(chunk: &SyncChunk, pos: BlockPos) -> Option<Self> {
        let (_, relative) = pos.chunk_and_chunk_relative_position();
        Some(Self {
            state: chunk.section.get_block_absolute_y(
                relative.x as usize,
                relative.y,
                relative.z as usize,
            )?,
            entity: chunk.pending_block_entities.lock().ok()?.get(&pos).cloned(),
        })
    }
}

/// Pair a live cell with the other journal participants. Every read remains
/// under the pinned world checkpoint; the preimage is flushed before staging.
pub struct LiveCellStorage<'a, 'b, S> {
    server: &'a Server,
    checkpoint: &'a mut BlockCellCheckpoint<'b>,
    target: Target,
    expected: BlockCellSnapshot,
    other: S,
}

impl<'a, 'b, S: Storage> LiveCellStorage<'a, 'b, S> {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        server: &'a Server,
        checkpoint: &'a mut BlockCellCheckpoint<'b>,
        dimension: String,
        pos: [i32; 3],
        expected: BlockCellSnapshot,
        state: BlockStateId,
        entity: Option<NbtCompound>,
        other: S,
    ) -> Option<(Self, Option<Edit>)> {
        if checkpoint.snapshot().as_ref() != Some(&expected) {
            return None;
        }
        let before = CellImage {
            state: expected.state,
            entity: expected.entity.clone(),
        }
        .encode(pos)?;
        let after = CellImage { state, entity }.encode(pos)?;
        wait(server, checkpoint.flush()).ok()?;
        let target = Target::Cell { dimension, pos };
        let edit = (before != after).then(|| Edit {
            target: target.clone(),
            before: Some(before),
            after: Some(after),
        });
        Some((
            Self {
                server,
                checkpoint,
                target,
                expected,
                other,
            },
            edit,
        ))
    }
}

impl<S: Storage> Storage for LiveCellStorage<'_, '_, S> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if target != &self.target {
            return self.other.read(target);
        }
        let Target::Cell { pos, .. } = target else {
            return Err(ReplayError::Stale);
        };
        let snapshot = self.checkpoint.snapshot().ok_or(ReplayError::Unavailable)?;
        CellImage {
            state: snapshot.state,
            entity: snapshot.entity,
        }
        .encode(*pos)
        .map(Some)
        .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target != self.target {
            return self.other.apply(edit);
        }
        let Target::Cell { pos, .. } = &edit.target else {
            return Err(ReplayError::Stale);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        if before.state != self.expected.state
            || before.entity != self.expected.entity
            || !self
                .checkpoint
                .replace(&self.expected, after.state, after.entity.as_ref())
        {
            return Err(ReplayError::Stale);
        }
        wait(self.server, self.checkpoint.flush()).map_err(|_| ReplayError::Unavailable)
    }
}

/// Startup-only storage for physical cell transitions. Never generate an
/// unknown chunk, or treat a failed disk read as air. Live publication must
/// use a separate fenced adapter; a loaded chunk is rejected here.
pub struct CellStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

impl CellStorage<'_> {
    fn chunk(
        &self,
        dimension: &str,
        pos: BlockPos,
    ) -> Result<(Arc<World>, SyncChunk), ReplayError> {
        let world = world_for(self.server, self.root, dimension)?;
        let chunk_pos = pos.chunk_position();
        if !world.is_in_build_limit(pos) || world.level.is_chunk_loaded(&chunk_pos) {
            return Err(ReplayError::Unavailable);
        }
        let chunk = wait(self.server, world.level.fetch_saved_chunk(chunk_pos))
            .map_err(|_| ReplayError::Unavailable)?
            .ok_or(ReplayError::Unavailable)?;
        Ok((world, chunk))
    }
}

impl Storage for CellStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let Target::Cell { dimension, pos } = target else {
            return Err(ReplayError::Unavailable);
        };
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (_, chunk) = self.chunk(dimension, position)?;
        CellImage::read_chunk(&chunk, position)
            .and_then(|image| image.encode(*pos))
            .map(Some)
            .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::Cell { dimension, pos } = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (world, chunk) = self.chunk(dimension, position)?;
        if CellImage::read_chunk(&chunk, position).as_ref() != Some(&before) {
            return Err(ReplayError::Stale);
        }
        let (chunk_pos, relative) = position.chunk_and_chunk_relative_position();
        {
            let mut records = chunk
                .pending_block_entities
                .lock()
                .map_err(|_| ReplayError::Unavailable)?;
            chunk
                .set_block_absolute_y_if(
                    relative.x as usize,
                    relative.y,
                    relative.z as usize,
                    after.state,
                    |state| state == before.state,
                )
                .ok_or(ReplayError::Stale)?;
            if let Some(entity) = after.entity {
                records.insert(position, entity);
            } else {
                records.remove(&position);
            }
        }
        if before.state != after.state {
            chunk
                .light_populated
                .store(false, std::sync::atomic::Ordering::Release);
        }
        wait(
            self.server,
            world.level.write_chunk_durable(chunk_pos, chunk),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn block_image_rejects_wrong_position_and_noncanonical_bytes() {
        let mut tag = NbtCompound::new();
        tag.put_string("id", "fixture:container".to_owned());
        for (key, value) in [("x", -17), ("y", 64), ("z", 3)] {
            tag.put_int(key, value);
        }
        tag.put_int("contents", 4);
        let encoded = Nbt::from(tag.clone()).write_canonical();
        assert_eq!(decode([-17, 64, 3], &encoded), Some(tag));
        assert!(decode([-16, 64, 3], &encoded).is_none());
        let mut trailing = encoded.to_vec();
        trailing.push(0);
        assert!(decode([-17, 64, 3], &trailing).is_none());
    }

    #[test]
    fn cell_image_distinguishes_air_from_water_and_rejects_unbound_nbt() {
        use pumpkin_data::Block;
        let pos = [-17, 64, 3];
        let air = CellImage {
            state: Block::AIR.default_state.id,
            entity: None,
        };
        let water = CellImage {
            state: Block::WATER.default_state.id,
            entity: None,
        };
        let encoded = air.encode(pos).unwrap();
        assert_eq!(CellImage::decode(pos, &encoded), Some(air.clone()));
        assert_ne!(encoded, water.encode(pos).unwrap());
        let mut forged = crate::content::read_nbt(&encoded).unwrap();
        forged.put_compound("entity", NbtCompound::new());
        assert!(CellImage::decode(pos, &Nbt::from(forged).write_canonical()).is_none());
        let chest = CellImage {
            state: Block::CHEST.default_state.id,
            entity: None,
        };
        assert!(chest.encode(pos).is_none());
    }
}
