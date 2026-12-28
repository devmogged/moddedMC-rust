//! Exact before/after images for transfers whose owners live in different files.
//! The decision is stored in the same save-global archive as native menu
//! checkpoints. A storage adapter must hold the participants' mutation fences
//! and persist an exact preimage before it may submit the decision.

use std::collections::HashSet;
use std::io::Cursor;

use moddedmc_api::abi::{
    MAX_NATIVE_CART_STRUCTURE_CELLS, MAX_PROJECTILE_BATCH, MAX_SAVED_DATA_BYTES,
};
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
const MAX_MOUNTED_PARTICIPANTS: usize = MAX_NATIVE_CART_STRUCTURE_CELLS + 1;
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
    /// A structure cell in one funded native cart carry or landing.
    MountedCell {
        dimension: String,
        pos: [i32; 3],
    },
    /// A plain source cell whose native flow must be scheduled before retirement.
    FluidCell {
        dimension: String,
        pos: [i32; 3],
    },
    /// An ordinary bucket cell with its paired owner archive and optional filled return.
    BucketCell {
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
                }
                | Self::MountedCell {
                    dimension: a,
                    pos: x,
                }
                | Self::BucketCell {
                    dimension: a,
                    pos: x,
                }
                | Self::FluidCell {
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
                }
                | Self::MountedCell {
                    dimension: b,
                    pos: y,
                }
                | Self::BucketCell {
                    dimension: b,
                    pos: y,
                }
                | Self::FluidCell {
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

    fn cell_position(&self) -> Option<(&str, [i32; 3])> {
        match self {
            Self::Cell { dimension, pos }
            | Self::MountedCell { dimension, pos }
            | Self::FluidCell { dimension, pos }
            | Self::BucketCell { dimension, pos } => Some((dimension, *pos)),
            _ => None,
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
            Self::Block { dimension, pos }
            | Self::Cell { dimension, pos }
            | Self::MountedCell { dimension, pos }
            | Self::FluidCell { dimension, pos }
            | Self::BucketCell { dimension, pos } => {
                if !valid_dimension(dimension) {
                    return None;
                }
                let kind = match self {
                    Self::Cell { .. } => "cell",
                    Self::MountedCell { .. } => "mounted_cell",
                    Self::FluidCell { .. } => "fluid_cell",
                    Self::BucketCell { .. } => "bucket_cell",
                    _ => "block",
                };
                tag.put_string("kind", kind.to_owned());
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
            "mounted_cell" if tag.child_tags.len() == 5 => Self::MountedCell {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "bucket_cell" if tag.child_tags.len() == 5 => Self::BucketCell {
                dimension: tag.get_string("dimension")?.to_owned(),
                pos: [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?],
            },
            "fluid_cell" if tag.child_tags.len() == 5 => Self::FluidCell {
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
/// After-images must be durable before `finish` returns successfully; a
/// committed decision is never rolled back on a subsequent failure.
pub trait Storage {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError>;
    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError>;
    fn finish(&mut self) -> Result<(), ReplayError> {
        Ok(())
    }
}

impl Storage for &mut dyn Storage {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        (**self).read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        (**self).apply(edit)
    }

    fn finish(&mut self) -> Result<(), ReplayError> {
        (**self).finish()
    }
}

/// Route the existing one-decision cell journal into its two pinned worlds.
/// Player records, when present in an existing catalogue decision, remain local.
pub struct SplitContentStorage<'a> {
    pub(crate) local_dimension: &'a str,
    pub(crate) remote_dimension: &'a str,
    pub(crate) local: &'a mut dyn Storage,
    pub(crate) remote: &'a mut dyn Storage,
}

impl SplitContentStorage<'_> {
    fn for_target(&mut self, target: &Target) -> Result<&mut dyn Storage, ReplayError> {
        if matches!(target, Target::Player(_)) {
            return Ok(&mut *self.local);
        }
        let Target::Cell { dimension, .. } = target else {
            return Err(ReplayError::Unavailable);
        };
        if dimension == self.local_dimension {
            Ok(&mut *self.local)
        } else if dimension == self.remote_dimension {
            Ok(&mut *self.remote)
        } else {
            Err(ReplayError::Unavailable)
        }
    }
}

impl Storage for SplitContentStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.for_target(target)?.read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.for_target(&edit.target)?.apply(edit)
    }

    fn finish(&mut self) -> Result<(), ReplayError> {
        let local = self.local.finish();
        local.and(self.remote.finish())
    }
}

#[cfg(test)]
mod split_content_storage_tests {
    use super::*;

    struct Side {
        value: u8,
        writes: usize,
        finishes: usize,
    }

    impl Storage for Side {
        fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            Ok(Some(vec![self.value]))
        }

        fn apply(&mut self, _: &Edit) -> Result<(), ReplayError> {
            self.writes += 1;
            Ok(())
        }

        fn finish(&mut self) -> Result<(), ReplayError> {
            self.finishes += 1;
            Ok(())
        }
    }

    #[test]
    fn split_content_storage_keeps_equal_positions_in_distinct_worlds() {
        let mut local = Side {
            value: 1,
            writes: 0,
            finishes: 0,
        };
        let mut remote = Side {
            value: 2,
            writes: 0,
            finishes: 0,
        };
        let here = Target::Cell {
            dimension: "here".into(),
            pos: [1, 70, 2],
        };
        let there = Target::Cell {
            dimension: "there".into(),
            pos: [1, 70, 2],
        };
        let unknown = Target::Cell {
            dimension: "unknown".into(),
            pos: [1, 70, 2],
        };
        let finish_result = {
            let mut split = SplitContentStorage {
                local_dimension: "here",
                remote_dimension: "there",
                local: &mut local,
                remote: &mut remote,
            };
            assert_eq!(split.read(&here), Ok(Some(vec![1])));
            assert_eq!(split.read(&there), Ok(Some(vec![2])));
            assert_eq!(split.read(&unknown), Err(ReplayError::Unavailable));
            // Preserve the existing catalogue player's local record routing.
            assert_eq!(split.read(&Target::Player(Uuid::nil())), Ok(Some(vec![1])));
            for target in [here, there] {
                assert_eq!(
                    split.apply(&Edit {
                        target,
                        before: Some(vec![1]),
                        after: Some(vec![2]),
                    }),
                    Ok(())
                );
            }
            split.finish()
        };
        assert_eq!(finish_result, Ok(()));
        assert_eq!((local.writes, remote.writes), (1, 1));
        assert_eq!((local.finishes, remote.finishes), (1, 1));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayError {
    Unavailable,
    Stale,
}

/// The existing grouped-cell subset has only one external participant:
/// an already funded cargo archive, or a new actor taking plain terrain.
fn mounted_shape(edits: &[Edit]) -> bool {
    let [owner, first, rest @ ..] = edits else {
        return false;
    };
    let Target::MountedCell { dimension, .. } = &first.target else {
        return false;
    };
    let cells = std::iter::once(first).chain(rest);
    match (&owner.target, &owner.before, &owner.after) {
        (Target::Archive(_), Some(_), Some(_)) => cells.into_iter().all(|edit| {
            matches!(&edit.target, Target::MountedCell { dimension: key, .. } if key == dimension)
        }),
        (Target::Publication(id), None, Some(bytes)) => {
            edits.len() <= moddedmc_api::abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS + 1
                && super::DropPlan::decode(*id, bytes)
                    .is_some_and(|plan| plan.dimension == *dimension)
                && cells.into_iter().all(|edit| {
                    matches!(&edit.target, Target::MountedCell { dimension: key, .. } if key == dimension)
                        && block::valid_terrain_capture_edit(edit)
                })
        }
        _ => false,
    }
}

fn large_terrain_landing(edits: &[Edit]) -> bool {
    let [
        Edit {
            target: Target::Entity(source),
            before: Some(before),
            after: None,
        },
        drops @ ..,
    ] = edits
    else {
        return false;
    };
    let Some((dimension, source)) = entity::decode(*source, before) else {
        return false;
    };
    crate::native_entity::is_terrain_capture(&source)
        && drops.len() <= moddedmc_api::abi::MAX_NATIVE_TERRAIN_LANDING_DROPS
        && drops.iter().all(|edit| {
            let (Target::Publication(id), None, Some(bytes)) =
                (&edit.target, &edit.before, &edit.after)
            else {
                return false;
            };
            super::DropPlan::decode(*id, bytes).is_some_and(|plan| {
                plan.dimension == dimension
                    && plan.record.get_string("id") == Some("minecraft:item")
            })
        })
}

impl Transfer {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mounted = self
            .edits
            .iter()
            .any(|edit| matches!(edit.target, Target::MountedCell { .. }));
        let terrain_landing =
            self.edits.len() > MAX_PROJECTILE_BATCH && large_terrain_landing(&self.edits);
        if if mounted {
            self.edits.len() > MAX_MOUNTED_PARTICIPANTS || !mounted_shape(&self.edits)
        } else {
            !terrain_landing && !(1..=MAX_PARTICIPANTS).contains(&self.edits.len())
        } {
            return None;
        }
        // A bucket may settle its archive and, only on pickup, one exact filled
        // return. Check the native transition before replay touches any participant.
        if self
            .edits
            .iter()
            .any(|e| matches!(e.target, Target::BucketCell { .. }))
            && !block::valid_archive_bucket(&self.edits)
        {
            return None;
        }
        if !block::valid_paired_flower_sources(&self.edits) {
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
                if (!terrain_landing && publications > MAX_PROJECTILE_BATCH)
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
            if (!mounted
                && seen
                    .iter()
                    .any(|target: &&Target| target.conflicts_in_transfer(&edit.target)))
                || !seen.insert(&edit.target)
                || edit.before == edit.after
                || (matches!(edit.target, Target::PassengerDismount(_))
                    && (self.edits.len() != 1 || !passenger::valid_edit(edit)))
                || (edit.target.cell_position().is_some()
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
        if !mounted && self.edits.len() - publications > MAX_SOURCE_PARTICIPANTS {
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
        if !(1..=MAX_MOUNTED_PARTICIPANTS.max(MAX_PARTICIPANTS)).contains(&count) {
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
                // The terrain may have reached disk before its native tick. On
                // the committed fluid path, re-seed that deduplicated tick before
                // retirement even when the block image already matches.
                if matches!(
                    edit.target,
                    Target::FluidCell { .. } | Target::BucketCell { .. }
                ) {
                    pending.push(edit);
                }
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
        storage.finish()
    }
}
