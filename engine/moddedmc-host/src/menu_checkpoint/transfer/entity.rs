//! Canonical entity records include their saved dimension and UUID. A
//! missing image denotes absence, never an unreadable or unindexed region.

use pumpkin_core::{server::Server, world::RootEntityCheckpoint};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use std::path::Path;
use uuid::Uuid;

use super::block::{wait, world_for};
use super::{Edit, ReplayError, Storage, Target, valid_dimension};

pub fn encode(dimension: &str, id: Uuid, record: &NbtCompound) -> Option<Vec<u8>> {
    if !valid_dimension(dimension)
        || record.get_uuid("UUID") != Some(id)
        || record.get_string("id")?.is_empty()
    {
        return None;
    }
    let mut wrapper = NbtCompound::new();
    wrapper.put_string("dimension", dimension.to_owned());
    wrapper.put_compound("record", record.clone());
    Some(Nbt::from(wrapper).write_canonical().to_vec())
}

pub(super) fn decode(id: Uuid, bytes: &[u8]) -> Option<(String, NbtCompound)> {
    let tag = crate::content::read_nbt(bytes)?;
    let dimension = tag.get_string("dimension")?.to_owned();
    let record = tag.get_compound("record")?.clone();
    (encode(&dimension, id, &record)?.as_slice() == bytes).then_some((dimension, record))
}

/// Recovery storage, used before ticks or admissions are started.
pub struct EntityStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

/// A live root record, with its lifecycle and mutation fences held by the caller.
pub struct LiveEntityStorage<'a, 'g> {
    pub server: &'a Server,
    pub world: &'a pumpkin_core::world::World,
    pub gate: &'g tokio::sync::MutexGuard<'a, ()>,
    pub pos: pumpkin_util::math::vector2::Vector2<i32>,
    pub id: Uuid,
    pub dimension: String,
}

/// Flush and validate an unmounted root while the caller holds its mutation fence.
pub fn checkpoint_root<'a, 'g>(
    server: &'a Server,
    world: &'a pumpkin_core::world::World,
    gate: &'g tokio::sync::MutexGuard<'a, ()>,
    actor: &pumpkin_core::entity::Entity,
) -> Option<(LiveEntityStorage<'a, 'g>, NbtCompound)> {
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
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
    wait(server, world.flush_entity_checkpoint(gate, pos)).ok()?;
    let record = world.checkpointed_entity_record(gate, pos, id)?;
    if record
        .get_list("Passengers")
        .is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    let dimension = crate::menu_checkpoint::dimension_key(world)?;
    Some((
        LiveEntityStorage {
            server,
            world,
            gate,
            pos,
            id,
            dimension,
        },
        record,
    ))
}

impl Storage for LiveEntityStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        match target {
            Target::Player(_) => {
                super::player::PlayerStorage(&self.server.player_data_storage).read(target)
            }
            Target::Entity(id) if *id == self.id => {
                let record = self
                    .world
                    .checkpointed_root_record(self.gate, self.pos, *id)
                    .map_err(|_| ReplayError::Unavailable)?;
                record
                    .as_ref()
                    .map(|record| encode(&self.dimension, *id, record).ok_or(ReplayError::Stale))
                    .transpose()
            }
            _ => Err(ReplayError::Unavailable),
        }
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if matches!(edit.target, Target::Player(_)) {
            return super::player::PlayerStorage(&self.server.player_data_storage).apply(edit);
        }
        if edit.target != Target::Entity(self.id) {
            return Err(ReplayError::Unavailable);
        }
        let parse = |image: &Option<Vec<u8>>| {
            let (dimension, record) = decode(self.id, image.as_deref()?)?;
            (dimension == self.dimension).then_some(record)
        };
        let before = parse(&edit.before).ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_ref()
            .map(|_| parse(&edit.after).ok_or(ReplayError::Stale))
            .transpose()?;
        wait(
            self.server,
            self.world.replace_checkpointed_root_record(
                self.gate,
                self.pos,
                self.id,
                &before,
                after.as_ref(),
            ),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

/// Archive discard uses only its fenced, durable root image.
pub struct DiscardEntityStorage<'a, 'g> {
    pub server: &'a Server,
    pub checkpoint: RootEntityCheckpoint<'a, 'g>,
    pub id: Uuid,
    pub dimension: String,
}

impl Storage for DiscardEntityStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if *target != Target::Entity(self.id) {
            return Err(ReplayError::Unavailable);
        }
        self.checkpoint
            .record()
            .map_err(|_| ReplayError::Unavailable)?
            .as_ref()
            .map(|record| encode(&self.dimension, self.id, record).ok_or(ReplayError::Stale))
            .transpose()
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target != Target::Entity(self.id) || edit.after.is_some() {
            return Err(ReplayError::Unavailable);
        }
        let (dimension, before) = edit
            .before
            .as_deref()
            .and_then(|bytes| decode(self.id, bytes))
            .ok_or(ReplayError::Stale)?;
        if dimension != self.dimension {
            return Err(ReplayError::Stale);
        }
        wait(self.server, self.checkpoint.replace(Some(&before), None))
            .map_err(|_| ReplayError::Unavailable)
    }
}

impl Storage for EntityStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let Target::Entity(id) = target else {
            return Err(ReplayError::Unavailable);
        };
        let worlds = self.server.worlds.load_full();
        let mut found = None;
        for world in worlds
            .iter()
            .filter(|world| world.level.level_folder.root_folder == self.root)
        {
            if let Some(record) = wait(self.server, world.dormant_entity_record(*id))
                .map_err(|_| ReplayError::Unavailable)?
            {
                let dimension =
                    crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Stale)?;
                let image = encode(&dimension, *id, &record).ok_or(ReplayError::Stale)?;
                if found.replace(image).is_some() {
                    return Err(ReplayError::Stale);
                }
            }
        }
        Ok(found)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::Entity(id) = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        if self.read(&edit.target)? != edit.before {
            return Err(ReplayError::Stale);
        }
        let parse = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_deref()
                .map(|bytes| decode(*id, bytes).ok_or(ReplayError::Stale))
                .transpose()
        };
        let before = parse(&edit.before)?;
        let after = parse(&edit.after)?;
        let dimension = before
            .as_ref()
            .or(after.as_ref())
            .ok_or(ReplayError::Stale)?
            .0
            .as_str();
        if after.as_ref().is_some_and(|(dim, _)| dim != dimension) {
            return Err(ReplayError::Stale);
        }
        let world = world_for(self.server, self.root, dimension)?;
        wait(
            self.server,
            world.replace_dormant_entity_record(
                *id,
                before.as_ref().map(|(_, record)| record),
                after.as_ref().map(|(_, record)| record),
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
    fn entity_image_binds_uuid_dimension_and_exact_record() {
        let id = Uuid::new_v4();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".to_owned());
        let bytes = encode("DIM-1", id, &record).unwrap();
        assert_eq!(
            decode(id, &bytes),
            Some(("DIM-1".to_owned(), record.clone()))
        );
        assert!(decode(Uuid::new_v4(), &bytes).is_none());
        assert!(encode("../outside", id, &record).is_none());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(decode(id, &trailing).is_none());
    }
}
