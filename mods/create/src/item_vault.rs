//! Item Vault storage: each physical member owns its 20 slots, as in Create 6.0.10.
//! Controller metadata describes connectivity only; grouping never relocates item NBT.
use std::collections::{HashMap, HashSet, VecDeque};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, State, World,
    },
    interaction::{UseOnBlock, UseResult},
    item_input::{Offer, Take},
};

use crate::{
    CONTENT, STACKS, StateIds,
    belt_inventory::{count, with_count},
    belt_tunnel::{read, shift},
    filtering::same_item,
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:item_vault";
pub(crate) mod mounted;
pub(crate) const SLOTS: usize = 20;
/// The current host accepts a maximum of 256 output slots per registration.
/// Native vault capacity is not truncated; the exposed hopper interface is.
pub(crate) const HOST_OUTPUT_SLOTS: u32 = 256;
const SEARCH_LIMIT: usize = 4096;
type Tag = HashMap<String, Value>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Vault {
    x_axis: bool,
    large: bool,
}

impl Vault {
    fn all() -> impl Iterator<Item = Self> {
        [false, true]
            .into_iter()
            .flat_map(|x_axis| [false, true].map(move |large| Self { x_axis, large }))
    }
    fn properties(self) -> String {
        format!(
            "axis={},large={}",
            if self.x_axis { "x" } else { "z" },
            self.large
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Vault::all()
        .map(|vault| (vault, vault.properties()))
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(vault, properties)| State {
            properties,
            physical: "minecraft:iron_block",
            model: "",
            rotating_model: "create:block/item_vault",
            x: 0,
            y: 0,
            orientation: crate::directed_detector::orientation(
                0,
                if vault.x_axis { 90 } else { 0 },
            ),
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Item Vault",
            entity: ID,
            item_model: "create:item/item_vault",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for vault in Vault::all() {
        states.add(content, ID, &vault.properties(), None);
        if let Some(id) = vault.id(content) {
            states.vaults.insert(id, vault);
        }
    }
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    let states = crate::states()?;
    let preferred = (!args.sneak && args.face < 6)
        .then(|| {
            states
                .vaults
                .get(&read(args.world, shift(args.position, args.face)))
                .map(|vault| vault.x_axis)
        })
        .flatten();
    let x_axis = preferred.unwrap_or_else(|| crate::nearest_looking_direction(args.yaw, 0.0) >= 4);
    Vault {
        x_axis,
        large: false,
    }
    .id(*CONTENT.get()?)
}

/// ItemVaultBlock.onWrenched splits the multiblock only for a vertical face.
/// Each member owns its own inventory; rotating the selected member must retain
/// that inventory and invalidate its old controller before topology is rebuilt.
pub(crate) fn wrench(context: &UseOnBlock<'_>, states: &StateIds) -> Option<UseResult> {
    let world = context.world;
    let pos = context.position;
    let vault = *states.vaults.get(&read(world, pos))?;
    if context.face >= 2 {
        return Some(UseResult::Success);
    }
    let Some((before, mut tag, live)) = snapshot(world, pos, states) else {
        return Some(UseResult::Fail);
    };
    if live != vault || Inventory::load(&tag).is_none() {
        return Some(UseResult::Fail);
    }
    let next = Vault {
        x_axis: !vault.x_axis,
        large: false,
    };
    metadata(&mut tag, pos, Group::singleton(pos, next.x_axis));
    let destination = next.id(*CONTENT.get()?)?;
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return Some(UseResult::Fail);
    };
    if !world.compare_replace_entity(pos, &before, destination, Some(&bytes)) {
        return Some(UseResult::Fail);
    }
    // The state-change event queues the old and new axes for connectivity.
    // Until then, resolve() rejects the old group's inconsistent membership.
    crate::wrench_rotate::play_rotate_sound(context);
    Some(UseResult::Success)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Group {
    origin: Pos,
    x_axis: bool,
    width: u8,
    length: u8,
}

impl Group {
    fn valid(self) -> bool {
        (1..=3).contains(&self.width) && (1..=self.width * 3).contains(&self.length)
    }
    fn volume(self) -> usize {
        usize::from(self.width).pow(2) * usize::from(self.length)
    }
    fn members(self) -> impl Iterator<Item = Pos> {
        (0..self.volume()).filter_map(move |index| self.member(index))
    }
    fn update_comparators(self, world: World<'_>) {
        for pos in self.members() {
            world.update_comparator_output(pos);
        }
    }
    /// SameSizeCombinedInvWrapper orders members by longitudinal slice, then
    /// xOffset, then zOffset, including the axis-specific coordinate swap.
    fn member(self, index: usize) -> Option<Pos> {
        if index >= self.volume() || !self.valid() {
            return None;
        }
        let width = usize::from(self.width);
        let along = (index / (width * width)) as i32;
        let first = ((index / width) % width) as i32;
        let second = (index % width) as i32;
        let [x, y, z] = if self.x_axis {
            [along, first, second]
        } else {
            [first, second, along]
        };
        Some(Pos {
            x: self.origin.x.checked_add(x)?,
            y: self.origin.y.checked_add(y)?,
            z: self.origin.z.checked_add(z)?,
        })
    }
    fn singleton(pos: Pos, x_axis: bool) -> Self {
        Self {
            origin: pos,
            x_axis,
            width: 1,
            length: 1,
        }
    }
}

fn pos_key(pos: Pos) -> (i32, i32, i32) {
    (pos.y, pos.x, pos.z)
}

/// Deterministic largest-first rectangular partition. Incomplete cross-sections
/// cannot be included; an L shape never becomes a phantom inventory.
fn partition(positions: &HashSet<Pos>, x_axis: bool) -> Vec<Group> {
    let mut candidates = Vec::new();
    for &origin in positions {
        for width in 1..=3 {
            for length in 1..=width * 3 {
                let group = Group {
                    origin,
                    x_axis,
                    width,
                    length,
                };
                if !group.members().all(|pos| positions.contains(&pos)) {
                    break;
                }
                if group.volume() > 1 {
                    candidates.push(group);
                }
            }
        }
    }
    candidates.sort_unstable_by_key(|g| {
        (
            std::cmp::Reverse(g.volume()),
            std::cmp::Reverse(g.width),
            pos_key(g.origin),
        )
    });
    let mut free = positions.clone();
    let mut groups = Vec::new();
    for group in candidates {
        if group.members().all(|pos| free.contains(&pos)) {
            for pos in group.members() {
                free.remove(&pos);
            }
            groups.push(group);
        }
    }
    let mut remaining: Vec<_> = free.into_iter().collect();
    remaining.sort_unstable_by_key(|&pos| pos_key(pos));
    groups.extend(
        remaining
            .into_iter()
            .map(|pos| Group::singleton(pos, x_axis)),
    );
    groups
}

#[derive(Clone, Debug, PartialEq)]
struct Inventory {
    slots: [Option<Value>; SLOTS],
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
        }
    }
}

impl Inventory {
    fn load(tag: &Tag) -> Option<Self> {
        let mut result = Self::default();
        let Some(raw) = tag.get("Inventory") else {
            return Some(result);
        };
        let Value::Compound(data) = raw else {
            return None;
        };
        if data.get("Size") != Some(&Value::Int(SLOTS as i32)) {
            return None;
        }
        let Value::List(items) = data.get("Items")? else {
            return None;
        };
        if items.len() > SLOTS {
            return None;
        }
        for value in items {
            let Value::Compound(mut fields) = value.clone() else {
                return None;
            };
            let Some(Value::Int(index)) = fields.remove("Slot") else {
                return None;
            };
            let slot = result.slots.get_mut(usize::try_from(index).ok()?)?;
            let item = Value::Compound(fields);
            if slot.is_some()
                || item_id(&item).is_none_or(|id| id == "minecraft:air")
                || count(&item) <= 0
            {
                return None;
            }
            *slot = Some(item);
        }
        Some(result)
    }

    fn save(&self, tag: &mut Tag) {
        let items: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, value)| {
                let Value::Compound(mut fields) = value.as_ref()?.clone() else {
                    return None;
                };
                fields.insert("Slot".to_owned(), Value::Int(slot as i32));
                Some(Value::Compound(fields))
            })
            .collect();
        tag.insert("StorageType".into(), Value::String("CombinedInv".into()));
        tag.insert(
            "Inventory".into(),
            Value::Compound(HashMap::from([
                ("Size".into(), Value::Int(SLOTS as i32)),
                ("Items".into(), Value::List(items)),
            ])),
        );
    }

    fn insert_one(&mut self, item: &Value, max: i32) -> bool {
        if max <= 0 || count(item) <= 0 || item_id(item).is_none_or(|id| id == "minecraft:air") {
            return false;
        }
        let selected = self
            .slots
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|stored| same_item(stored, item, true) && count(stored) < max)
            })
            .or_else(|| self.slots.iter().position(Option::is_none));
        let Some(index) = selected else {
            return false;
        };
        self.slots[index] = Some(self.slots[index].as_ref().map_or_else(
            || with_count(item, 1),
            |stored| with_count(stored, count(stored) + 1),
        ));
        true
    }

    fn take_one(&mut self, slot: usize, expected: Option<&Value>) -> Option<Value> {
        let stored = self.slots.get_mut(slot)?;
        let item = stored.as_ref()?;
        if expected.is_some_and(|expected| !same_item(expected, item, true)) {
            return None;
        }
        let result = with_count(item, 1);
        if expected.is_some() {
            *stored = (count(item) > 1).then(|| with_count(item, count(item) - 1));
        }
        Some(result)
    }
}

fn coords(pos: Pos) -> Value {
    Value::IntArray(IntArray::new(vec![pos.x, pos.y, pos.z]))
}

fn owner(tag: &Tag, pos: Pos) -> Option<Pos> {
    match tag.get("Controller") {
        None => Some(pos),
        Some(Value::IntArray(values)) => {
            let [x, y, z] = <[i32; 3]>::try_from(values.as_ref()).ok()?;
            Some(Pos { x, y, z })
        }
        _ => None,
    }
}

fn shape(tag: &Tag, origin: Pos, x_axis: bool) -> Option<Group> {
    let integer = |key| match tag.get(key) {
        None => Some(1),
        Some(Value::Int(value)) => u8::try_from(*value).ok(),
        _ => None,
    };
    let group = Group {
        origin,
        x_axis,
        width: integer("Size")?,
        length: integer("Length")?,
    };
    group.valid().then_some(group)
}

fn snapshot(world: World<'_>, pos: Pos, states: &StateIds) -> Option<(EntitySnapshot, Tag, Vault)> {
    let snapshot = world.entity_snapshot(pos)?;
    let state = *states.vaults.get(&snapshot.state)?;
    let tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Some((snapshot, tag, state))
}

fn metadata(tag: &mut Tag, pos: Pos, group: Group) {
    tag.insert("LastKnownPos".into(), coords(pos));
    tag.remove("Uninitialized");
    if pos == group.origin {
        tag.remove("Controller");
        tag.insert("Size".into(), Value::Int(i32::from(group.width)));
        tag.insert("Length".into(), Value::Int(i32::from(group.length)));
    } else {
        tag.insert("Controller".into(), coords(group.origin));
        tag.remove("Size");
        tag.remove("Length");
    }
}

/// A stale/partially written controller cannot expose another group's inventory.
fn resolve(world: World<'_>, pos: Pos, states: &StateIds) -> Option<Group> {
    let (_, tag, state) = snapshot(world, pos, states)?;
    let origin = owner(&tag, pos)?;
    let (control, controller) = if origin == pos {
        (tag, state)
    } else {
        let (_, control, controller) = snapshot(world, origin, states)?;
        (control, controller)
    };
    if controller.x_axis != state.x_axis || owner(&control, origin)? != origin {
        return None;
    }
    let group = shape(&control, origin, state.x_axis)?;
    if !group.members().any(|member| member == pos) {
        return None;
    }
    for member in group.members() {
        if member == pos || member == origin {
            continue;
        }
        let (_, tag, live) = snapshot(world, member, states)?;
        if live.x_axis != state.x_axis || owner(&tag, member)? != origin {
            return None;
        }
    }
    Some(group)
}

/// The released combined item handler exposes every member's physical slots.
pub(crate) fn visible_items(world: World<'_>, pos: Pos, states: &StateIds) -> Option<Vec<Value>> {
    visible_inventory(world, pos, states).map(|(_, items)| items)
}

/// Physical capacity and nonempty slots of the complete combined handler.
pub(crate) fn visible_inventory(
    world: World<'_>,
    pos: Pos,
    states: &StateIds,
) -> Option<(usize, Vec<Value>)> {
    let group = resolve(world, pos, states)?;
    let mut items = Vec::new();
    for member in group.members() {
        let (_, tag, state) = snapshot(world, member, states)?;
        if state.x_axis != group.x_axis || owner(&tag, member)? != group.origin {
            return None;
        }
        items.extend(Inventory::load(&tag)?.slots.into_iter().flatten());
    }
    Some((group.volume() * SLOTS, items))
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos, states: &StateIds) -> u8 {
    visible_inventory(world, pos, states).map_or(0, |(slots, items)| {
        crate::belt_inventory::inventory_comparator_output(slots, items)
    })
}

fn collect_component(
    world: World<'_>,
    states: &StateIds,
    start: Pos,
    x_axis: bool,
) -> Option<HashSet<Pos>> {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([start]);
    while let Some(pos) = queue.pop_front() {
        if !seen.insert(pos) {
            continue;
        }
        if seen.len() > SEARCH_LIMIT {
            return None;
        }
        for face in 0..6 {
            let adjacent = shift(pos, face);
            let id = read(world, adjacent);
            if id == content::UNLOADED_STATE {
                return None;
            }
            if !seen.contains(&adjacent)
                && states
                    .vaults
                    .get(&id)
                    .is_some_and(|state| state.x_axis == x_axis)
            {
                queue.push_back(adjacent);
            }
        }
    }
    Some(seen)
}

fn reconcile(world: World<'_>, states: &StateIds, positions: &HashSet<Pos>, x_axis: bool) -> bool {
    let Some(content) = CONTENT.get().copied() else {
        return false;
    };
    // Verify every member and inventory before writing any metadata.
    let mut work = Vec::with_capacity(positions.len());
    for group in partition(positions, x_axis) {
        for pos in group.members() {
            let Some((snapshot, mut tag, vault)) = snapshot(world, pos, states) else {
                return false;
            };
            let Some(inventory) = Inventory::load(&tag) else {
                return false;
            };
            inventory.save(&mut tag);
            metadata(&mut tag, pos, group);
            let Some(next) = (Vault {
                large: group.width == 3,
                ..vault
            })
            .id(content) else {
                return false;
            };
            let Ok(bytes) = fastnbt::to_bytes(&tag) else {
                return false;
            };
            work.push((pos, snapshot, next, bytes));
        }
    }
    // Only controller metadata and visuals change. Inventory contents never migrate,
    // so interrupted grouping cannot clone or delete any physical member's stacks.
    for (pos, snapshot, next, bytes) in work {
        if !world.compare_entity(pos, &snapshot, &bytes) {
            return false;
        }
        if next != snapshot.state
            && world.write(&[BlockUpdate {
                position: pos,
                state: next,
                flags: content::UPDATE_CLIENTS,
            }]) != 1
        {
            return false;
        }
    }
    for &pos in positions {
        world.update_comparator_output(pos);
    }
    true
}

#[derive(Default)]
pub(crate) struct Connectivity {
    pending: HashSet<Pos>,
}

impl Connectivity {
    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        events: &[ContentEvent],
        time: u64,
    ) {
        let mut changed = false;
        for event in events {
            if event.reason == content::UNLOADED {
                continue;
            }
            let previous = states.vaults.get(&event.previous);
            let next = states.vaults.get(&event.state);
            if previous.is_none() && next.is_none() {
                continue;
            }
            if event.reason == content::STATE_CHANGED
                && previous
                    .zip(next)
                    .is_some_and(|(old, new)| old.x_axis == new.x_axis)
            {
                continue;
            }
            if event.reason == content::NEIGHBOR_CHANGED {
                continue;
            }
            self.pending.insert(event.position);
            for face in 0..6 {
                self.pending.insert(shift(event.position, face));
            }
            changed = true;
        }
        if !changed && !time.is_multiple_of(20) {
            return;
        }
        let seeds: Vec<_> = self.pending.drain().collect();
        let mut processed = HashSet::new();
        for pos in seeds {
            if processed.contains(&pos) {
                continue;
            }
            let Some(vault) = states.vaults.get(&read(world, pos)) else {
                continue;
            };
            let Some(positions) = collect_component(world, states, pos, vault.x_axis) else {
                self.pending.insert(pos);
                continue;
            };
            processed.extend(positions.iter().copied());
            if !reconcile(world, states, &positions, vault.x_axis) {
                self.pending.insert(pos);
            }
        }
    }
}

pub(crate) fn receive(offer: Offer<'_>) -> u32 {
    let Some(states) = crate::states() else {
        return 0;
    };
    let Some(group) = resolve(offer.world, offer.position, states) else {
        return 0;
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return 0;
    };
    let Some(max) = STACKS
        .get()
        .and_then(|stacks| stacks.info(offer.stack))
        .map(|info| info.max_count as i32)
    else {
        return 0;
    };
    for pos in group.members() {
        let Some((snapshot, mut tag, _)) = snapshot(offer.world, pos, states) else {
            return 0;
        };
        let Some(mut inventory) = Inventory::load(&tag) else {
            return 0;
        };
        if inventory.insert_one(&item, max) {
            if offer.simulate {
                return 1;
            }
            inventory.save(&mut tag);
            if !fastnbt::to_bytes(&tag)
                .is_ok_and(|bytes| offer.world.compare_entity(pos, &snapshot, &bytes))
            {
                return 0;
            }
            group.update_comparators(offer.world);
            return 1;
        }
    }
    0
}

pub(crate) fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let states = crate::states()?;
    let group = resolve(take.world, take.position, states)?;
    let slot = usize::try_from(take.slot).ok()?;
    let pos = group.member(slot / SLOTS)?;
    let (snapshot, mut tag, _) = snapshot(take.world, pos, states)?;
    let mut inventory = Inventory::load(&tag)?;
    let expected = take
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    let result = inventory.take_one(slot % SLOTS, expected.as_ref())?;
    let bytes = fastnbt::to_bytes(&result).ok()?;
    if expected.is_some() {
        inventory.save(&mut tag);
        let replacement = fastnbt::to_bytes(&tag).ok()?;
        if !take.world.compare_entity(pos, &snapshot, &replacement) {
            return None;
        }
        group.update_comparators(take.world);
    }
    Some(bytes)
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(states) = crate::states() else {
        return;
    };
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !states.vaults.contains_key(&event.previous)
        || states.vaults.contains_key(&event.state)
    {
        return;
    }
    let Some(inventory) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Tag>(&bytes).ok())
        .and_then(|tag| Inventory::load(&tag))
    else {
        return;
    };
    let Some(stacks) = STACKS.get() else {
        return;
    };
    let center =
        [event.position.x, event.position.y, event.position.z].map(|axis| f64::from(axis) + 0.5);
    for item in inventory.slots.iter().flatten() {
        if let Ok(bytes) = fastnbt::to_bytes(item) {
            stacks.spawn(world, center, [0.0, 0.125, 0.0], &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, amount: i32, label: &str) -> Value {
        fastnbt::nbt!({"id": name,"count": amount,"components": {"minecraft:custom_name": label}})
    }
    fn pos(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    #[test]
    fn release_geometry_and_missing_member_are_exact() {
        for x_axis in [false, true] {
            let group = Group {
                origin: pos(0, 0, 0),
                x_axis,
                width: 3,
                length: 9,
            };
            let mut members: HashSet<_> = group.members().collect();
            assert_eq!(members.len(), 81);
            assert_eq!(partition(&members, x_axis), vec![group]);
            members.remove(&pos(1, 1, 1));
            let result = partition(&members, x_axis);
            let flattened: Vec<_> = result.iter().flat_map(|g| g.members()).collect();
            assert_eq!(flattened.len(), 80);
            assert_eq!(flattened.into_iter().collect::<HashSet<_>>(), members);
            assert!(result.iter().all(|g| g.valid()));
        }
    }
    #[test]
    fn release_combined_slot_order_and_last_member() {
        let mut group = Group {
            origin: pos(10, 20, 30),
            x_axis: true,
            width: 3,
            length: 9,
        };
        assert_eq!(group.member(1), Some(pos(10, 20, 31)));
        assert_eq!(group.member(3), Some(pos(10, 21, 30)));
        assert_eq!(group.member(9), Some(pos(11, 20, 30)));
        assert_eq!(group.member(1619 / SLOTS), Some(pos(18, 22, 32)));
        assert_eq!(group.member(1620 / SLOTS), None);
        group.x_axis = false;
        assert_eq!(group.member(1), Some(pos(10, 21, 30)));
        assert_eq!(group.member(3), Some(pos(11, 20, 30)));
        assert_eq!(group.member(9), Some(pos(10, 20, 31)));
        assert_eq!(group.member(1619 / SLOTS), Some(pos(12, 22, 38)));
        assert_eq!(group.member(1620 / SLOTS), None);
    }
    #[test]
    fn sparse_inventory_keeps_distinct_components_and_exact_extraction() {
        let mut inv = Inventory::default();
        let a = item("minecraft:iron_ingot", 1, "a");
        let b = item("minecraft:iron_ingot", 1, "b");
        assert!(inv.insert_one(&a, 2));
        assert!(inv.insert_one(&a, 2));
        assert!(inv.insert_one(&b, 2));
        let mut tag = Tag::new();
        inv.save(&mut tag);
        let bytes = fastnbt::to_bytes(&tag).unwrap();
        let decoded: Tag = fastnbt::from_bytes(&bytes).unwrap();
        let mut restored = Inventory::load(&decoded).unwrap();
        assert_eq!(inv, restored);
        assert_eq!(restored.take_one(0, None), Some(a.clone()));
        assert_eq!(restored, inv);
        assert_eq!(restored.take_one(0, Some(&b)), None);
        assert_eq!(restored, inv);
        assert_eq!(restored.take_one(0, Some(&a)), Some(a));
        assert_eq!(count(restored.slots[0].as_ref().unwrap()), 1);
        assert_eq!(restored.take_one(1, Some(&b)), Some(b));
        assert!(restored.slots[1].is_none());
    }
    #[test]
    fn controller_metadata_never_moves_stacks() {
        let mut inv = Inventory::default();
        assert!(inv.insert_one(&item("minecraft:diamond", 1, "kept"), 64));
        let mut tag = Tag::new();
        inv.save(&mut tag);
        let origin = pos(0, 0, 0);
        let member = pos(1, 0, 0);
        let group = Group {
            origin,
            x_axis: true,
            width: 1,
            length: 2,
        };
        metadata(&mut tag, member, group);
        assert_eq!(owner(&tag, member), Some(origin));
        assert_eq!(Inventory::load(&tag), Some(inv.clone()));
        metadata(&mut tag, member, Group::singleton(member, true));
        assert_eq!(owner(&tag, member), Some(member));
        assert_eq!(Inventory::load(&tag), Some(inv));
    }
}
