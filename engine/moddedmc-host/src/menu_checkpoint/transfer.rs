//! Exact before/after images for transfers whose owners live in different files.
//! The decision is stored in the same save-global archive as native menu
//! checkpoints. A storage adapter must hold the participants' mutation fences
//! and persist an exact preimage before it may submit the decision.

use std::collections::HashSet;
use std::io::Cursor;

use moddedmc_api::abi::{MAX_PROJECTILE_BATCH, MAX_SAVED_DATA_BYTES};
use pumpkin_nbt::{
    BYTE_ARRAY_ID, COMPOUND_ID, END_ID, Error, INT_ARRAY_ID, INT_ID, LIST_ID, Nbt, STRING_ID,
    compound::NbtCompound,
    deserializer::{NbtReadHelper, NbtReadHelperJava},
    tag::NbtTag,
};
use uuid::Uuid;

use super::{digest, put_bytes};

pub mod block;
pub mod entity;
pub mod entity_tree;
pub mod passenger;
mod recovery;

pub use recovery::recover_startup;
pub mod player;

const MAX_SOURCE_PARTICIPANTS: usize = 16;
const MAX_PARTICIPANTS: usize = MAX_SOURCE_PARTICIPANTS + MAX_PROJECTILE_BATCH;
const VERSION: i32 = 1;
// One archive may contribute two full SavedData images, in addition to the original record budget.
pub const MAX_TRANSFER_BYTES: usize = 3 * MAX_SAVED_DATA_BYTES;

// The generic NBT tag reader caps byte arrays well below the SavedData limit.
pub fn read_bounded_byte_array<'a>(
    reader: &mut impl NbtReadHelper<'a>,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    let length = reader.get_i32()?;
    let len = usize::try_from(length).map_err(|_| Error::NegativeLength(length))?;
    if len > limit {
        return Err(Error::LargeLength(len));
    }
    Ok(reader
        .get_byte_array(len)?
        .iter()
        .map(|&b| b as u8)
        .collect())
}

/// Persistent identities only: never journal a runtime entity ID, block-state
/// number or process-local block incarnation.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Target {
    Player(Uuid),
    PlayerExperience(Uuid),
    PlayerInventoryExperience(Uuid),
    PlayerArrival(Uuid),
    PlayerLiving(Uuid),
    PlayerVitals(Uuid),
    PlayerFood(Uuid),
    PlayerConsumption(Uuid),
    PlayerMeal(Uuid),
    PlayerArrivalVitals(Uuid),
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
    PassengerDismount(passenger::DismountTarget),
    EntityTree {
        dimension: String,
        id: Uuid,
    },
    /// A new entity whose publication is deferred until source retirement.
    Publication(Uuid),
    Archive(String),
}

impl Target {
    /// Separate decisions may not own different projections of the same file.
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
            (
                Self::Entity(a) | Self::Publication(a) | Self::EntityTree { id: a, .. },
                Self::Entity(b) | Self::Publication(b),
            )
            | (Self::Entity(a) | Self::Publication(a), Self::EntityTree { id: b, .. })
            | (
                Self::Player(a)
                | Self::PlayerExperience(a)
                | Self::PlayerInventoryExperience(a)
                | Self::PlayerArrival(a)
                | Self::PlayerArrivalVitals(a)
                | Self::PlayerVitals(a)
                | Self::PlayerFood(a)
                | Self::PlayerConsumption(a)
                | Self::PlayerMeal(a)
                | Self::PlayerLiving(a),
                Self::Player(b)
                | Self::PlayerExperience(b)
                | Self::PlayerInventoryExperience(b)
                | Self::PlayerArrival(b)
                | Self::PlayerArrivalVitals(b)
                | Self::PlayerVitals(b)
                | Self::PlayerFood(b)
                | Self::PlayerConsumption(b)
                | Self::PlayerMeal(b)
                | Self::PlayerLiving(b),
            ) => a == b,
            (Self::PassengerDismount(a), Self::PassengerDismount(b)) => {
                a.ids().iter().any(|id| b.ids().contains(id))
            }
            (Self::PassengerDismount(dismount), Self::Entity(id) | Self::Publication(id))
            | (Self::Entity(id) | Self::Publication(id), Self::PassengerDismount(dismount)) => {
                dismount.ids().contains(id)
            }
            _ => self == other,
        }
    }

    fn conflicts_in_transfer(&self, other: &Self) -> bool {
        // Both images update disjoint fields of the player file during replay.
        !matches!(
            (self, other),
            (Self::Player(_), Self::PlayerExperience(_))
                | (Self::PlayerExperience(_), Self::Player(_))
        ) && self.overlaps(other)
    }

    fn encode(&self) -> Option<NbtCompound> {
        let mut tag = NbtCompound::new();
        match self {
            Self::Player(id)
            | Self::PlayerExperience(id)
            | Self::PlayerInventoryExperience(id)
            | Self::PlayerArrival(id)
            | Self::PlayerLiving(id)
            | Self::PlayerVitals(id)
            | Self::PlayerFood(id)
            | Self::PlayerConsumption(id)
            | Self::PlayerMeal(id)
            | Self::PlayerArrivalVitals(id)
            | Self::Entity(id)
            | Self::Publication(id) => {
                tag.put_string(
                    "kind",
                    match self {
                        Self::Player(_) => "player",
                        Self::PlayerExperience(_) => "player_experience",
                        Self::PlayerInventoryExperience(_) => "player_inventory_experience",
                        Self::PlayerArrival(_) => "player_arrival",
                        Self::PlayerLiving(_) => "player_living",
                        Self::PlayerVitals(_) => "player_vitals",
                        Self::PlayerFood(_) => "player_food",
                        Self::PlayerConsumption(_) => "player_consumption",
                        Self::PlayerMeal(_) => "player_meal",
                        Self::PlayerArrivalVitals(_) => "player_arrival_vitals",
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
            Self::PassengerDismount(dismount) => return dismount.encode(),
            Self::EntityTree { dimension, id } => {
                if !valid_dimension(dimension) {
                    return None;
                }
                tag.put_string("kind", "entity_tree".to_owned());
                tag.put_string("dimension", dimension.clone());
                tag.put_uuid("id", *id);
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
            "player_inventory_experience" if tag.child_tags.len() == 2 => {
                Self::PlayerInventoryExperience(tag.get_uuid("id")?)
            }
            "player_arrival" if tag.child_tags.len() == 2 => {
                Self::PlayerArrival(tag.get_uuid("id")?)
            }
            "player_living" if tag.child_tags.len() == 2 => Self::PlayerLiving(tag.get_uuid("id")?),
            "player_vitals" if tag.child_tags.len() == 2 => Self::PlayerVitals(tag.get_uuid("id")?),
            "player_food" if tag.child_tags.len() == 2 => Self::PlayerFood(tag.get_uuid("id")?),
            "player_consumption" if tag.child_tags.len() == 2 => {
                Self::PlayerConsumption(tag.get_uuid("id")?)
            }
            "player_meal" if tag.child_tags.len() == 2 => Self::PlayerMeal(tag.get_uuid("id")?),
            "player_arrival_vitals" if tag.child_tags.len() == 2 => {
                Self::PlayerArrivalVitals(tag.get_uuid("id")?)
            }
            "entity" if tag.child_tags.len() == 2 => Self::Entity(tag.get_uuid("id")?),
            "entity_tree" if tag.child_tags.len() == 3 => Self::EntityTree {
                dimension: tag.get_string("dimension")?.to_owned(),
                id: tag.get_uuid("id")?,
            },
            "publication" if tag.child_tags.len() == 2 => Self::Publication(tag.get_uuid("id")?),
            "block" if tag.child_tags.len() == 5 => Self::Block {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "cell" if tag.child_tags.len() == 5 => Self::Cell {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "passenger_dismount" | "passenger_dismount_v2" => {
                Self::PassengerDismount(passenger::DismountTarget::decode(tag)?)
            }
            "archive" if tag.child_tags.len() == 2 => {
                Self::Archive(tag.get_string("key")?.to_owned())
            }
            _ => return None,
        };
        (target.encode()?.eq(tag)).then_some(target)
    }

    fn read<'a>(reader: &mut impl NbtReadHelper<'a>) -> Option<Self> {
        let mut tag = NbtCompound::new();
        loop {
            let kind = reader.get_u8().ok()?;
            if kind == END_ID {
                break;
            }
            if tag.child_tags.len() == 5 {
                return None;
            }
            let name = reader.get_string().ok()?;
            let value = match kind {
                STRING_ID => NbtTag::String(reader.get_string().ok()?.into_owned().into()),
                INT_ID => NbtTag::Int(reader.get_i32().ok()?),
                INT_ARRAY_ID => {
                    let count = match (name.as_ref(), reader.get_i32().ok()?) {
                        (_, 4) => 4,
                        ("chunks", 6) => 6,
                        _ => return None,
                    };
                    NbtTag::IntArray(reader.get_i32_array(count).ok()?)
                }
                _ => return None,
            };
            if tag.child_tags.insert(name.into(), value).is_some() {
                return None;
            }
        }
        Self::decode(&tag)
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
        let single_archive = self
            .edits
            .iter()
            .filter(|edit| matches!(edit.target, Target::Archive(_)))
            .count()
            == 1;
        let mut archive_bytes = 0;
        let mut other_bytes = 0;
        let mut publications = 0;
        for edit in &self.edits {
            for image in [&edit.before, &edit.after].into_iter().flatten() {
                if image.len() > MAX_SAVED_DATA_BYTES {
                    return None;
                }
                if single_archive && matches!(edit.target, Target::Archive(_)) {
                    archive_bytes += image.len();
                } else {
                    other_bytes += image.len();
                    if other_bytes > MAX_SAVED_DATA_BYTES {
                        return None;
                    }
                }
            }
            if let Target::Publication(id) = &edit.target {
                publications += 1;
                if publications > MAX_PROJECTILE_BATCH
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
                .any(|target: &&Target| target.conflicts_in_transfer(&edit.target))
                || !seen.insert(&edit.target)
                || edit.before == edit.after
                || (matches!(edit.target, Target::PassengerDismount(_))
                    && (self.edits.len() != 1 || !passenger::valid_edit(edit)))
                || (matches!(edit.target, Target::Cell { .. })
                    && (edit.before.is_none() || edit.after.is_none()))
            {
                return None;
            }
            let mut tag = NbtCompound::new();
            tag.put_compound("target", edit.target.encode()?);
            for (name, value) in [("before", &edit.before), ("after", &edit.after)] {
                if let Some(value) = value {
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
        (encoded.len() - archive_bytes <= MAX_SAVED_DATA_BYTES).then_some(encoded)
    }

    pub fn decode(id: Uuid, encoded: &[u8]) -> Option<Self> {
        if encoded.len() > MAX_TRANSFER_BYTES {
            return None;
        }
        let (payload, checksum) = encoded.split_at_checked(encoded.len().checked_sub(32)?)?;
        if digest(payload).as_slice() != checksum {
            return None;
        }
        // Read the canonical v1 layout directly so image sizes and counts are
        // checked before allocating, while keeping the existing byte-array tags.
        let mut reader = NbtReadHelperJava::new(Cursor::new(payload));
        if reader.get_u8().ok()? != COMPOUND_ID
            || !reader.get_string().ok()?.is_empty()
            || reader.get_u8().ok()? != LIST_ID
            || reader.get_string().ok()? != "edits"
            || reader.get_u8().ok()? != COMPOUND_ID
        {
            return None;
        }
        let count = usize::try_from(reader.get_i32().ok()?).ok()?;
        if !(1..=MAX_PARTICIPANTS).contains(&count) {
            return None;
        }
        let mut edits = Vec::with_capacity(count);
        for _ in 0..count {
            let mut before = None;
            let mut after = None;
            let target = loop {
                let kind = reader.get_u8().ok()?;
                match (kind, reader.get_string().ok()?.as_ref()) {
                    (BYTE_ARRAY_ID, "after") if after.is_none() && before.is_none() => {
                        after =
                            Some(read_bounded_byte_array(&mut reader, MAX_SAVED_DATA_BYTES).ok()?);
                    }
                    (BYTE_ARRAY_ID, "before") if before.is_none() => {
                        before =
                            Some(read_bounded_byte_array(&mut reader, MAX_SAVED_DATA_BYTES).ok()?);
                    }
                    (COMPOUND_ID, "target") => break Target::read(&mut reader)?,
                    _ => return None,
                }
            };
            if reader.get_u8().ok()? != END_ID {
                return None;
            }
            edits.push(Edit {
                target,
                before,
                after,
            });
        }
        let transfer = Self { id, edits };
        // Also verifies the canonical target order, UUID and version in the record tail.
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
            if image != edit.before && !passenger::partial_apply(edit, image.as_deref()) {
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
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn large_archive_journal_rejects_oversized_images_and_unrelated_records() {
        let id = Uuid::new_v4();
        let target = Target::Archive("fixture:claims".into());
        let oversized = vec![0; MAX_SAVED_DATA_BYTES + 1];
        let mut edit = NbtCompound::new();
        edit.put_compound("target", target.encode().unwrap());
        put_bytes(&mut edit, "before", &oversized);
        let mut root = NbtCompound::new();
        root.put_list("edits", vec![NbtTag::Compound(edit)]);
        root.put_uuid("id", id);
        root.put_int("version", VERSION);
        let mut encoded = Nbt::from(root).write_canonical().to_vec();
        encoded.extend_from_slice(&digest(&encoded));
        assert!(Transfer::decode(id, &encoded).is_none());
        assert!(
            Transfer {
                id,
                edits: vec![Edit {
                    target,
                    before: Some(oversized),
                    after: None,
                }],
            }
            .encode()
            .is_none()
        );

        let before = Some(vec![1; MAX_SAVED_DATA_BYTES / 2]);
        let after = Some(vec![2; MAX_SAVED_DATA_BYTES / 2]);
        let mut transfer = Transfer {
            id,
            edits: vec![Edit {
                target: Target::Entity(Uuid::new_v4()),
                before,
                after,
            }],
        };
        assert!(
            transfer.encode().is_none(),
            "framing counts against the old limit"
        );
        transfer.edits.push(Edit {
            target: Target::Archive("fixture:claims".into()),
            before: None,
            after: Some(vec![3]),
        });
        assert!(
            transfer.encode().is_none(),
            "the archive allowance excludes other images"
        );
    }

    #[test]
    fn inventory_and_experience_can_share_one_decision() {
        let player = Uuid::new_v4();
        let inventory = Target::Player(player);
        let experience = Target::PlayerExperience(player);
        assert!(inventory.overlaps(&experience));
        let mut transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                Edit {
                    target: inventory,
                    before: Some(vec![1]),
                    after: Some(vec![2]),
                },
                Edit {
                    target: experience,
                    before: Some(5i32.to_le_bytes().to_vec()),
                    after: Some(4i32.to_le_bytes().to_vec()),
                },
            ],
        };
        assert!(
            transfer
                .encode()
                .and_then(|encoded| Transfer::decode(transfer.id, &encoded))
                .is_some()
        );
        transfer.edits.push(transfer.edits[1].clone());
        assert!(transfer.encode().is_none());
    }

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
