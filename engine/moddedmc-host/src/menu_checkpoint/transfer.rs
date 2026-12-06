//! Exact before/after images for transfers whose owners live in different files.
//! The decision is stored in the same save-global archive as native menu
//! checkpoints. A storage adapter must hold the participants' mutation fences
//! and persist an exact preimage before it may submit the decision.

use std::collections::HashSet;

use moddedmc_api::abi::{MAX_BLOCK_BREAK_DROPS, MAX_SAVED_DATA_BYTES};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use uuid::Uuid;

use super::{bytes, digest, put_bytes};

pub mod block;
pub mod entity;
mod recovery;

pub use recovery::recover_startup;
pub mod player;

const MAX_SOURCE_PARTICIPANTS: usize = 16;
const MAX_PARTICIPANTS: usize = MAX_SOURCE_PARTICIPANTS + MAX_BLOCK_BREAK_DROPS;
const VERSION: i32 = 1;

/// Persistent identities only: never journal a runtime entity ID, block-state
/// number or process-local block incarnation.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Target {
    Player(Uuid),
    PlayerExperience(Uuid),
    PlayerArrival(Uuid),
    Block {
        dimension: String,
        pos: [i32; 3],
    },
    /// A complete block state and optional block entity at this cell.
    Cell {
        dimension: String,
        pos: [i32; 3],
    },
    Entity(Uuid),
    /// A new entity whose publication is deferred until source retirement.
    Publication(Uuid),
    Archive(String),
}

impl Target {
    /// Legacy block-entity edits and complete cell edits share a participant.
    pub fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Block {
                    dimension: a,
                    pos: x,
                }
                | Self::Cell {
                    dimension: a,
                    pos: x,
                },
                Self::Block {
                    dimension: b,
                    pos: y,
                }
                | Self::Cell {
                    dimension: b,
                    pos: y,
                },
            ) => a == b && x == y,
            (Self::Entity(a) | Self::Publication(a), Self::Entity(b) | Self::Publication(b)) => {
                a == b
            }
            (
                Self::Player(a) | Self::PlayerExperience(a) | Self::PlayerArrival(a),
                Self::Player(b) | Self::PlayerExperience(b) | Self::PlayerArrival(b),
            ) => a == b,
            _ => self == other,
        }
    }

    fn encode(&self) -> Option<NbtCompound> {
        let mut tag = NbtCompound::new();
        match self {
            Self::Player(id)
            | Self::PlayerExperience(id)
            | Self::PlayerArrival(id)
            | Self::Entity(id)
            | Self::Publication(id) => {
                tag.put_string(
                    "kind",
                    match self {
                        Self::Player(_) => "player",
                        Self::PlayerExperience(_) => "player_experience",
                        Self::PlayerArrival(_) => "player_arrival",
                        Self::Publication(_) => "publication",
                        _ => "entity",
                    }
                    .to_owned(),
                );
                tag.put_uuid("id", *id);
            }
            Self::Block { dimension, pos } | Self::Cell { dimension, pos } => {
                if !valid_dimension(dimension) {
                    return None;
                }
                tag.put_string(
                    "kind",
                    if matches!(self, Self::Cell { .. }) {
                        "cell"
                    } else {
                        "block"
                    }
                    .to_owned(),
                );
                tag.put_string("dimension", dimension.clone());
                for (axis, value) in ["x", "y", "z"].into_iter().zip(pos) {
                    tag.put_int(axis, *value);
                }
            }
            Self::Archive(key) => {
                if !crate::saved_data::valid_checkpoint_participant(key) {
                    return None;
                }
                tag.put_string("kind", "archive".to_owned());
                tag.put_string("key", key.clone());
            }
        }
        Some(tag)
    }

    fn decode(tag: &NbtCompound) -> Option<Self> {
        let target = match tag.get_string("kind")? {
            "player" if tag.child_tags.len() == 2 => Self::Player(tag.get_uuid("id")?),
            "player_experience" if tag.child_tags.len() == 2 => {
                Self::PlayerExperience(tag.get_uuid("id")?)
            }
            "player_arrival" if tag.child_tags.len() == 2 => {
                Self::PlayerArrival(tag.get_uuid("id")?)
            }
            "entity" if tag.child_tags.len() == 2 => Self::Entity(tag.get_uuid("id")?),
            "publication" if tag.child_tags.len() == 2 => Self::Publication(tag.get_uuid("id")?),
            "block" if tag.child_tags.len() == 5 => Self::Block {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "cell" if tag.child_tags.len() == 5 => Self::Cell {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "archive" if tag.child_tags.len() == 2 => {
                Self::Archive(tag.get_string("key")?.to_owned())
            }
            _ => return None,
        };
        (target.encode()?.eq(tag)).then_some(target)
    }
}

fn valid_dimension(dimension: &str) -> bool {
    dimension.len() <= 512
        && (dimension.is_empty()
            || dimension.split('/').all(|part| {
                !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
            }))
}

/// None is a missing participant (for example an entity that is being
/// captured or released). Some(empty) is a present, empty archive value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edit {
    pub target: Target,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transfer {
    pub id: Uuid,
    pub edits: Vec<Edit>,
}

/// Adapters must own all live participant locks/fences for the whole call.
/// Reads return the authoritative *durable* image, not a stale cached value.
/// An apply either persists the exact after-image or reports failure; a
/// committed decision is never rolled back on a subsequent failure.
pub trait Storage {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError>;
    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError>;
}

impl Storage for &mut dyn Storage {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        (**self).read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        (**self).apply(edit)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayError {
    Unavailable,
    Stale,
}

impl Transfer {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if !(1..=MAX_PARTICIPANTS).contains(&self.edits.len()) {
            return None;
        }
        let mut seen = HashSet::new();
        let mut list = Vec::with_capacity(self.edits.len());
        let mut image_bytes = 0usize;
        let mut publications = 0;
        for edit in &self.edits {
            if let Target::Publication(id) = &edit.target {
                publications += 1;
                if publications > MAX_BLOCK_BREAK_DROPS
                    || edit.before.is_some()
                    || edit
                        .after
                        .as_deref()
                        .and_then(|bytes| super::DropPlan::decode(*id, bytes))
                        .is_none()
                {
                    return None;
                }
            }
            if seen
                .iter()
                .any(|target: &&Target| target.overlaps(&edit.target))
                || !seen.insert(&edit.target)
                || edit.before == edit.after
                || (matches!(edit.target, Target::Cell { .. })
                    && (edit.before.is_none() || edit.after.is_none()))
            {
                return None;
            }
            let mut tag = NbtCompound::new();
            tag.put_compound("target", edit.target.encode()?);
            for (name, value) in [("before", &edit.before), ("after", &edit.after)] {
                if let Some(value) = value {
                    image_bytes = image_bytes.checked_add(value.len())?;
                    if image_bytes > MAX_SAVED_DATA_BYTES {
                        return None;
                    }
                    put_bytes(&mut tag, name, value);
                }
            }
            list.push(NbtTag::Compound(tag));
        }
        if self.edits.len() - publications > MAX_SOURCE_PARTICIPANTS {
            return None;
        }
        let mut tag = NbtCompound::new();
        tag.put_int("version", VERSION);
        tag.put_uuid("id", self.id);
        tag.put("edits", NbtTag::List(list));
        let mut encoded = Nbt::from(tag).write_canonical().to_vec();
        encoded.extend_from_slice(&digest(&encoded));
        (encoded.len() <= MAX_SAVED_DATA_BYTES).then_some(encoded)
    }

    pub fn decode(id: Uuid, encoded: &[u8]) -> Option<Self> {
        if encoded.len() > MAX_SAVED_DATA_BYTES {
            return None;
        }
        let (payload, checksum) = encoded.split_at_checked(encoded.len().checked_sub(32)?)?;
        if digest(payload).as_slice() != checksum {
            return None;
        }
        let mut cursor = std::io::Cursor::new(payload);
        let tag = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
            &mut cursor,
        ))
        .ok()?
        .root_tag;
        if cursor.position() != payload.len() as u64
            || tag.child_tags.len() != 3
            || tag.get_int("version") != Some(VERSION)
            || tag.get_uuid("id") != Some(id)
        {
            return None;
        }
        let list = tag.get_list("edits")?;
        if !(1..=MAX_PARTICIPANTS).contains(&list.len()) {
            return None;
        }
        let edits = list
            .iter()
            .map(|tag| {
                let tag = tag.extract_compound()?;
                let before = if tag.get("before").is_some() {
                    Some(bytes(tag, "before")?)
                } else {
                    None
                };
                let after = if tag.get("after").is_some() {
                    Some(bytes(tag, "after")?)
                } else {
                    None
                };
                if tag.child_tags.len()
                    != 1 + usize::from(before.is_some()) + usize::from(after.is_some())
                {
                    return None;
                }
                Some(Edit {
                    target: Target::decode(tag.get_compound("target")?)?,
                    before,
                    after,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let transfer = Self { id, edits };
        // Enforce unique identities, exact encoding, and bounded images.
        (transfer.encode()?.as_slice() == encoded).then_some(transfer)
    }

    pub fn check_preimages(&self, storage: &mut impl Storage) -> Result<(), ReplayError> {
        for edit in &self.edits {
            if storage.read(&edit.target)? != edit.before {
                return Err(ReplayError::Stale);
            }
        }
        Ok(())
    }

    /// Inspect every participant before changing any. A conflicting image is
    /// never overwritten, and already acknowledged images are not applied twice.
    pub fn replay(&self, storage: &mut impl Storage) -> Result<(), ReplayError> {
        let mut pending = Vec::new();
        for edit in &self.edits {
            let image = storage.read(&edit.target)?;
            if image == edit.after {
                continue;
            }
            if image != edit.before {
                return Err(ReplayError::Stale);
            }
            pending.push(edit);
        }
        for edit in pending {
            storage.apply(edit)?;
            if storage.read(&edit.target)? != edit.after {
                return Err(ReplayError::Unavailable);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_block_and_cell_cannot_share_one_decision() {
        let dimension = "DIM-1".to_owned();
        let pos = [1, 2, 3];
        let block = Target::Block {
            dimension: dimension.clone(),
            pos,
        };
        let cell = Target::Cell { dimension, pos };
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                Edit {
                    target: block.clone(),
                    before: Some(vec![1]),
                    after: Some(vec![2]),
                },
                Edit {
                    target: cell.clone(),
                    before: Some(vec![3]),
                    after: Some(vec![4]),
                },
            ],
        };
        assert!(block.overlaps(&cell));
        assert!(transfer.encode().is_none());
        let mut transfer = transfer;
        transfer.edits.remove(0);
        assert!(
            transfer
                .encode()
                .and_then(|bytes| Transfer::decode(transfer.id, &bytes))
                .is_some()
        );
        transfer.edits[0].after = None;
        assert!(transfer.encode().is_none());
    }
}
