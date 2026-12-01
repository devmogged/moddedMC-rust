//! Stable block identity and complete, canonical block-entity NBT images.

use pumpkin_core::{server::Server, world::World};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use std::{future::Future, path::Path, sync::Arc};

use super::{Edit, ReplayError, Storage, Target};

pub(super) fn wait<T>(server: &Server, future: impl Future<Output = T>) -> T {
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
}
