//! One direct mounted living mob can be journaled against its physical vehicle root.
//! The current engine checkpoint only accepts a single leaf passenger's data edit.
//! Only the hand bound to the current interaction may select this path.
use super::{Entity, EntityBase, NbtCompound, NbtTag, World};
use std::sync::Arc;

const NODE_LIMIT: usize = 65;

struct Link {
    object: Arc<dyn EntityBase>,
    pos: [f64; 3],
    seat: Option<usize>,
    child_index: Option<usize>,
}

/// The exact passenger and vehicle chain observed at interaction admission.
/// The final entry is the unmounted durable root.
pub(super) struct Witness {
    path: Vec<Link>,
    pub(super) kind: &'static str,
}

fn position(entity: &Entity) -> [f64; 3] {
    let p = entity.pos.load();
    [p.x, p.y, p.z]
}

impl Witness {
    pub(super) fn capture(world: &World, target: &dyn EntityBase) -> Option<Self> {
        let entity = target.get_entity();
        let kind = crate::mobs::selector_kind(entity)?;
        let mut object = world.get_entity_by_id(entity.entity_id)?;
        if !std::ptr::eq(object.get_entity(), entity) || !target.get_living_entity()?.is_alive() {
            return None;
        }
        let mut path: Vec<Link> = Vec::new();
        loop {
            let base = object.get_entity();
            let pos = position(base);
            if path.len() >= NODE_LIMIT
                || !pos.iter().all(|v| v.is_finite())
                || base.is_removed()
                || object.get_player().is_some()
                || !std::ptr::eq(world, base.world.load().as_ref())
                || path
                    .iter()
                    .any(|link| link.object.get_entity().entity_uuid == base.entity_uuid)
            {
                return None;
            }
            let next = base.get_vehicle();
            let (seat, child_index) = if let Some(parent) = &next {
                let vehicle = parent.get_entity();
                let index = crate::lock(vehicle.passengers())
                    .iter()
                    .position(|p| Arc::ptr_eq(p, &object))?;
                (vehicle.passenger_seat(base.entity_id), Some(index))
            } else {
                // A flag without its corresponding object is not a standing entity.
                if base.has_vehicle() {
                    return None;
                }
                (None, None)
            };
            path.push(Link {
                object,
                pos,
                seat,
                child_index,
            });
            let Some(parent) = next else {
                break;
            };
            object = parent;
        }
        direct_leaf(&path).then_some(Self { path, kind })
    }

    pub(super) fn root(&self) -> &Entity {
        self.path[self.path.len() - 1].object.get_entity()
    }

    /// Called with the root and every serialized descendant exclusively fenced.
    pub(super) fn unchanged(&self, world: &World) -> bool {
        let target = self.path[0].object.as_ref();
        Self::capture(world, target).is_some_and(|now| {
            now.kind == self.kind
                && self.path.len() == now.path.len()
                && self.path.iter().zip(now.path).all(|(before, after)| {
                    Arc::ptr_eq(&before.object, &after.object)
                        && before.pos.map(f64::to_bits) == after.pos.map(f64::to_bits)
                        && before.seat == after.seat
                        && before.child_index == after.child_index
                })
        })
    }

    /// Verify every direct edge and positional record under the same fences.
    /// A player is serialized separately, not under this root: it must not be
    /// silently omitted from a tree claimed to be complete.
    pub(super) fn leaf_path(&self, world: &World, record: &NbtCompound) -> Option<Vec<usize>> {
        // The pinned engine admits a payload change only to one direct leaf passenger.
        // Refuse unsupported saved shapes before preparing any journal decision.
        supported_record_leaf(record)?;
        let mut seen = Vec::new();
        let mut found = None;
        let root = self.path.last()?.object.as_ref();
        verify_node(
            world,
            root,
            None,
            record,
            &mut Vec::new(),
            &mut seen,
            self.path.first()?.object.get_entity(),
            &mut found,
        )?;
        found.filter(|path| path.as_slice() == [0])
    }
}

fn direct_leaf(path: &[Link]) -> bool {
    let [rider, root] = path else {
        return false;
    };
    {
        let children = crate::lock(root.object.get_entity().passengers());
        if !matches!(children.as_slice(), [child] if Arc::ptr_eq(child, &rider.object)) {
            return false;
        }
    }
    crate::lock(rider.object.get_entity().passengers()).is_empty()
}

// Match the actual live and dormant engine checkpoint contract, not just the
// host encoder. An unsupported shape must not reach a durable commit.
fn supported_record_leaf(record: &NbtCompound) -> Option<&NbtCompound> {
    let [NbtTag::Compound(leaf)] = record.get_list("Passengers")? else {
        return None;
    };
    match leaf.get("Passengers") {
        None => Some(leaf),
        Some(NbtTag::List(children)) if children.is_empty() => Some(leaf),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_node(
    world: &World,
    node: &dyn EntityBase,
    parent: Option<&Entity>,
    record: &NbtCompound,
    path: &mut Vec<usize>,
    seen: &mut Vec<uuid::Uuid>,
    subject: &Entity,
    found: &mut Option<Vec<usize>>,
) -> Option<()> {
    let base = node.get_entity();
    let id = base.entity_uuid;
    if seen.len() >= NODE_LIMIT
        || seen.contains(&id)
        || base.is_removed()
        || node.get_player().is_some()
        || !std::ptr::eq(world, base.world.load().as_ref())
        || !std::ptr::eq(world.get_entity_by_id(base.entity_id)?.get_entity(), base)
    {
        return None;
    }
    seen.push(id);
    let own = position(base);
    let (expected, seat) = if let Some(parent) = parent {
        if !std::ptr::eq(base.get_vehicle()?.get_entity(), parent) {
            return None;
        }
        let p = position(parent);
        ([p[0], own[1], p[2]], parent.passenger_seat(base.entity_id))
    } else {
        if base.has_vehicle() || base.get_vehicle().is_some() {
            return None;
        }
        (own, None)
    };
    matches_saved_node(record, id, base.entity_type.resource_name, expected, seat)?;
    if std::ptr::eq(base, subject) {
        *found = Some(path.clone());
    }
    let children = crate::lock(base.passengers()).clone();
    let saved = match record.get("Passengers") {
        None => &[][..],
        Some(NbtTag::List(list)) => list.as_slice(),
        _ => return None,
    };
    if children.len() != saved.len() || children.len() > NODE_LIMIT - seen.len() {
        return None;
    }
    let mut seats = Vec::new();
    for (index, (child, entry)) in children.iter().zip(saved).enumerate() {
        if let Some(seat) = base.passenger_seat(child.get_entity().entity_id) {
            if seats.contains(&seat) {
                return None;
            }
            seats.push(seat);
        }
        path.push(index);
        verify_node(
            world,
            child.as_ref(),
            Some(base),
            entry.extract_compound()?,
            path,
            seen,
            subject,
            found,
        )?;
        path.pop();
    }
    Some(())
}

fn matches_saved_node(
    record: &NbtCompound,
    id: uuid::Uuid,
    kind: &str,
    expected: [f64; 3],
    seat: Option<usize>,
) -> Option<()> {
    if record.get_uuid("UUID") != Some(id)
        || record.get_string("id")?.strip_prefix("minecraft:") != Some(kind)
    {
        return None;
    }
    let saved_pos = record.get_list("Pos")?;
    if saved_pos.len() != 3
        || !saved_pos.iter().zip(expected).all(|(tag, x)| {
            x.is_finite() && matches!(tag, NbtTag::Double(v) if v.to_bits() == x.to_bits())
        })
    {
        return None;
    }
    match (record.get("moddedmc_seat"), seat) {
        (None, None) => Some(()),
        (Some(NbtTag::Int(saved)), Some(actual))
            if usize::try_from(*saved).ok() == Some(actual) =>
        {
            Some(())
        }
        _ => None,
    }
}

/// Clone the single durable root and change just the verified mounted mob's data.
pub(super) fn edit_record(
    record: &NbtCompound,
    path: &[usize],
    subject: uuid::Uuid,
    current: &NbtCompound,
    replacement: &NbtCompound,
) -> Option<NbtCompound> {
    if path != [0] {
        return None;
    }
    let saved_leaf = supported_record_leaf(record)?;
    if saved_leaf.get_uuid("UUID") != Some(subject)
        || saved_leaf.get_compound("data") != Some(current)
    {
        return None;
    }
    let mut after = record.clone();
    let NbtTag::List(children) = after.child_tags.get_mut("Passengers")? else {
        return None;
    };
    let [NbtTag::Compound(leaf)] = children.as_mut_slice() else {
        return None;
    };
    leaf.put_compound("data", replacement.clone());
    Some(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn payload(marker: &str) -> NbtCompound {
        let mut data = NbtCompound::new();
        data.put_string("marker", marker.to_owned());
        data
    }

    fn leaf(id: u128, marker: &str) -> NbtCompound {
        let mut node = NbtCompound::new();
        node.put_uuid("UUID", Uuid::from_u128(id));
        node.put_compound("data", payload(marker));
        node
    }

    #[test]
    fn only_exact_registered_carrier_location_and_saved_seat_match() {
        let id = Uuid::from_u128(127);
        let mut record = leaf(127, "registered");
        record.put_string("id", "minecraft:iron_golem".to_owned());
        let position = [14.25, 1.0, -6.5];
        record.put_list("Pos", position.into_iter().map(NbtTag::Double).collect());
        record.put_int("moddedmc_seat", 2);
        let matches =
            |r: &NbtCompound, i, k, x, seat| matches_saved_node(r, i, k, x, seat).is_some();
        assert!(matches(&record, id, "iron_golem", position, Some(2)));
        assert!(!matches(
            &record,
            Uuid::from_u128(128),
            "iron_golem",
            position,
            Some(2)
        ));
        assert!(!matches(&record, id, "cow", position, Some(2)));
        assert!(!matches(
            &record,
            id,
            "iron_golem",
            [14.5, 1.0, -6.5],
            Some(2)
        ));
        assert!(!matches(&record, id, "iron_golem", position, Some(1)));
        assert!(!matches(&record, id, "iron_golem", position, None));
        record.child_tags.remove("moddedmc_seat");
        assert!(matches(&record, id, "iron_golem", position, None));
        record.put_list("Pos", vec![NbtTag::Double(f64::NAN); 3]);
        assert!(!matches(&record, id, "iron_golem", [f64::NAN; 3], None));
    }

    #[test]
    fn edit_only_the_single_direct_leaf_and_preserve_its_seat() {
        let record = |state| {
            let mut target = leaf(3, state);
            target.put_int("moddedmc_seat", 2);
            let mut root = leaf(1, "root");
            root.put_list("Passengers", vec![NbtTag::Compound(target)]);
            root
        };
        let before = record("original");
        let current = payload("original");
        let next = payload("changed");
        let subject = Uuid::from_u128(3);
        assert_eq!(
            edit_record(&before, &[0], subject, &current, &next),
            Some(record("changed"))
        );
        assert_eq!(before, record("original"));
        for path in [&[][..], &[1][..], &[0, 0][..], &[0, 1][..]] {
            assert!(edit_record(&before, path, subject, &current, &next).is_none());
        }
        assert!(edit_record(&before, &[0], Uuid::from_u128(4), &current, &next).is_none());
        assert!(edit_record(&before, &[0], subject, &next, &current).is_none());
    }

    #[test]
    fn reject_nested_or_sibling_payload_edits_before_encoding() {
        let current = payload("original");
        let next = payload("changed");
        let subject = Uuid::from_u128(3);
        let target = leaf(3, "original");
        let mut root = leaf(1, "root");
        root.put_list(
            "Passengers",
            vec![
                NbtTag::Compound(target.clone()),
                NbtTag::Compound(leaf(4, "sibling")),
            ],
        );
        assert!(edit_record(&root, &[0], subject, &current, &next).is_none());

        let mut nested = target;
        nested.put_list("Passengers", vec![NbtTag::Compound(leaf(5, "child"))]);
        root.put_list("Passengers", vec![NbtTag::Compound(nested.clone())]);
        assert!(edit_record(&root, &[0], subject, &current, &next).is_none());
        assert!(edit_record(
            &root,
            &[0, 0],
            Uuid::from_u128(5),
            &payload("child"),
            &next
        )
        .is_none());

        // An explicit empty child list is the same admissible leaf shape.
        nested.put_list("Passengers", Vec::new());
        root.put_list("Passengers", vec![NbtTag::Compound(nested)]);
        assert!(edit_record(&root, &[0], subject, &current, &next).is_some());
    }
}
