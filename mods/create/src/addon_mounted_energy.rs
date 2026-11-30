//! Complete mounted FE multiblocks. Native Create owns the captured NBT.
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, PoisonError},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_mounted_energy::*},
};

use crate::contraption::{Blocks, StructureTransform};
type Tag = HashMap<String, Value>;
type Placements = HashMap<Pos, (u32, Vec<u8>)>;
type PlacementPlan = Vec<(Pos, String, Tag, bool, bool)>;
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare_storage,
};
static STORAGE: Mutex<Option<HashMap<String, StorageSpec>>> = Mutex::new(None);

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: process-lifetime table of the advertised layout.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn capacity(spec: StorageSpec, width: u8, height: u8) -> Option<i32> {
    if !(1..=spec.max_width).contains(&width) || !(1..=spec.max_height).contains(&height) {
        return None;
    }
    spec.capacity_per_block
        .checked_mul(i32::from(width).pow(2))?
        .checked_mul(i32::from(height))
        .filter(|&n| n > 0)
}

unsafe extern "C" fn declare_storage(id: abi::Str, spec: StorageSpec) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if id.len > 256
            || spec.max_width > 8
            || spec.max_height > 32
            || capacity(spec, spec.max_width, spec.max_height).is_none()
        {
            return false;
        }
        // SAFETY: the registration callback lends this string.
        let id = unsafe { id.str() };
        if !id.contains(':') || id.contains('[') {
            return false;
        }
        match STORAGE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .entry(id.into())
        {
            Entry::Vacant(e) => {
                e.insert(spec);
                true
            }
            Entry::Occupied(e) => *e.get() == spec,
        }
    }))
    .unwrap_or(false)
}

fn spec(id: &str) -> Option<StorageSpec> {
    STORAGE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(id)
        .copied()
}

pub(crate) fn registered(id: &str) -> bool {
    spec(id).is_some()
}

fn xyz(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn pos([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

fn owner(tag: &Tag, here: Pos) -> Option<Pos> {
    match tag.get("Controller") {
        None => Some(here),
        Some(Value::IntArray(a)) => Some(pos(a.as_ref().try_into().ok()?)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Group {
    width: u8,
    height: u8,
    energy: i32,
    capacity: i32,
}

impl Group {
    fn read(tag: &Tag, spec: StorageSpec) -> Option<Self> {
        if tag.contains_key("Controller") {
            return None;
        }
        let number = |key: &str, default| match tag.get(key) {
            None => Some(default),
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        };
        let width = u8::try_from(number("Size", 1)?).ok()?;
        let height = u8::try_from(number("Height", 1)?).ok()?;
        let capacity = capacity(spec, width, height)?;
        if number("EnergyCapacity", capacity)? != capacity {
            return None;
        }
        let energy = match tag.get("EnergyContent") {
            None if width == 1 && height == 1 => 0,
            Some(Value::Compound(energy)) => match energy.get("energy") {
                Some(Value::Int(n)) => *n,
                _ => return None,
            },
            _ => return None,
        };
        (0..=capacity).contains(&energy).then_some(Self {
            width,
            height,
            energy,
            capacity,
        })
    }
    fn write(self, tag: &mut Tag) {
        tag.remove("Controller");
        tag.remove("Uninitialized");
        tag.insert("Size".into(), Value::Int(i32::from(self.width)));
        tag.insert("Height".into(), Value::Int(i32::from(self.height)));
        tag.insert("EnergyCapacity".into(), Value::Int(self.capacity));
        let mut content = match tag.remove("EnergyContent") {
            Some(Value::Compound(data)) => data,
            _ => Tag::new(),
        };
        content.insert("energy".into(), Value::Int(self.energy));
        tag.insert("EnergyContent".into(), Value::Compound(content));
    }
    fn parts(self, root: Pos) -> impl Iterator<Item = Pos> {
        let w = i32::from(self.width);
        (0..i32::from(self.height)).flat_map(move |y| {
            (0..w).flat_map(move |x| (0..w).map(move |z| crate::offset(root, [x, y, z])))
        })
    }
}

fn read_tag(world: World<'_>, p: Pos, id: &str) -> Option<Tag> {
    let snap = world.entity_snapshot(p)?;
    if crate::CONTENT
        .get()?
        .describe_state(snap.state)?
        .split('[')
        .next()?
        != id
    {
        return None;
    }
    fastnbt::from_bytes(&snap.nbt).ok()
}

pub(crate) fn attachments(world: World<'_>, p: Pos, id: &str) -> Option<Vec<Pos>> {
    let root = owner(&read_tag(world, p, id)?, p)?;
    let group = Group::read(&read_tag(world, root, id)?, spec(id)?)?;
    let parts: Vec<_> = group.parts(root).collect();
    if !parts.contains(&p) {
        return None;
    }
    for &part in &parts {
        if owner(&read_tag(world, part, id)?, part)? != root {
            return None;
        }
    }
    Some(parts)
}

pub(crate) fn capture(world: World<'_>, p: Pos, anchor: Pos, id: &str) -> Option<Tag> {
    let mut tag = read_tag(world, p, id)?;
    for field in ["x", "y", "z", "LastKnownPos"] {
        tag.remove(field);
    }
    if !tag.contains_key("Controller") {
        Group::read(&tag, spec(id)?)?.write(&mut tag);
    }
    shift_controller(&mut tag, [-anchor.x, -anchor.y, -anchor.z]);
    Some(tag)
}

pub(crate) fn shift_controller(tag: &mut Tag, step: [i32; 3]) {
    crate::fluids::mounted_tank::shift_controller(tag, step);
}

struct Mounted<'a> {
    entries: HashMap<Pos, (&'a str, &'a Tag)>,
    groups: Vec<(Pos, &'a str, StorageSpec, Group)>,
}
impl<'a> Mounted<'a> {
    fn read(blocks: &'a Blocks) -> Option<Self> {
        let mut entries = HashMap::new();
        let mut groups = Vec::new();
        for block in &blocks.block_list {
            let id = blocks.palette.get(block.palette_index())?.name.as_str();
            let Some(spec) = spec(id) else {
                continue;
            };
            let here = pos(block.local_pos());
            let tag = block.nbt.as_ref()?;
            if entries.insert(here, (id, tag)).is_some() {
                return None;
            }
            if !tag.contains_key("Controller") {
                groups.push((here, id, spec, Group::read(tag, spec)?));
            }
        }
        let mut visited = HashSet::new();
        for &(root, id, _, group) in &groups {
            for part in group.parts(root) {
                let &(kind, tag) = entries.get(&part)?;
                if kind != id || owner(tag, part)? != root || !visited.insert(part) {
                    return None;
                }
                if part != root && tag.contains_key("EnergyContent") {
                    return None;
                }
            }
        }
        if visited.len() != entries.len() {
            return None;
        }
        Some(Self { entries, groups })
    }
}

pub(crate) fn validate(blocks: &Blocks) -> Option<()> {
    Mounted::read(blocks).map(|_| ())
}

fn member(tag: &mut Tag, root: Pos) {
    for key in [
        "Size",
        "Height",
        "EnergyCapacity",
        "EnergyContent",
        "Uninitialized",
    ] {
        tag.remove(key);
    }
    tag.insert(
        "Controller".into(),
        Value::IntArray(IntArray::new(xyz(root).to_vec())),
    );
}

fn placed_tag(mut tag: Tag, p: Pos, root: Pos, group: Group) -> Tag {
    if p == root {
        group.write(&mut tag);
    } else {
        member(&mut tag, root);
    }
    tag.insert(
        "LastKnownPos".into(),
        Value::IntArray(IntArray::new(xyz(p).to_vec())),
    );
    tag
}

fn plan(
    blocks: &Blocks,
    transform: StructureTransform,
    tilted: bool,
    excluded: Option<Pos>,
) -> Option<PlacementPlan> {
    let Mounted { entries, groups } = Mounted::read(blocks)?;
    let mut result = Vec::new();
    for (root, id, spec, group) in groups {
        let parts: Vec<_> = group
            .parts(root)
            .map(|p| (p, transform.apply(xyz(p))))
            .collect();
        if parts.iter().any(|&(_, p)| Some(p) == excluded) {
            return None;
        }
        if tilted {
            // Sideways assembly is restored as upright single stores. Preserve
            // the exact total rather than duplicating a multiblock controller.
            let mut remaining = group.energy;
            for (local, target) in parts {
                let energy = remaining.min(spec.capacity_per_block);
                remaining -= energy;
                let single = Group {
                    width: 1,
                    height: 1,
                    energy,
                    capacity: spec.capacity_per_block,
                };
                result.push((
                    target,
                    id.into(),
                    placed_tag(entries[&local].1.clone(), target, target, single),
                    true,
                    true,
                ));
            }
        } else {
            let mut corner = transform.apply(xyz(root));
            for &(_, target) in &parts {
                corner.x = corner.x.min(target.x);
                corner.y = corner.y.min(target.y);
                corner.z = corner.z.min(target.z);
            }
            for (local, target) in parts {
                let tag = if target == corner {
                    entries[&root].1.clone()
                } else {
                    entries[&local].1.clone()
                };
                let tag = placed_tag(tag, target, corner, group);
                result.push((
                    target,
                    id.into(),
                    tag,
                    target.y == corner.y,
                    target.y == corner.y + i32::from(group.height) - 1,
                ));
            }
        }
    }
    Some(result)
}

pub(crate) fn placements(
    blocks: &Blocks,
    transform: StructureTransform,
    tilted: bool,
    excluded: Option<Pos>,
) -> Option<Placements> {
    let mut placements = HashMap::new();
    for (p, id, tag, bottom, top) in plan(blocks, transform, tilted, excluded)? {
        let state = crate::CONTENT
            .get()?
            .state(&format!("{id}[bottom={bottom},top={top}]"))?;
        if placements
            .insert(p, (state, fastnbt::to_bytes(&tag).ok()?))
            .is_some()
        {
            return None;
        }
    }
    Some(placements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contraption::PaletteEntry;

    const ID: &str = "test:mounted_energy";
    const SPEC: StorageSpec = StorageSpec {
        capacity_per_block: 2_000_000,
        max_width: 3,
        max_height: 5,
    };
    fn fixture() -> Blocks {
        assert!(unsafe { declare_storage(abi::Str::from(ID), SPEC) });
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let root = pos([0, 0, 0]);
        let group = Group {
            width: 2,
            height: 1,
            energy: 7_500_000,
            capacity: 8_000_000,
        };
        for p in group.parts(root) {
            let tag = placed_tag(Tag::new(), p, root, group);
            blocks.push(p, PaletteEntry::parse(ID), &mut palette).nbt = Some(tag);
        }
        blocks
    }

    #[test]
    fn complete_groups_preserve_capacity_energy_and_reanchor_on_yaw() {
        let blocks = fixture();
        assert!(validate(&blocks).is_some());
        let transform = StructureTransform {
            anchor: pos([10, 20, 30]),
            axis: 1,
            angle: 90.,
        };
        let plans = plan(&blocks, transform, false, None).unwrap();
        let root = plans
            .iter()
            .find(|(_, _, tag, _, _)| !tag.contains_key("Controller"))
            .unwrap();
        assert_eq!(Group::read(&root.2, SPEC).unwrap().energy, 7_500_000);
        assert_eq!(Group::read(&root.2, SPEC).unwrap().capacity, 8_000_000);
        for (p, _, tag, _, _) in &plans {
            assert_eq!(owner(tag, *p), Some(root.0));
        }
        let mut joined = Blocks::default();
        joined.append_at(pos([0, 0, 0]), pos([4, 0, 3]), &blocks);
        assert!(validate(&joined).is_some());
        let mut incomplete = blocks.clone();
        incomplete.block_list.pop();
        assert!(validate(&incomplete).is_none());
        assert!(plan(&blocks, transform, false, Some(root.0)).is_none());
    }

    #[test]
    fn sideways_restoration_splits_without_duplicating_energy() {
        let blocks = fixture();
        let transform = StructureTransform {
            anchor: pos([10, 20, 30]),
            axis: 0,
            angle: 90.,
        };
        let plans = plan(&blocks, transform, true, None).unwrap();
        let groups: Vec<_> = plans
            .iter()
            .map(|(_, _, tag, bottom, top)| {
                assert!(*bottom && *top);
                Group::read(tag, SPEC).unwrap()
            })
            .collect();
        assert_eq!(groups.len(), 4);
        assert_eq!(groups.iter().map(|g| g.energy).sum::<i32>(), 7_500_000);
        assert_eq!(groups.iter().map(|g| g.capacity).sum::<i32>(), 8_000_000);
    }
}
