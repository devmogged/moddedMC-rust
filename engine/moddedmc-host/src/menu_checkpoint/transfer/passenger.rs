use std::{path::Path, sync::atomic::Ordering};

use pumpkin_core::{server::Server, world::World};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector2::Vector2, vector3::Vector3};
use pumpkin_world::{SavedEntityUuidLocation, chunk::io::Dirtiable};
use tokio::sync::MutexGuard;
use uuid::Uuid;

use super::{
    Edit, ReplayError, Storage, Target,
    block::{wait, world_for},
    valid_dimension,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DismountTarget {
    pub layout: DismountLayout,
    pub dimension: String,
    pub source: [i32; 2],
    pub destination: [i32; 2],
    pub vehicle: Uuid,
    pub passenger: Uuid,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DismountLayout {
    Legacy,
    Saved { prior: Option<[i32; 2]> },
}

impl DismountTarget {
    pub const fn ids(&self) -> [Uuid; 2] {
        [self.vehicle, self.passenger]
    }

    const fn prior(&self) -> Option<[i32; 2]> {
        match self.layout {
            DismountLayout::Legacy => None,
            DismountLayout::Saved { prior } => prior,
        }
    }

    /// Flush old owners before publishing the new one. A shared chunk is one write.
    fn chunks(&self) -> impl Iterator<Item = [i32; 2]> {
        let (source, destination) = (self.source, self.destination);
        (source != destination)
            .then_some(source)
            .into_iter()
            .chain(
                self.prior()
                    .filter(move |&prior| prior != source && prior != destination),
            )
            .chain(std::iter::once(destination))
    }

    fn allows(&self, id: Uuid, pos: [i32; 2]) -> bool {
        pos == self.source
            || id == self.passenger && (pos == self.destination || Some(pos) == self.prior())
    }

    pub(super) fn encode(&self) -> Option<NbtCompound> {
        if !valid_dimension(&self.dimension) || self.vehicle == self.passenger {
            return None;
        }
        let kind = match self.layout {
            DismountLayout::Legacy => "passenger_dismount",
            DismountLayout::Saved { .. } => "passenger_dismount_v2",
        };
        let mut tag = NbtCompound::new();
        tag.put_string("kind", kind.into());
        tag.put_string("dimension", self.dimension.clone());
        tag.put_uuid("vehicle", self.vehicle);
        tag.put_uuid("passenger", self.passenger);
        tag.put(
            "chunks",
            NbtTag::IntArray(
                self.source
                    .into_iter()
                    .chain(self.destination)
                    .chain(self.prior().into_iter().flatten())
                    .collect(),
            ),
        );
        Some(tag)
    }

    pub(super) fn decode(tag: &NbtCompound) -> Option<Self> {
        let kind = tag.get_string("kind")?;
        let (source, destination, layout) = match (kind, tag.get_int_array("chunks")?) {
            ("passenger_dismount", &[sx, sz, dx, dz]) => {
                ([sx, sz], [dx, dz], DismountLayout::Legacy)
            }
            ("passenger_dismount_v2", &[sx, sz, dx, dz]) => {
                ([sx, sz], [dx, dz], DismountLayout::Saved { prior: None })
            }
            ("passenger_dismount_v2", &[sx, sz, dx, dz, px, pz]) => (
                [sx, sz],
                [dx, dz],
                DismountLayout::Saved {
                    prior: Some([px, pz]),
                },
            ),
            _ => return None,
        };
        Some(Self {
            layout,
            dimension: tag.get_string("dimension")?.to_owned(),
            source,
            destination,
            vehicle: tag.get_uuid("vehicle")?,
            passenger: tag.get_uuid("passenger")?,
        })
    }
}

#[derive(Debug, Default, PartialEq)]
struct Image {
    vehicle: Option<NbtCompound>,
    detached: Option<NbtCompound>,
}

impl Image {
    fn encode(&self) -> Vec<u8> {
        let mut tag = NbtCompound::new();
        if let Some(vehicle) = &self.vehicle {
            tag.put_compound("vehicle", vehicle.clone());
        }
        if let Some(detached) = &self.detached {
            tag.put_compound("detached", detached.clone());
        }
        Nbt::from(tag).write_canonical().to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let tag = crate::content::read_nbt(bytes)?;
        let image = Self {
            vehicle: tag.get_compound("vehicle").cloned(),
            detached: tag.get_compound("detached").cloned(),
        };
        (image.encode() == bytes).then_some(image)
    }
}

impl Image {
    fn at(&self, target: &DismountTarget, at: [i32; 2]) -> [Option<&NbtCompound>; 2] {
        [
            self.vehicle.as_ref().filter(|_| at == target.source),
            self.detached
                .as_ref()
                .filter(|record| position(record).is_some_and(|pos| chunk(pos) == at)),
        ]
    }

    fn collect(
        &mut self,
        target: &DismountTarget,
        at: [i32; 2],
        roots: &[NbtCompound],
    ) -> Option<()> {
        for record in roots {
            match (
                occurrences(record, target.vehicle)?,
                occurrences(record, target.passenger)?,
            ) {
                (0, 0) => {}
                (1, 0 | 1) if at == target.source && vehicle_root(target, record) => {
                    if self.vehicle.replace(record.clone()).is_some() {
                        return None;
                    }
                }
                (0, 1) if target.allows(target.passenger, at) && standalone(target, record, at) => {
                    if self.detached.replace(record.clone()).is_some() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }
}

fn vehicle_root(target: &DismountTarget, record: &NbtCompound) -> bool {
    record.get_uuid("UUID") == Some(target.vehicle)
        && record.get_string("id") == Some("minecraft:interaction")
        && position(record).is_some_and(|pos| chunk(pos) == target.source)
}

fn standalone(target: &DismountTarget, record: &NbtCompound, at: [i32; 2]) -> bool {
    record.get_uuid("UUID") == Some(target.passenger)
        && record.get("Passengers").is_none()
        && record.get("moddedmc_seat").is_none()
        && record.get_string("id").is_some_and(|kind| !kind.is_empty())
        && position(record).is_some_and(|pos| chunk(pos) == at)
}

fn occurrences(record: &NbtCompound, id: Uuid) -> Option<usize> {
    let mut pending = vec![record];
    let mut count = 0;
    while let Some(record) = pending.pop() {
        count += usize::from(record.get_uuid("UUID")? == id);
        if let Some(children) = record.get("Passengers") {
            let NbtTag::List(children) = children else {
                return None;
            };
            for child in children {
                pending.push(child.extract_compound()?);
            }
        }
    }
    Some(count)
}

fn position(record: &NbtCompound) -> Option<Vector3<f64>> {
    let [x, y, z] = record.get_list("Pos")? else {
        return None;
    };
    let [x, y, z] = [
        x.extract_double()?,
        y.extract_double()?,
        z.extract_double()?,
    ];
    [x, y, z]
        .iter()
        .all(|&axis| {
            axis.is_finite()
                && axis.floor() >= f64::from(i32::MIN)
                && axis.floor() <= f64::from(i32::MAX)
        })
        .then_some(Vector3::new(x, y, z))
}

const fn chunk(position: Vector3<f64>) -> [i32; 2] {
    let pos = BlockPos::floored_v(position).chunk_position();
    [pos.x, pos.y]
}

fn release(
    target: &DismountTarget,
    vehicle: &NbtCompound,
    position: Vector3<f64>,
) -> Option<Image> {
    if vehicle.get_uuid("UUID")? != target.vehicle
        || vehicle.get_string("id")? != "minecraft:interaction"
        || chunk(self::position(vehicle)?) != target.source
        || chunk(position) != target.destination
        || occurrences(vehicle, target.vehicle)? != 1
        || occurrences(vehicle, target.passenger)? != 1
    {
        return None;
    }
    let mut vehicle = vehicle.clone();
    let mut children = vehicle.get_list("Passengers")?.to_vec();
    let index = children.iter().position(|tag| {
        tag.extract_compound()
            .and_then(|child| child.get_uuid("UUID"))
            == Some(target.passenger)
    })?;
    let mut detached = children.remove(index).extract_compound()?.clone();
    if detached.get_string("id")?.is_empty() || detached.get("Passengers").is_some() {
        return None;
    }
    if children.is_empty() {
        vehicle.child_tags.remove("Passengers");
    } else {
        vehicle.put_list("Passengers", children);
    }
    detached.child_tags.remove("moddedmc_seat");
    detached.put_list(
        "Pos",
        vec![position.x.into(), position.y.into(), position.z.into()],
    );
    Some(Image {
        vehicle: Some(vehicle),
        detached: Some(detached),
    })
}

fn direct_passenger(record: &NbtCompound, id: Uuid) -> Option<&NbtCompound> {
    record
        .get_list("Passengers")?
        .iter()
        .filter_map(NbtTag::extract_compound)
        .find(|record| record.get_uuid("UUID") == Some(id))
}

fn direct_passengers_except(record: &NbtCompound, id: Uuid) -> Option<Vec<&NbtTag>> {
    let Some(children) = record.get("Passengers") else {
        return Some(Vec::new());
    };
    let NbtTag::List(children) = children else {
        return None;
    };
    let mut others = Vec::new();
    for child in children {
        if child.extract_compound()?.get_uuid("UUID")? != id {
            others.push(child);
        }
    }
    Some(others)
}

fn valid_prior(target: &DismountTarget, before: &Image, after: &Image) -> Option<()> {
    let cart = after.vehicle.as_ref()?;
    let horse = after.detached.as_ref()?;
    let kind = horse.get_string("id")?;
    let others = direct_passengers_except(cart, target.passenger)?;
    if let Some(old) = &before.vehicle {
        if !vehicle_root(target, old)
            || occurrences(old, target.vehicle)? != 1
            || direct_passengers_except(old, target.passenger)? != others
        {
            return None;
        }
        match occurrences(old, target.passenger)? {
            0 => {}
            1 if before.detached.is_none() => {
                let rider = direct_passenger(old, target.passenger)?;
                if rider.get_string("id")? != kind
                    || rider.get("Passengers").is_some()
                    || chunk(position(rider)?) != target.source
                {
                    return None;
                }
            }
            _ => return None,
        }
    } else if !others.is_empty() {
        return None;
    }
    if let Some(old) = &before.detached
        && (old.get_string("id")? != kind || !standalone(target, old, chunk(position(old)?)))
    {
        return None;
    }
    Some(())
}

pub(super) fn valid_edit(edit: &Edit) -> bool {
    let Target::PassengerDismount(target) = &edit.target else {
        return false;
    };
    let Some((before, after)) = images(edit) else {
        return false;
    };
    if target.layout == DismountLayout::Legacy {
        return before.detached.is_none()
            && before
                .vehicle
                .as_ref()
                .zip(after.detached.as_ref().and_then(position))
                .and_then(|(cart, pos)| release(target, cart, pos))
                .as_ref()
                == Some(&after);
    }
    let Some((cart, horse)) = after.vehicle.as_ref().zip(after.detached.as_ref()) else {
        return false;
    };
    vehicle_root(target, cart)
        && occurrences(cart, target.vehicle) == Some(1)
        && occurrences(cart, target.passenger) == Some(0)
        && standalone(target, horse, target.destination)
        && before.detached.as_ref().and_then(position).map(chunk) == target.prior()
        && valid_prior(target, &before, &after).is_some()
}

fn images(edit: &Edit) -> Option<(Image, Image)> {
    Some((
        Image::decode(edit.before.as_deref()?)?,
        Image::decode(edit.after.as_deref()?)?,
    ))
}

fn ordered_prefix(
    target: &DismountTarget,
    before: &Image,
    observed: &Image,
    after: &Image,
) -> bool {
    if observed.detached.as_ref().is_some_and(|record| {
        position(record).is_none_or(|pos| !target.chunks().any(|at| at == chunk(pos)))
    }) {
        return false;
    }
    let mut needs_write = false;
    for pos in target.chunks() {
        let (old, current, new) = (
            before.at(target, pos),
            observed.at(target, pos),
            after.at(target, pos),
        );
        if current == old {
            needs_write |= old != new;
        } else if needs_write || current != new {
            return false;
        }
    }
    true
}

pub(super) fn partial_apply(edit: &Edit, observed: Option<&[u8]>) -> bool {
    let Target::PassengerDismount(target) = &edit.target else {
        return false;
    };
    let Some((before, after)) = images(edit) else {
        return false;
    };
    observed
        .and_then(Image::decode)
        .is_some_and(|observed| ordered_prefix(target, &before, &observed, &after))
}

pub struct DismountStorage<'a, 'gate> {
    pub server: &'a Server,
    pub world: &'a World,
    pub gate: &'gate MutexGuard<'a, ()>,
    // The live publisher runs before journal retirement and while both entity fences are held.
    pub publish: Option<&'gate dyn Fn() -> bool>,
}

struct Observed {
    rows: Vec<([i32; 2], Vec<NbtCompound>)>,
    image: Image,
}

impl DismountStorage<'_, '_> {
    fn requires_active(&self, target: &DismountTarget, pos: [i32; 2]) -> bool {
        self.publish.is_some() && (pos == target.source || pos == target.destination)
    }

    fn observe(&self, target: &DismountTarget) -> Result<Observed, ReplayError> {
        let mut image = Image::default();
        let mut rows = Vec::new();
        for pos @ [x, z] in target.chunks() {
            let point = Vector2::new(x, z);
            if self.publish.is_none()
                && self
                    .world
                    .level
                    .get_entity_chunk_sync(&point)
                    .is_some_and(|cached| cached.live.load(Ordering::Acquire))
            {
                return Err(ReplayError::Stale);
            }
            let records = wait(
                self.server,
                self.world.passenger_checkpoint_records(
                    self.gate,
                    point,
                    self.requires_active(target, pos),
                ),
            )
            .map_err(|_| ReplayError::Unavailable)?;
            image
                .collect(target, pos, &records)
                .ok_or(ReplayError::Stale)?;
            rows.push((pos, records));
        }
        Ok(Observed { rows, image })
    }

    pub fn plan(
        &self,
        mut target: DismountTarget,
        mounted: &NbtCompound,
        exit: Vector3<f64>,
        saved: [Option<[i32; 2]>; 2],
        kind: &str,
        mounted_pos: Vector3<f64>,
    ) -> Option<Edit> {
        let rider = direct_passenger(mounted, target.passenger)?;
        if rider.get_string("id")? != kind || position(rider)? != mounted_pos {
            return None;
        }
        let after = release(&target, mounted, exit)?;
        let before = self.observe(&target).ok()?.image;
        let prior = before.detached.as_ref().and_then(position).map(chunk);
        let mounted_before = before
            .vehicle
            .as_ref()
            .and_then(|cart| direct_passenger(cart, target.passenger));
        if [
            before.vehicle.as_ref().map(|_| target.source),
            prior.or(mounted_before.map(|_| target.source)),
        ] != saved
        {
            return None;
        }

        let mut pending = Image::default();
        for pos @ [x, z] in target.chunks() {
            if let Some(cached) = self.world.level.get_entity_chunk_sync(&Vector2::new(x, z))
                && (!cached.live.load(Ordering::Acquire) || cached.is_dirty())
            {
                let records = cached.data.lock().ok()?;
                pending.collect(&target, pos, &records)?;
            }
        }
        // An active cart with other riders may not have a pending snapshot yet.
        if pending.vehicle.is_some() || pending.detached.is_some() {
            if pending.vehicle.is_none() {
                pending.vehicle.clone_from(&after.vehicle);
            }
            valid_prior(&target, &pending, &after)?;
        }
        target.layout = DismountLayout::Saved { prior };
        let edit = Edit {
            target: Target::PassengerDismount(target),
            before: Some(before.encode()),
            after: Some(after.encode()),
        };
        valid_edit(&edit).then_some(edit)
    }
}

impl Storage for DismountStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let Target::PassengerDismount(target) = target else {
            return Err(ReplayError::Unavailable);
        };
        Ok(Some(self.observe(target)?.image.encode()))
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::PassengerDismount(target) = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        let (before, after) = images(edit).ok_or(ReplayError::Stale)?;
        let observed = self.observe(target)?;
        if observed.image == after {
            return Ok(());
        }
        if !ordered_prefix(target, &before, &observed.image, &after) {
            return Err(ReplayError::Stale);
        }
        for (pos @ [x, z], records) in observed.rows {
            let current = observed.image.at(target, pos);
            let desired = after.at(target, pos);
            if current == desired && self.publish.is_none() {
                continue;
            }
            let mut next = records.clone();
            if current != desired {
                next.retain(|record| !current.contains(&Some(record)));
                next.extend(desired.into_iter().flatten().cloned());
            }
            wait(
                self.server,
                self.world.replace_passenger_checkpoint_records(
                    self.gate,
                    Vector2::new(x, z),
                    self.requires_active(target, pos),
                    target.ids(),
                    &records,
                    next,
                ),
            )
            .map_err(|_| ReplayError::Unavailable)?;
            if current != desired {
                if pos == target.source && pos != target.destination {
                    crate::saved_data::crash_at("host_after_passenger_dismount_source");
                } else if Some(pos) == target.prior() && pos != target.destination {
                    crate::saved_data::crash_at("host_after_passenger_dismount_prior");
                }
            }
        }
        if self.publish.is_some_and(|publish| !publish()) {
            return Err(ReplayError::Unavailable);
        }
        Ok(())
    }
}

pub struct DormantDismountStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

impl DormantDismountStorage<'_> {
    fn with_storage<R>(
        &self,
        target: &Target,
        operation: impl FnOnce(&mut DismountStorage<'_, '_>) -> Result<R, ReplayError>,
    ) -> Result<R, ReplayError> {
        let Target::PassengerDismount(target) = target else {
            return Err(ReplayError::Unavailable);
        };
        let world = world_for(self.server, self.root, &target.dimension)?;
        let worlds = self.server.worlds.load_full();
        let peers: Vec<_> = worlds
            .iter()
            .filter(|candidate| candidate.level.level_folder.root_folder == self.root)
            .collect();
        // The region writer can hold a checkpoint gate even before the first tick.
        let gates: Vec<_> = peers
            .iter()
            .map(|peer| wait(self.server, peer.level.lock_entity_checkpoint()))
            .collect();
        let own = peers
            .iter()
            .position(|peer| std::sync::Arc::ptr_eq(peer, &world))
            .ok_or(ReplayError::Unavailable)?;
        for (index, (candidate, gate)) in peers.iter().zip(&gates).enumerate() {
            wait(
                self.server,
                candidate.level.drain_entity_checkpoint_writes(gate),
            )
            .map_err(|_| ReplayError::Unavailable)?;
            for id in target.ids() {
                let (live, _) = candidate
                    .entity_uuid_locations(id)
                    .ok_or(ReplayError::Unavailable)?;
                let saved = match candidate.level.unique_saved_entity_uuid_location(gate, id) {
                    SavedEntityUuidLocation::Unproven => return Err(ReplayError::Unavailable),
                    SavedEntityUuidLocation::Absent => None,
                    SavedEntityUuidLocation::Unique(pos) => Some(pos),
                };
                if !live.is_empty()
                    || saved.is_some_and(|pos| index != own || !target.allows(id, [pos.x, pos.y]))
                {
                    return Err(ReplayError::Stale);
                }
            }
        }
        operation(&mut DismountStorage {
            server: self.server,
            world: &world,
            gate: &gates[own],
            publish: None,
        })
    }
}

impl Storage for DormantDismountStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.with_storage(target, |storage| storage.read(target))
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.with_storage(&edit.target, |storage| storage.apply(edit))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::menu_checkpoint::transfer::Transfer;

    fn record(id: Uuid, kind: &str, pos: [f64; 3]) -> NbtCompound {
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", kind.into());
        record.put_list("Pos", pos.into_iter().map(NbtTag::Double).collect());
        record
    }

    fn fixture(split: bool) -> (DismountTarget, NbtCompound, NbtCompound, Vector3<f64>) {
        let x = if split { 1023.0 } else { 1025.0 };
        let pos = Vector3::new(x, 300.0, 1028.5);
        let target = DismountTarget {
            layout: DismountLayout::Legacy,
            dimension: String::new(),
            source: [64, 64],
            destination: chunk(pos),
            vehicle: Uuid::from_u128(1),
            passenger: Uuid::from_u128(2),
        };
        let mut horse = record(target.passenger, "minecraft:horse", [1024.5, 300.0, 1028.5]);
        let mut equipment = NbtCompound::new();
        let mut saddle = NbtCompound::new();
        saddle.put_string("id", "minecraft:saddle".into());
        saddle.put_int("count", 1);
        equipment.put_compound("saddle", saddle);
        horse.put_compound("equipment", equipment);
        let mut cart = record(
            target.vehicle,
            "minecraft:interaction",
            [1024.5, 300.0, 1028.5],
        );
        let mut mounted = horse.clone();
        mounted.put_int("moddedmc_seat", 1);
        cart.put_list("Passengers", vec![NbtTag::Compound(mounted)]);
        (target, cart, horse, pos)
    }

    #[test]
    fn prior_standalone_requires_exact_uuid_type_position_and_a_leaf() {
        let (mut target, cart, horse, exit) = fixture(true);
        target.layout = DismountLayout::Saved {
            prior: Some(target.source),
        };
        let after = release(&target, &cart, exit).unwrap();
        let mut before = Image::default();
        let pig = record(Uuid::from_u128(3), "minecraft:pig", [1026.0, 300.0, 1028.5]);
        before
            .collect(&target, target.source, &[pig, horse.clone()])
            .unwrap();
        assert!(valid_prior(&target, &before, &after).is_some());
        assert_eq!(
            after.detached.as_ref().unwrap().get_compound("equipment"),
            horse.get_compound("equipment")
        );
        assert!(
            before
                .collect(&target, target.source, std::slice::from_ref(&horse))
                .is_none()
        );
        let mut wrong_kind = horse.clone();
        wrong_kind.put_string("id", "minecraft:pig".to_owned());
        before.detached = Some(wrong_kind);
        assert!(valid_prior(&target, &before, &after).is_none());
        let mut nested = horse.clone();
        nested.put_list(
            "Passengers",
            vec![NbtTag::Compound(record(
                Uuid::from_u128(4),
                "minecraft:pig",
                [1026.0, 300.0, 1028.5],
            ))],
        );
        assert!(
            Image::default()
                .collect(&target, target.source, &[nested])
                .is_none()
        );
        assert!(
            Image::default()
                .collect(&target, target.destination, &[horse])
                .is_none()
        );
    }

    struct Disk {
        image: Image,
        writes: usize,
    }

    impl Storage for Disk {
        fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            Ok(Some(self.image.encode()))
        }

        fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
            self.writes += 1;
            self.image = images(edit).unwrap().1;
            Ok(())
        }
    }

    #[test]
    fn replay_accepts_only_the_source_first_cross_chunk_prefix() {
        for split in [false, true] {
            let (target, cart, _, pos) = fixture(split);
            let after = release(&target, &cart, pos).unwrap();
            let edit = Edit {
                target: Target::PassengerDismount(target.clone()),
                before: Some(
                    Image {
                        vehicle: Some(cart),
                        detached: None,
                    }
                    .encode(),
                ),
                after: Some(after.encode()),
            };
            let transfer = Transfer {
                id: Uuid::from_u128(4),
                edits: vec![edit.clone()],
            };
            let encoded = transfer.encode().unwrap();
            assert_eq!(
                Transfer::decode(transfer.id, &encoded),
                Some(transfer.clone())
            );
            assert!(edit.target.overlaps(&Target::Entity(target.vehicle)));
            assert!(edit.target.overlaps(&Target::Publication(target.passenger)));
            let (before, after) = images(&edit).unwrap();
            let mut disk = Disk {
                image: Image {
                    vehicle: before.vehicle.clone(),
                    detached: after.detached.clone(),
                },
                writes: 0,
            };
            assert_eq!(transfer.replay(&mut disk), Err(ReplayError::Stale));
            assert_eq!(disk.writes, 0);

            disk.image = Image {
                vehicle: after.vehicle,
                detached: None,
            };
            if !split {
                assert_eq!(transfer.replay(&mut disk), Err(ReplayError::Stale));
                disk.image = before;
            }
            assert_eq!(transfer.replay(&mut disk), Ok(()));
            assert_eq!(transfer.replay(&mut disk), Ok(()));
            assert_eq!(disk.writes, 1);
        }
    }
    #[test]
    fn saved_dismount_prefixes_include_coalesced_chunks_and_reject_wrong_order() {
        for (split, prior) in [
            (true, [62, 64]),
            (true, [64, 64]),
            (true, [63, 64]),
            (false, [62, 64]),
        ] {
            let (mut target, mounted, mut horse, exit) = fixture(split);
            target.layout = DismountLayout::Saved { prior: Some(prior) };
            horse.put_list(
                "Pos",
                vec![
                    (f64::from(prior[0]) * 16.0 + 0.5).into(),
                    300.0.into(),
                    1028.5.into(),
                ],
            );
            let after = release(&target, &mounted, exit).unwrap();
            let mut cart = after.vehicle.clone().unwrap();
            cart.put_int("Age", 17);
            let before = Image {
                vehicle: Some(cart),
                detached: Some(horse.clone()),
            };
            let transfer = Transfer {
                id: Uuid::from_u128(5),
                edits: vec![Edit {
                    target: Target::PassengerDismount(target.clone()),
                    before: Some(before.encode()),
                    after: Some(after.encode()),
                }],
            };
            let encoded = transfer.encode().unwrap();
            assert_eq!(
                Transfer::decode(transfer.id, &encoded),
                Some(transfer.clone())
            );
            let mut disk = Disk {
                image: Image {
                    vehicle: before.vehicle.clone(),
                    detached: after.detached.clone(),
                },
                writes: 0,
            };
            assert_eq!(transfer.replay(&mut disk), Err(ReplayError::Stale));
            let chunks: Vec<_> = target.chunks().collect();
            for applied in 0..chunks.len() {
                disk.image = Image {
                    vehicle: if chunks[..applied].contains(&target.source) {
                        after.vehicle.clone()
                    } else {
                        before.vehicle.clone()
                    },
                    detached: (!chunks[..applied].contains(&prior)).then(|| horse.clone()),
                };
                assert_eq!(transfer.replay(&mut disk), Ok(()));
                assert_eq!(transfer.replay(&mut disk), Ok(()));
                assert_eq!(disk.writes, applied + 1);
            }
        }
    }
}
