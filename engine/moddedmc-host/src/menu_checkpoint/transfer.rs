//! Exact before/after images for transfers whose owners live in different files.
//! The decision is stored in the same save-global archive as native menu
//! checkpoints. A storage adapter must hold the participants' mutation fences
//! and persist an exact preimage before it may submit the decision.

use std::collections::HashSet;

use moddedmc_api::abi::MAX_SAVED_DATA_BYTES;
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use uuid::Uuid;

use super::{bytes, digest, put_bytes};

pub mod block;
pub mod entity;
mod recovery;

pub(crate) use recovery::recover_startup;
pub mod player;

const MAX_PARTICIPANTS: usize = 16;
const VERSION: i32 = 1;

/// Persistent identities only: never journal a runtime entity ID, block-state
/// number or process-local block incarnation.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Target {
    Player(Uuid),
    Block { dimension: String, pos: [i32; 3] },
    Entity(Uuid),
    Archive(String),
}

impl Target {
    fn encode(&self) -> Option<NbtCompound> {
        let mut tag = NbtCompound::new();
        match self {
            Self::Player(id) | Self::Entity(id) => {
                tag.put_string(
                    "kind",
                    if matches!(self, Self::Player(_)) {
                        "player".to_owned()
                    } else {
                        "entity".to_owned()
                    },
                );
                tag.put_uuid("id", *id);
            }
            Self::Block { dimension, pos } => {
                if !valid_dimension(dimension) {
                    return None;
                }
                tag.put_string("kind", "block".to_owned());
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
            "entity" if tag.child_tags.len() == 2 => Self::Entity(tag.get_uuid("id")?),
            "block" if tag.child_tags.len() == 5 => Self::Block {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayError {
    Unavailable,
    Stale,
}

impl Transfer {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if !(2..=MAX_PARTICIPANTS).contains(&self.edits.len()) {
            return None;
        }
        let mut seen = HashSet::new();
        let mut list = Vec::with_capacity(self.edits.len());
        let mut image_bytes = 0usize;
        for edit in &self.edits {
            if !seen.insert(&edit.target) || edit.before == edit.after {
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
        if !(2..=MAX_PARTICIPANTS).contains(&list.len()) {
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
