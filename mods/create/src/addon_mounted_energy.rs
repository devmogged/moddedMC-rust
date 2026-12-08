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
    services::{
        self,
        create_mounted_energy::*,
        stationary_energy::{SinkCallback, StoreQuote, checked_amount},
    },
};

use crate::{
    collider::Frame,
    contraption::{Blocks, PaletteEntry, StructureTransform},
};
type Tag = HashMap<String, Value>;
type Placements = HashMap<Pos, (u32, Vec<u8>)>;
type PlacementPlan = Vec<(Pos, String, Tag, bool, bool)>;
static TABLE: IdentifiedTable = IdentifiedTable {
    base: Table {
        size: size_of::<IdentifiedTable>(),
        declare_storage,
        declare_interface,
        transfer,
    },
    quote,
    extract_to,
};
static STORAGE: Mutex<Option<HashMap<String, StorageSpec>>> = Mutex::new(None);
static INTERFACES: Mutex<Option<HashSet<String>>> = Mutex::new(None);

unsafe extern "C" fn declare_interface(id: abi::Str) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if id.len > 256 {
            return false;
        }
        // SAFETY: registration supplies the string for the duration of this call.
        let id = unsafe { id.str() };
        if !id.contains(':') || id.contains('[') {
            return false;
        }
        INTERFACES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashSet::new)
            .insert(id.into())
    }))
    .unwrap_or(false)
}

pub(crate) fn interface(id: &str) -> bool {
    INTERFACES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|ids| ids.contains(id))
}

#[derive(Clone, Debug)]
pub(crate) struct Dock {
    target: Pos,
    incarnation: u64,
    state: u32,
    timer: u8,
    tick: i64,
    native: bool,
    distance: f64,
}

impl Dock {
    pub(crate) fn native_target(&self, world: World<'_>, now: i64) -> Option<(Pos, f64)> {
        (self.native
            && (4..=TIMEOUT + 4).contains(&self.timer)
            && (0..=1).contains(&(now - self.tick))
            && !world.has_neighbor_signal(self.target)
            && world.entity_snapshot(self.target).is_some_and(|snapshot| {
                snapshot.incarnation == self.incarnation
                    && crate::portable_interface::same_port(snapshot.state, self.state)
            }))
        .then_some((self.target, self.distance * 0.5))
    }

    pub(crate) fn fluid_port(&self) -> Option<crate::portable_interface::FluidPort> {
        crate::portable_interface::fluid_port(self.state)
    }

    pub(crate) fn keep_native_alive(&mut self, port: Pos) {
        if self.target == port && self.native && self.timer >= 4 {
            self.timer = TIMEOUT + 4;
        }
    }
}

const DIRECTIONS: [[f64; 3]; 6] = [
    [0., -1., 0.],
    [0., 1., 0.],
    [0., 0., -1.],
    [0., 0., 1.],
    [-1., 0., 0.],
    [1., 0., 0.],
];
const TIMEOUT: u8 = 60;
const MAX_CARRIAGE_DOCK_SPEED_SQUARED: f64 = 0.25 * 0.25;
fn point(frame: Frame, local: [i32; 3], direction: [f64; 3]) -> [f64; 3] {
    frame.to_world(std::array::from_fn(|i| {
        f64::from(local[i]) + 0.5 + 1.85 * direction[i]
    }))
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}
fn nearest(v: [f64; 3]) -> Option<usize> {
    DIRECTIONS.iter().position(|&d| distance2(d, v) <= 0.25)
}

fn dock_target(
    world: World<'_>,
    entry: &PaletteEntry,
    local: [i32; 3],
    frame: Frame,
) -> Option<(Pos, u64, u32, f64)> {
    let facing = entry.facing()? as usize;
    let center = frame.to_world(local.map(|n| f64::from(n) + 0.5));
    let active = point(frame, local, DIRECTIONS[facing]);
    let vector = std::array::from_fn(|i| (active[i] - center[i]) / 1.85);
    let face = nearest(vector)?;
    let base = pos(active.map(|n| n.floor() as i32));
    for offset in [0, 1] {
        let candidate = crate::offset(base, DIRECTIONS[face].map(|n| n as i32 * offset));
        let Some(snap) = world.entity_snapshot(candidate) else {
            continue;
        };
        let Some(state) = crate::CONTENT.get()?.describe_state(snap.state) else {
            continue;
        };
        let other = PaletteEntry::parse(&state);
        if other.name == entry.name
            && other.facing() == Some((face ^ 1) as u8)
            && !world.has_neighbor_signal(candidate)
        {
            let distance = xyz(candidate)
                .into_iter()
                .zip(active)
                .zip(DIRECTIONS[face])
                .map(|((coord, from), direction)| (f64::from(coord) + 0.5 - from) * direction)
                .sum::<f64>()
                .abs();
            return Some((
                candidate,
                snap.incarnation,
                snap.state,
                (distance + 0.85).min(2.0),
            ));
        }
    }
    None
}

pub(crate) fn tick_docks(
    blocks: &mut Blocks,
    world: World<'_>,
    before: Frame,
    after: Frame,
) -> (bool, bool) {
    let storage_changed = crate::addon_contraption::movement_effects(blocks, world, before, after);
    (
        tick_docks_inner(blocks, world, before, after, false).0,
        storage_changed,
    )
}

pub(crate) fn tick_carriage_docks(
    blocks: &mut Blocks,
    world: World<'_>,
    before: Frame,
    after: Frame,
) -> bool {
    let storage_changed = crate::addon_contraption::movement_effects(blocks, world, before, after);
    tick_docks_inner(blocks, world, before, after, true).1 || storage_changed
}

fn tick_docks_inner(
    blocks: &mut Blocks,
    world: World<'_>,
    before: Frame,
    after: Frame,
    carriage: bool,
) -> (bool, bool) {
    if blocks.dock_actors.is_none() {
        blocks.dock_actors = Some(
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let name = &blocks.palette[b.palette_index()].name;
                    (crate::portable_interface::is_interface(name)
                        || (!carriage && interface(name)))
                    .then_some(i)
                })
                .collect(),
        );
    }
    let Some(now) = world.game_time() else {
        return (false, false);
    };
    let mut stall = false;
    let mut attachment_changed = false;
    for &i in blocks.dock_actors.as_ref().unwrap() {
        let Some(block) = blocks.block_list.get(i) else {
            continue;
        };
        let entry = &blocks.palette[block.palette_index()];
        let native = crate::portable_interface::is_interface(&entry.name);
        if native && blocks.disabled_actors.disables(&entry.name) {
            attachment_changed |= blocks.docks.remove(&i).is_some_and(|dock| dock.timer >= 4);
            continue;
        }
        let local = block.local_pos();
        let Some(face) = entry.facing() else { continue };
        let direction = DIRECTIONS[usize::from(face)];
        let frame = if carriage { after } else { before };
        let too_fast = carriage
            && distance2(
                point(before, local, direction),
                point(after, local, direction),
            ) > MAX_CARRIAGE_DOCK_SPEED_SQUARED;
        let target = (!too_fast)
            .then(|| dock_target(world, entry, local, frame))
            .flatten();
        let Some((target, incarnation, state, distance)) = target else {
            attachment_changed |= blocks.docks.remove(&i).is_some_and(|dock| dock.timer >= 4);
            continue;
        };
        let initial = Dock {
            target,
            incarnation,
            state,
            timer: 14,
            tick: now,
            native,
            distance,
        };
        let dock = blocks.docks.entry(i).or_insert_with(|| {
            attachment_changed = true;
            initial.clone()
        });
        let was_connected = dock.timer >= 4;
        let same_state = dock.state == state
            || (native && crate::portable_interface::same_port(dock.state, state));
        if dock.target != target || dock.incarnation != incarnation || !same_state {
            *dock = initial;
            attachment_changed = true;
        } else if now > dock.tick {
            dock.timer = dock.timer.saturating_sub((now - dock.tick).min(255) as u8);
            dock.tick = now;
        }
        attachment_changed |= was_connected != (dock.timer >= 4);
        if !carriage && dock.timer > 4 {
            let target_center = xyz(target).map(|n| f64::from(n) + 0.5);
            stall |= distance2(point(before, local, direction), target_center)
                < distance2(point(after, local, direction), target_center);
        }
    }
    (stall, attachment_changed)
}

pub(crate) fn connected(blocks: &Blocks, world: World<'_>, target: Pos) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    let Some(snapshot) = world.entity_snapshot(target) else {
        return false;
    };
    !world.has_neighbor_signal(target)
        && blocks.docks.values().any(|dock| {
            !dock.native
                && dock.target == target
                && dock.incarnation == snapshot.incarnation
                && dock.state == snapshot.state
                && (4..=TIMEOUT + 4).contains(&dock.timer)
                && (0..=1).contains(&(now - dock.tick))
        })
}

/// The only energy owner is the actual captured block NBT. Compute all changes
/// before mutating any controller and preserve unrelated NBT fields.
pub(crate) fn move_energy(blocks: &mut Blocks, amount: i32, receive: bool, simulate: bool) -> i32 {
    let Some(mounted) = Mounted::read(blocks) else {
        return 0;
    };
    let mut left = amount.clamp(0, 5000);
    let initial = left;
    let mut changes = HashMap::new();
    for (root, _, _, mut group) in mounted.groups {
        let moved = left.min(if receive {
            group.capacity - group.energy
        } else {
            group.energy
        });
        if moved == 0 {
            continue;
        }
        group.energy += if receive { moved } else { -moved };
        changes.insert(root, group);
        left -= moved;
        if left == 0 {
            break;
        }
    }
    if !simulate {
        for block in &mut blocks.block_list {
            if let Some(group) = changes.get(&pos(block.local_pos())) {
                group.write(block.nbt.as_mut().expect("validated controller"));
            }
        }
    }
    initial - left
}

pub(crate) fn available(blocks: &Blocks, receive: bool) -> Option<i64> {
    let mounted = Mounted::read(blocks)?;
    Some(
        mounted
            .groups
            .iter()
            .map(|(_, _, _, group)| {
                i64::from(if receive {
                    group.capacity - group.energy
                } else {
                    group.energy
                })
            })
            .sum(),
    )
}

/// Refund only the unaccepted suffix of the extraction, preserving the exact
/// original distribution across independent mounted accumulator controllers.
pub(crate) fn refund_extraction(
    blocks: &mut Blocks,
    before: &Blocks,
    reserved: i32,
    accepted: i32,
) -> bool {
    if !(0..=reserved).contains(&accepted) {
        return false;
    }
    let mut expected = before.clone();
    if move_energy(&mut expected, reserved, false, false) != reserved {
        return false;
    }
    let (Some(current), Some(expected_groups)) = (Mounted::read(blocks), Mounted::read(&expected))
    else {
        return false;
    };
    if current.groups != expected_groups.groups {
        return false;
    }
    let mut desired = before.clone();
    if move_energy(&mut desired, accepted, false, false) != accepted {
        return false;
    }
    let Some(desired) = Mounted::read(&desired) else {
        return false;
    };
    let replacements: HashMap<_, _> = current
        .groups
        .iter()
        .zip(desired.groups)
        .filter_map(|(current, desired)| (current.3 != desired.3).then_some((desired.0, desired.3)))
        .collect();
    for block in &mut blocks.block_list {
        if let Some(group) = replacements.get(&pos(block.local_pos())) {
            group.write(block.nbt.as_mut().expect("validated mounted controller"));
        }
    }
    true
}

pub(crate) fn transfer_body(
    blocks: &mut Blocks,
    world: World<'_>,
    target: Pos,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    if !connected(blocks, world, target) {
        return 0;
    }
    let moved = move_energy(blocks, amount, receive, simulate);
    if moved > 0 && !simulate {
        for dock in blocks
            .docks
            .values_mut()
            .filter(|dock| dock.target == target)
        {
            dock.timer = TIMEOUT + 4;
        }
    }
    moved
}

unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    target: Pos,
    amount: i32,
    receive: bool,
    simulate: bool,
    out: *mut i32,
) -> bool {
    if out.is_null() || amount <= 0 {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        let moved =
            crate::addon_bearings::transfer_energy(world, target, amount, receive, simulate);
        // SAFETY: caller supplies writable output for this call.
        unsafe { out.write(moved) };
        true
    })
}

unsafe extern "C" fn quote(
    raw: abi::WorldRef,
    target: Pos,
    receive: bool,
    out: *mut StoreQuote,
) -> bool {
    if out.is_null() {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        let Some(value) = crate::addon_bearings::energy_quote(world, target, receive) else {
            return false;
        };
        // SAFETY: caller supplies writable output for this call.
        unsafe { out.write(value) };
        true
    })
}

unsafe extern "C" fn extract_to(
    raw: abi::WorldRef,
    target: Pos,
    amount: i32,
    sink: SinkCallback,
    context: *mut std::ffi::c_void,
) -> i64 {
    if amount <= 0 || context.is_null() {
        return 0;
    }
    let mut accepted = 0;
    crate::addon_kinetics::guarded(raw, |world| {
        accepted = crate::addon_bearings::extract_to(world, target, amount, |reserved| {
            // SAFETY: dispatcher lends a single-use callback for this synchronous route.
            checked_amount(i64::from(reserved), unsafe {
                sink(context, i64::from(reserved))
            }) as i32
        });
        true
    });
    i64::from(accepted)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: process-lifetime table of the advertised layout.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn capacity(spec: StorageSpec, width: u8, height: u8) -> Option<i32> {
    if !(1..=spec.max_width).contains(&width) || !(1..=spec.max_height).contains(&height) {
        return None;
    }
    (spec.capacity_per_block >= 0).then(|| {
        spec.capacity_per_block
            .saturating_mul(i32::from(width).pow(2))
            .saturating_mul(i32::from(height))
    })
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
        // Capacity is derived from the current mod configuration. The saved
        // value is metadata and may be stale after an operator changes it.
        let _saved_capacity = number("EnergyCapacity", capacity)?;
        let energy = match tag.get("EnergyContent") {
            None if width == 1 && height == 1 => 0,
            Some(Value::Compound(energy)) => match energy.get("energy") {
                Some(Value::Int(n)) => *n,
                _ => return None,
            },
            _ => return None,
        };
        (energy >= 0).then_some(Self {
            width,
            height,
            energy: energy.min(capacity),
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
    fn transfer_mutates_only_controller_and_caps_each_call() {
        let mut blocks = fixture();
        let energy = |b: &Blocks| Mounted::read(b).unwrap().groups[0].3.energy;
        assert_eq!(move_energy(&mut blocks, 8000, true, true), 5000);
        assert_eq!(energy(&blocks), 7_500_000);
        assert_eq!(move_energy(&mut blocks, 8000, true, false), 5000);
        assert_eq!(energy(&blocks), 7_505_000);
        assert_eq!(move_energy(&mut blocks, 8000, false, false), 5000);
        assert_eq!(energy(&blocks), 7_500_000);
        blocks.block_list.pop();
        assert_eq!(move_energy(&mut blocks, 1, false, false), 0);
    }

    #[test]
    fn changed_storage_capacity_recomputes_and_clamps_saved_energy() {
        let blocks = fixture();
        let root = pos([0, 0, 0]);
        let tag = blocks
            .block_list
            .iter()
            .find(|block| pos(block.local_pos()) == root)
            .and_then(|block| block.nbt.as_ref())
            .unwrap();

        let expanded = Group::read(
            tag,
            StorageSpec {
                capacity_per_block: 3_000_000,
                max_width: 8,
                max_height: 8,
            },
        )
        .unwrap();
        assert_eq!(expanded.capacity, 12_000_000);
        assert_eq!(expanded.energy, 7_500_000);

        let reduced = Group::read(
            tag,
            StorageSpec {
                capacity_per_block: 1_000_000,
                max_width: 8,
                max_height: 8,
            },
        )
        .unwrap();
        assert_eq!(reduced.capacity, 4_000_000);
        assert_eq!(reduced.energy, 4_000_000);
        let mut rewritten = tag.clone();
        reduced.write(&mut rewritten);
        assert_eq!(
            rewritten.get("EnergyCapacity"),
            Some(&Value::Int(4_000_000))
        );
    }

    #[test]
    fn partial_extraction_refunds_the_original_group_distribution() {
        let mut blocks = fixture();
        let mut palette = HashMap::new();
        let root = pos([4, 0, 0]);
        let group = Group {
            width: 1,
            height: 1,
            energy: 5000,
            capacity: 2_000_000,
        };
        blocks.push(root, PaletteEntry::parse(ID), &mut palette).nbt =
            Some(placed_tag(Tag::new(), root, root, group));
        // Make the first controller insufficient so both groups are debited.
        let first = pos([0, 0, 0]);
        for block in &mut blocks.block_list {
            if pos(block.local_pos()) == first {
                let tag = block.nbt.as_mut().unwrap();
                let mut group = Group::read(tag, SPEC).unwrap();
                group.energy = 1000;
                group.write(tag);
            }
        }
        let before = blocks.clone();
        assert_eq!(available(&blocks, false), Some(6000));
        assert_eq!(move_energy(&mut blocks, 5000, false, false), 5000);
        assert!(refund_extraction(&mut blocks, &before, 5000, 1500));
        let groups = Mounted::read(&blocks).unwrap().groups;
        assert_eq!(groups[0].3.energy, 0);
        assert_eq!(groups[1].3.energy, 4500);
        assert_eq!(available(&blocks, false), Some(4500));
        assert!(!refund_extraction(&mut blocks, &before, 5000, 1500));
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
