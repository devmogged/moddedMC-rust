//! Create's Packager and Re-Packager. The block entity owns its held package.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    containers::{Container, NO_FACE},
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement,
        ShapeBox, State, World,
    },
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

mod visual;

use crate::{
    CONTAINERS, CONTENT, DIRECTIONS, STACKS, StateIds, addon_unpack,
    belt_inventory::{count, with_count},
    belt_tunnel::{read, shift},
    directed_detector::orientation,
    filtering::{compound, same_item},
    logistics_network::Location,
    logistics_package::{self as package, SLOTS},
    processing_recipes::item_id,
};

pub(crate) const PACKAGER: &str = "create:packager";
pub(crate) const REPACKAGER: &str = "create:repackager";
const CYCLE: i32 = 20;
const BUTTON_COOLDOWN: i32 = 40;
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [0, 0, 0],
    max: [16, 16, 16],
}];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PackagerState {
    repack: bool,
    facing: u8,
    linked: bool,
    powered: bool,
}

impl PackagerState {
    fn all(repack: bool) -> impl Iterator<Item = Self> {
        (0..6).flat_map(move |facing| {
            [false, true].into_iter().flat_map(move |powered| {
                [false, true].into_iter().filter_map(move |linked| {
                    (!repack || !linked).then_some(Self {
                        repack,
                        facing,
                        linked,
                        powered,
                    })
                })
            })
        })
    }

    fn block(self) -> &'static str {
        if self.repack { REPACKAGER } else { PACKAGER }
    }

    fn properties(self) -> String {
        let direction = DIRECTIONS[usize::from(self.facing)];
        if self.repack {
            format!("facing={direction},powered={}", self.powered)
        } else {
            format!(
                "facing={direction},linked={},powered={}",
                self.linked, self.powered
            )
        }
    }

    fn id(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{}[{}]", self.block(), self.properties()))
    }

    fn model(self) -> String {
        let name = if self.repack {
            "repackager"
        } else {
            "packager"
        };
        let vertical = if self.facing < 2 { "_vertical" } else { "" };
        let suffix = if self.linked {
            "_linked"
        } else if self.powered {
            "_powered"
        } else {
            ""
        };
        format!("create:block/{name}/block{vertical}{suffix}")
    }
}

static STATES: OnceLock<HashMap<u32, PackagerState>> = OnceLock::new();
type Loaded = HashMap<usize, HashSet<Pos>>;
static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
static HAS_LOADED: AtomicBool = AtomicBool::new(false);

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for repack in [false, true] {
        let variants: Vec<_> = PackagerState::all(repack)
            .map(|state| (state, state.properties(), state.model()))
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(state, properties, model)| State {
                properties,
                physical: "minecraft:iron_block",
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                orientation: orientation(0, [0, 0, 180, 0, 90, 270][usize::from(state.facing)]),
                shape: &SHAPE,
            })
            .collect();
        let (id, name, model) = if repack {
            (REPACKAGER, "Re-Packager", "create:item/repackager")
        } else {
            (PACKAGER, "Packager", "create:item/packager")
        };
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: id,
                item_model: model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: None,
                map_color: Some("terracotta_blue"),
            },
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    let mut by_id = HashMap::new();
    for state in [false, true].into_iter().flat_map(PackagerState::all) {
        states.add(content, state.block(), &state.properties(), None);
        if let Some(id) = state.id() {
            by_id.insert(id, state);
        }
    }
    let _ = STATES.set(by_id);
}

fn state(id: u32) -> Option<PackagerState> {
    STATES.get()?.get(&id).copied()
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let mut block = state(args.state)?;
    let (sin_yaw, cos_yaw) = args.yaw.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = args.pitch.to_radians().sin_cos();
    let look = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
    let mut order = [0u8, 1, 2, 3, 4, 5];
    let alignment = |face: u8| {
        let direction = crate::FACES[usize::from(face)];
        look[0] * direction[0] as f32
            + look[1] * direction[1] as f32
            + look[2] * direction[2] as f32
    };
    order.sort_by(|a, b| alignment(*b).total_cmp(&alignment(*a)));
    let containers = CONTAINERS.get()?;
    block.facing = order
        .into_iter()
        .find(|&face| {
            let pos = shift(args.position, face);
            state(read(args.world, pos)).is_none()
                && containers.at(args.world, pos, NO_FACE).is_some()
        })
        .map_or_else(
            || {
                let face = crate::nearest_looking_direction(args.yaw, args.pitch);
                if args.sneak { face } else { face ^ 1 }
            },
            |face| face ^ 1,
        );
    block.powered = args.world.has_neighbor_signal(args.position);
    block.linked = false;
    block.id()
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Data {
    active: bool,
    animation_inward: bool,
    animation_ticks: i32,
    sign_address: String,
    button_cooldown: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    held_box: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inserted_box: Option<Value>,
    // Incoming package ownership until all its contents are delivered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_box: Option<Value>,
    #[serde(skip_serializing_if = "VecDeque::is_empty")]
    queued_exiting_packages: VecDeque<QueuedPackage>,
}

#[derive(Clone, Serialize, Deserialize)]
struct QueuedPackage {
    item_stack: Value,
    count: i32,
}

fn load(world: World<'_>, pos: Pos) -> Option<Data> {
    fastnbt::from_bytes(&world.entity(pos)?).ok()
}

fn signal(data: &Data) -> u8 {
    15 * u8::from(
        data.animation_ticks != 0
            || data.held_box.as_ref().is_some_and(|item| {
                count(item) > 0 && item_id(item).is_some_and(|id| id != "minecraft:air")
            }),
    )
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state_id: u32) -> u8 {
    if read(world, pos) != state_id || state(state_id).is_none() {
        return 0;
    }
    load(world, pos).as_ref().map_or(0, signal)
}

fn save(world: World<'_>, pos: Pos, data: &Data) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|bytes| world.set_entity(pos, &bytes))
}

fn target(world: World<'_>, pos: Pos, state: PackagerState) -> Option<Container<'_>> {
    let target = shift(pos, state.facing ^ 1);
    if crate::logistics_packager::state(read(world, target)).is_some() {
        return None;
    }
    CONTAINERS.get()?.at(world, target, NO_FACE)
}

fn unpack_target(world: World<'_>, pos: Pos, state: PackagerState) -> Option<Container<'_>> {
    CONTAINERS
        .get()?
        .at(world, shift(pos, state.facing ^ 1), state.facing)
}

#[derive(Clone)]
struct Credit {
    slot: u32,
    box_slot: usize,
    item: Value,
}

// Reserve capacity against the simulated inventory, including space already
// claimed by earlier stacks in this same package.
fn plan_insert(container: &Container<'_>, items: &[Value]) -> Option<Vec<Credit>> {
    let stacks = STACKS.get()?;
    let mut virtual_slots: Vec<Option<Value>> = (0..container.slots()?)
        .map(|slot| {
            container
                .stack(slot)
                .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        })
        .collect();
    let mut credits = Vec::new();
    for (box_slot, item) in items.iter().enumerate() {
        let mut remaining = count(item);
        let info = stacks.info(&fastnbt::to_bytes(item).ok()?)?;
        if remaining <= 0 || remaining as u32 > info.max_count {
            return None;
        }
        // The vanilla helper fills matching slots before empty ones.
        for empty in [false, true] {
            for (index, current) in virtual_slots.iter_mut().enumerate() {
                if remaining == 0 {
                    break;
                }
                if current.is_none() != empty
                    || current.as_ref().is_some_and(|v| !same_item(v, item, true))
                {
                    continue;
                }
                let slot = index as u32;
                let room = (info.max_count.min(container.slot_limit(slot)) as i32
                    - current.as_ref().map_or(0, count))
                .max(0);
                let proposed = room.min(remaining);
                if proposed == 0 {
                    continue;
                }
                let bytes = fastnbt::to_bytes(&with_count(item, proposed)).ok()?;
                let remainder = container.insert(slot, &bytes, true)?;
                let rejected = if remainder.is_empty() {
                    0
                } else {
                    count(&fastnbt::from_bytes(&remainder).ok()?)
                };
                let amount = proposed.checked_sub(rejected)?;
                if amount <= 0 {
                    continue;
                }
                let existing = current.as_ref().map_or(0, count);
                *current = Some(with_count(item, existing + amount));
                remaining -= amount;
                credits.push(Credit {
                    slot,
                    box_slot,
                    item: with_count(item, amount),
                });
            }
        }
        if remaining != 0 {
            return None;
        }
    }
    Some(credits)
}

fn unpack_items(item: &Value, repack: bool) -> Option<Vec<Value>> {
    if !item_id(item).is_some_and(package::is_package) || count(item) != 1 {
        return None;
    }
    if repack {
        Some(vec![item.clone()])
    } else {
        Some(package::contents(item)?.into_iter().cloned().collect())
    }
}

fn receive(world: World<'_>, pos: Pos, state: PackagerState, item: Value, simulate: bool) -> bool {
    let Some(mut data) = load(world, pos) else {
        return false;
    };
    if data.animation_ticks != 0
        || data.held_box.is_some()
        || data.pending_box.is_some()
        || !data.queued_exiting_packages.is_empty()
    {
        return false;
    }
    let Some(items) = unpack_items(&item, state.repack) else {
        return false;
    };
    if items.is_empty() {
        return true;
    }
    let target = shift(pos, state.facing ^ 1);
    let plan = (!state.repack)
        .then(|| addon_unpack::plan(world, target, &item, &items))
        .flatten();
    let accepts = match plan {
        Some(plan) => plan.is_ok(),
        None => unpack_target(world, pos, state)
            .is_some_and(|container| plan_insert(&container, &items).is_some()),
    };
    if !accepts {
        return false;
    }
    if simulate {
        return true;
    }
    // Take ownership of the complete incoming stack first. The next serial
    // tick moves contents to the target; a blocked target leaves the box intact.
    data.pending_box = Some(item.clone());
    data.inserted_box = Some(item);
    data.animation_inward = true;
    data.animation_ticks = CYCLE;
    if !save(world, pos, &data) {
        return false;
    }
    let _ = world.update_comparator_output(pos);
    true
}

pub(crate) fn receive_item(offer: &moddedmc_api::item_input::Offer<'_>) -> Option<u32> {
    let state = state(offer.state)?;
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return Some(0);
    };
    Some(u32::from(receive(
        offer.world,
        offer.position,
        state,
        item,
        offer.simulate,
    )))
}

// False asks the tick to reload both cells on its next pass instead of saving stale data.
fn deliver_pending(world: World<'_>, pos: Pos, state: PackagerState, data: &mut Data) -> bool {
    let Some(box_item) = data.pending_box.as_ref() else {
        return true;
    };
    let Some(items) = unpack_items(box_item, state.repack) else {
        return true;
    };
    let target = shift(pos, state.facing ^ 1);
    if !state.repack
        && let Some(plan) = addon_unpack::plan(world, target, box_item, &items)
    {
        let Ok(credit) = plan else { return true };
        let Some(source) = world.entity_snapshot(pos) else {
            return false;
        };
        let Ok(Value::Compound(mut fields)) = fastnbt::from_bytes(&source.nbt) else {
            return false;
        };
        if Some(source.state) != state.id() || fields.get("PendingBox") != Some(box_item) {
            return false;
        }
        // The journal requires the original block entity ID and coordinates.
        fields.remove("PendingBox");
        let Ok(replacement) = fastnbt::to_bytes(&fields) else {
            return false;
        };
        let Ok(after) = fastnbt::from_bytes(&replacement) else {
            return false;
        };
        if !credit.settle(world, pos, &source, &replacement) {
            return false;
        }
        *data = after;
        return true;
    }
    let Some(container) = unpack_target(world, pos, state) else {
        return true;
    };
    let Some(credits) = plan_insert(&container, &items) else {
        return true;
    };
    let mut left = items.clone();
    for credit in credits {
        let Ok(bytes) = fastnbt::to_bytes(&credit.item) else {
            break;
        };
        let Some(remainder) = container.insert(credit.slot, &bytes, false) else {
            break;
        };
        let rejected = if remainder.is_empty() {
            0
        } else {
            let Ok(value) = fastnbt::from_bytes::<Value>(&remainder) else {
                break;
            };
            count(&value)
        };
        let moved = (count(&credit.item) - rejected).max(0);
        let item = &mut left[credit.box_slot];
        *item = with_count(item, count(item) - moved);
        if rejected != 0 {
            break;
        }
    }
    left.retain(|item| count(item) > 0);
    if left.is_empty() {
        data.pending_box = None;
    } else if !state.repack {
        let mut rest = box_item.clone();
        if package::replace_contents(&mut rest, &left).is_none() {
            return true;
        }
        data.pending_box = Some(rest);
    }
    let _ = save(world, pos, data);
    true
}

fn bulky(item: &Value) -> bool {
    item_id(item).is_some_and(|id| {
        package::is_package(id)
            || id == "minecraft:shulker_box"
            || id.starts_with("minecraft:") && id.ends_with("_shulker_box")
    })
}

fn append(items: &mut Vec<Value>, stack: &Value, limit: i32) -> i32 {
    let mut remaining = count(stack);
    let original = remaining;
    if limit <= 0 || remaining <= 0 {
        return 0;
    }
    for item in items.iter_mut() {
        if same_item(item, stack, true) {
            let add = (limit - count(item)).max(0).min(remaining);
            *item = with_count(item, count(item) + add);
            remaining -= add;
        }
    }
    while remaining > 0 && items.len() < SLOTS {
        let add = remaining.min(limit);
        items.push(with_count(stack, add));
        remaining -= add;
    }
    original - remaining
}

fn read_sign(world: World<'_>, pos: Pos) -> String {
    let Some(bytes) = world.block_entity(pos) else {
        return String::new();
    };
    let Ok(nbt) = fastnbt::from_bytes::<Value>(&bytes) else {
        return String::new();
    };
    let Some(fields) = compound(&nbt) else {
        return String::new();
    };
    for side in ["front_text", "back_text"] {
        let Some(Value::List(messages)) = fields
            .get(side)
            .and_then(compound)
            .and_then(|text| text.get("messages"))
        else {
            continue;
        };
        let joined = messages
            .iter()
            .filter_map(|value| match value {
                Value::String(s) => {
                    let decoded = serde_json::from_str::<serde_json::Value>(s).ok();
                    Some(match decoded {
                        Some(serde_json::Value::String(s)) => s,
                        Some(serde_json::Value::Object(o)) => o
                            .get("text")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        _ => s.clone(),
                    })
                }
                Value::Compound(fields) => match fields.get("text") {
                    Some(Value::String(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !joined.is_empty() {
            return joined;
        }
    }
    String::new()
}

fn update_address(world: World<'_>, pos: Pos, data: &mut Data) {
    data.sign_address.clear();
    for face in 0..6 {
        let candidate = read_sign(world, shift(pos, face));
        if !candidate.trim().is_empty() {
            data.sign_address = candidate;
        }
    }
}

#[derive(Clone)]
struct Debit {
    slot: u32,
    item: Value,
}

/// A stock source is resolved at request time; unloaded or replaced blocks
/// never contribute inventory to a network.
pub(crate) fn is_packager(state_id: u32) -> bool {
    state(state_id).is_some_and(|s| !s.repack)
}

pub(crate) fn is_package_machine(state_id: u32) -> bool {
    state(state_id).is_some()
}

pub(crate) fn stock_target(world: World<'_>, pos: Pos) -> Option<Pos> {
    let s = state(read(world, pos))?;
    (!s.repack && target(world, pos, s).is_some()).then(|| shift(pos, s.facing ^ 1))
}

/// Both halves of a vanilla double chest expose the same 54 slots, in
/// RIGHT/LEFT order, through the host container interface.
pub(crate) fn stock_identity(world: World<'_>, pos: Pos) -> Option<(Pos, Option<Pos>)> {
    let actual = stock_target(world, pos)?;
    let content = CONTENT.get()?;
    let descriptor = content.describe_state(read(world, actual))?;
    let paired = moddedmc_api::containers::chest_pair(*content, world, actual, &descriptor);
    if let Some([right, left]) = paired
        && CONTAINERS.get()?.at(world, actual, NO_FACE)?.slots()? == 54
    {
        Some((right, Some(left)))
    } else {
        Some((actual, None))
    }
}

pub(crate) fn stock_items(world: World<'_>, pos: Pos) -> Option<Vec<Value>> {
    let s = state(read(world, pos))?;
    if s.repack {
        return None;
    }
    let container = target(world, pos, s)?;
    Some(
        (0..container.slots()?)
            .filter_map(|slot| fastnbt::from_bytes::<Value>(&container.stack(slot)?).ok())
            .filter(|item| count(item) > 0 && item_id(item).is_some())
            .collect(),
    )
}

#[derive(Clone)]
struct StockPlan {
    source: Location,
    target: Pos,
    identity: (Pos, Option<Pos>),
    debits: Vec<Debit>,
    boxes: Vec<Vec<Value>>,
    expected: EntitySnapshot,
    after: Data,
}

// The host CAS accepts complete saved NBT, including its identity metadata.
// Keep unknown custom fields as well; an order changes only Packager data.
fn stock_replacement(expected: &EntitySnapshot, after: &Data) -> Option<Vec<u8>> {
    let mut full: crate::filtering::Compound = fastnbt::from_bytes(&expected.nbt).ok()?;
    let updates: crate::filtering::Compound =
        fastnbt::from_bytes(&fastnbt::to_bytes(after).ok()?).ok()?;
    for key in [
        "HeldBox",
        "InsertedBox",
        "PendingBox",
        "QueuedExitingPackages",
    ] {
        if !updates.contains_key(key) {
            full.remove(key);
        }
    }
    full.extend(updates);
    let bytes = fastnbt::to_bytes(&full).ok()?;
    (bytes.len() <= 60_000).then_some(bytes)
}

// A held output can be taken by a real player or an automation callback while
// an animation/button/active-state tick is preparing its own change. Its
// tick must never re-publish the pre-pickup held box. A state-only update
// performed by that tick is allowed only on the same entity and complete
// original raw contents.
fn same_held_tick_image(before: &EntitySnapshot, current: &EntitySnapshot, state: u32) -> bool {
    current.state == state
        && current.incarnation == before.incarnation
        && fastnbt::from_bytes::<crate::filtering::Compound>(&before.nbt)
            .ok()
            .zip(fastnbt::from_bytes::<crate::filtering::Compound>(&current.nbt).ok())
            .is_some_and(|(old, live)| old == live)
}

fn held_tick_preimage(
    world: World<'_>,
    pos: Pos,
    state: PackagerState,
    data: &mut Data,
) -> Option<Option<EntitySnapshot>> {
    if data.held_box.is_none() || data.pending_box.is_some() {
        return Some(None);
    }
    let before = world.entity_snapshot(pos)?;
    if Some(before.state) != state.id() {
        return None;
    }
    let current = fastnbt::from_bytes::<Data>(&before.nbt).ok()?;
    if current.held_box.is_none() || current.pending_box.is_some() {
        return None;
    }
    *data = current;
    Some(Some(before))
}

fn save_held_tick(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    state: PackagerState,
    data: &Data,
) -> bool {
    let Some(state) = state.id() else {
        return false;
    };
    let Some(current) = world.entity_snapshot(pos) else {
        return false;
    };
    same_held_tick_image(before, &current, state)
        && stock_replacement(&current, data)
            .is_some_and(|bytes| world.compare_entity(pos, &current, &bytes))
}

/// The released PackagerItemHandler exposes its held box only after the
/// outward animation has finished. Clear exactly that box on extraction.
pub(super) fn take_held_package(world: World<'_>, pos: Pos) -> Option<Value> {
    extract_package(world, pos, false, None)
}

pub(super) fn extract_package(
    world: World<'_>,
    pos: Pos,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    let before = world.entity_snapshot(pos)?;
    state(before.state)?;
    let mut data: Data = fastnbt::from_bytes(&before.nbt).ok()?;
    if data.animation_ticks != 0 {
        return None;
    }
    let item = data.held_box.take()?;
    if count(&item) != i32::from(crate::release_layouts::PACKAGER_SLOT_LIMIT)
        || !item_id(&item).is_some_and(package::is_package)
        || package::contents(&item).is_none()
        || accepts.is_some_and(|accepts| !accepts(&item))
    {
        return None;
    }
    let bytes = stock_replacement(&before, &data)?;
    if !simulate {
        if !world.compare_entity(pos, &before, &bytes) {
            return None;
        }
        let _ = world.update_comparator_output(pos);
    }
    Some(item)
}

pub(crate) fn extract_item(take: moddedmc_api::item_input::Take<'_>) -> Option<Vec<u8>> {
    if take.slot != 0 || read(take.world, take.position) != take.state {
        return None;
    }
    let expected = take
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    let accepts = |item: &Value| expected.as_ref().is_none_or(|expected| expected == item);
    let item = extract_package(
        take.world,
        take.position,
        expected.is_none(),
        Some(&accepts),
    )?;
    fastnbt::to_bytes(&item).ok()
}

/// Reserve each physical slot at most once, even for repeated order entries.
/// The emitted packages obey stack limits, nine slots, and bulky isolation.
fn allocate_stock(
    slots: &mut [(u32, Value)],
    remaining: &mut [(Value, i32)],
    max_count: impl Fn(&Value) -> Option<i32>,
) -> Option<(Vec<Debit>, Vec<Vec<Value>>)> {
    let mut debits = Vec::new();
    let mut boxes = Vec::new();
    let mut current = Vec::new();
    for (sample, needed) in remaining {
        for (slot, stack) in slots.iter_mut() {
            if *needed <= 0 {
                break;
            }
            if count(stack) <= 0 || !same_item(sample, stack, true) {
                continue;
            }
            let limit = max_count(stack)?;
            if limit <= 0 {
                return None;
            }
            let mut available = count(stack).min(*needed);
            let isolated = bulky(stack);
            while available > 0 {
                if isolated && !current.is_empty() {
                    boxes.push(std::mem::take(&mut current));
                }
                let moved = append(
                    &mut current,
                    &with_count(stack, available.min(limit)),
                    limit,
                );
                if moved == 0 {
                    if current.is_empty() {
                        return None;
                    }
                    boxes.push(std::mem::take(&mut current));
                    continue;
                }
                let debit = with_count(stack, moved);
                if let Some(previous) = debits.iter_mut().find(|d: &&mut Debit| d.slot == *slot) {
                    previous.item = with_count(&previous.item, count(&previous.item) + moved);
                } else {
                    debits.push(Debit {
                        slot: *slot,
                        item: debit,
                    });
                }
                *stack = with_count(stack, count(stack) - moved);
                *needed -= moved;
                available -= moved;
                if isolated {
                    boxes.push(std::mem::take(&mut current));
                }
                if boxes.len() >= 100 {
                    return None;
                }
            }
        }
    }
    if !current.is_empty() {
        boxes.push(current);
    }
    Some((debits, boxes))
}

/// Prepare the whole order before mutating inventories. This prevents
/// insufficient stock or a busy packager from debiting a partial strict order.
/// Rollback is in-process only, not a durable cross-chunk transaction.
pub(crate) struct StockRequest<'a> {
    pub(crate) items: &'a [(Value, i32)],
    pub(crate) address: &'a str,
    pub(crate) order_id: i32,
    pub(crate) order_context: &'a Value,
    pub(crate) allow_partial: bool,
    pub(crate) queue_limit: usize,
}

fn plan_stock(
    world: World<'_>,
    sources: &[Location],
    request: StockRequest<'_>,
) -> Option<Vec<StockPlan>> {
    let StockRequest {
        items: requests,
        address,
        order_id,
        order_context,
        allow_partial,
        queue_limit,
    } = request;
    if requests.is_empty()
        || requests
            .iter()
            .any(|(item, n)| *n <= 0 || item_id(item).is_none())
    {
        return None;
    }
    let stacks = STACKS.get()?;
    let mut remaining = requests.to_vec();
    let mut plans = Vec::new();
    let mut seen = HashSet::new();
    for source in sources {
        let planned = source.visit(world, |world, pos| {
            let Some(target_pos) = stock_target(world, pos) else {
                return Some(None);
            };
            let Some(identity) = stock_identity(world, pos) else {
                return Some(None);
            };
            if !seen.insert((source.dimension.clone(), identity)) {
                return Some(None);
            }
            let Some(s) = state(read(world, pos)) else {
                return Some(None);
            };
            let Some(container) = target(world, pos, s) else {
                return Some(None);
            };
            let Some(expected) = world.entity_snapshot(pos) else {
                return Some(None);
            };
            let Ok(before) = fastnbt::from_bytes::<Data>(&expected.nbt) else {
                return Some(None);
            };
            let Some(nslots) = container.slots() else {
                return Some(None);
            };
            let mut slots: Vec<_> = (0..nslots)
                .filter_map(|slot| {
                    let item: Value =
                        fastnbt::from_bytes(&container.extract(slot, 64, true)?).ok()?;
                    (count(&item) > 0).then_some((slot, item))
                })
                .collect();
            let (debits, boxes) = allocate_stock(&mut slots, &mut remaining, |item| {
                Some(stacks.info(&fastnbt::to_bytes(item).ok()?)?.max_count as i32)
            })?;
            if boxes.is_empty() {
                return Some(None);
            }
            if before.queued_exiting_packages.len() >= queue_limit {
                return None;
            }
            Some(Some(StockPlan {
                source: source.clone(),
                target: target_pos,
                identity,
                debits,
                boxes,
                after: before,
                expected,
            }))
        });
        let Some(plan) = planned?? else {
            continue;
        };
        plans.push(plan);
        if remaining.iter().all(|(_, n)| *n == 0) {
            break;
        }
    }
    let complete = remaining.iter().all(|(_, n)| *n == 0);
    if plans.is_empty() || (!complete && !allow_partial) || plans.len() >= 1000 {
        return None;
    }
    let last_link = plans.len() - 1;
    for (link, plan) in plans.iter_mut().enumerate() {
        let last_fragment = plan.boxes.len() - 1;
        for (fragment, items) in plan.boxes.iter().enumerate() {
            let mut item =
                if items.len() == 1 && item_id(&items[0]).is_some_and(package::is_package) {
                    items[0].clone()
                } else {
                    package::make_package(items, address)?
                };
            if package::set_address(&mut item, address).is_none()
                || package::set_order(
                    &mut item,
                    &crate::logistics_order::Order {
                        order_id,
                        link_index: link as i32,
                        is_final_link: complete && link == last_link,
                        fragment_index: fragment as i32,
                        is_final: fragment == last_fragment,
                        order_context: (link == 0 && fragment == 0).then(|| order_context.clone()),
                    },
                )
                .is_none()
                || fastnbt::to_bytes(&item)
                    .ok()
                    .and_then(|bytes| stacks.info(&bytes))
                    .is_none()
            {
                return None;
            }
            if plan.after.held_box.is_none()
                && plan.after.animation_ticks == 0
                && plan.after.pending_box.is_none()
            {
                plan.after.held_box = Some(item);
                plan.after.animation_inward = false;
                plan.after.animation_ticks = CYCLE;
            } else {
                plan.after.queued_exiting_packages.push_back(QueuedPackage {
                    item_stack: item,
                    count: 1,
                });
            }
        }
        stock_replacement(&plan.expected, &plan.after)?;
    }
    Some(plans)
}

pub(crate) fn request_stock(
    world: World<'_>,
    sources: &[Location],
    request: StockRequest<'_>,
) -> bool {
    request_stock_authorized(world, sources, request, || true, || {})
}

/// Charge an independently guarded payment only after every source debit
/// succeeded. If publication fails, compensate the payment only when every
/// published package was retracted and all source debits can be restored.
pub(crate) fn request_stock_authorized(
    world: World<'_>,
    sources: &[Location],
    request: StockRequest<'_>,
    authorize: impl FnOnce() -> bool,
    compensate: impl FnOnce(),
) -> bool {
    plan_stock(world, sources, request)
        .is_some_and(|plans| commit_stock(world, &plans, authorize, compensate))
}

pub(crate) fn request_groups(
    world: World<'_>,
    groups: Vec<(Vec<Location>, StockRequest<'_>)>,
) -> bool {
    let mut plans = Vec::new();
    let mut targets = HashSet::new();
    for (sources, request) in groups {
        let Some(group) = plan_stock(world, &sources, request) else {
            return false;
        };
        for plan in group {
            if !targets.insert((plan.source.dimension.clone(), plan.identity)) {
                return false;
            }
            plans.push(plan);
        }
    }
    !plans.is_empty() && commit_stock(world, &plans, || true, || {})
}

type StockRefund = (Location, Vec<Debit>);
static PENDING_REFUNDS: LazyLock<Mutex<Vec<StockRefund>>> = LazyLock::new(Mutex::default);
static HAS_PENDING_REFUNDS: AtomicBool = AtomicBool::new(false);

/// Keep an in-process refund until its original dimension/chunk is loaded.
/// This does not make a stock order crash-atomic across saved inventories.
fn refund_stock(origin: World<'_>, refunds: Vec<StockRefund>) {
    let mut pending = Vec::new();
    for (location, mut debits) in refunds {
        let _ = location.visit(origin, |world, pos| {
            if read(world, pos) == content::UNLOADED_STATE {
                return;
            }
            if let Some(container) = CONTAINERS.get().and_then(|c| c.at(world, pos, NO_FACE)) {
                restore(world, pos, &container, std::mem::take(&mut debits));
            } else if let Some(stacks) = STACKS.get() {
                debits.retain(|debit| {
                    let Ok(bytes) = fastnbt::to_bytes(&debit.item) else {
                        return true;
                    };
                    stacks
                        .spawn(
                            world,
                            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                            [0.; 3],
                            &bytes,
                        )
                        .is_none()
                });
            }
        });
        if !debits.is_empty() {
            pending.push((location, debits));
        }
    }
    if !pending.is_empty() {
        let mut all = PENDING_REFUNDS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.extend(pending);
        HAS_PENDING_REFUNDS.store(!all.is_empty(), Ordering::Release);
    }
}

pub(crate) fn retry_stock_refunds(world: World<'_>) {
    if !HAS_PENDING_REFUNDS.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let pending = {
        let mut all = PENDING_REFUNDS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut local = Vec::new();
        let mut i = 0;
        while i < all.len() {
            if all[i].0.dimension == dimension {
                local.push(all.swap_remove(i));
            } else {
                i += 1;
            }
        }
        HAS_PENDING_REFUNDS.store(!all.is_empty(), Ordering::Release);
        local
    };
    if !pending.is_empty() {
        refund_stock(world, pending);
    }
}

fn commit_stock(
    world: World<'_>,
    plans: &[StockPlan],
    authorize: impl FnOnce() -> bool,
    compensate: impl FnOnce(),
) -> bool {
    if STACKS.get().is_none() {
        return false;
    }
    // Establish a fresh stock baseline before removing ingredients. Later
    // arrivals must be compared with the debited stock, not the old order.
    let mut replacement = Vec::with_capacity(plans.len());
    for plan in plans {
        let valid = plan.source.visit(world, |world, pos| {
            let Some(current) = world.entity_snapshot(pos) else {
                return false;
            };
            if current.incarnation != plan.expected.incarnation
                || current.state != plan.expected.state
                || fastnbt::from_bytes::<Value>(&current.nbt).ok()
                    != fastnbt::from_bytes::<Value>(&plan.expected.nbt).ok()
                || stock_target(world, pos) != Some(plan.target)
                || stock_identity(world, pos) != Some(plan.identity)
            {
                return false;
            }
            let _ = crate::logistics_stock::sample_packager(world, pos);
            true
        });
        if valid != Some(true) {
            return false;
        }
        let Some(bytes) = stock_replacement(&plan.expected, &plan.after) else {
            return false;
        };
        replacement.push(bytes);
    }
    // Debit all sources first. On a mismatch, put back the actual extracted
    // stacks, not the originally requested values.
    let mut taken: Vec<StockRefund> = Vec::new();
    for plan in plans {
        let mut debits = Vec::new();
        let success = plan.source.visit(world, |world, pos| {
            if stock_target(world, pos) != Some(plan.target)
                || stock_identity(world, pos) != Some(plan.identity)
            {
                return false;
            }
            let Some(container) = state(read(world, pos)).and_then(|s| target(world, pos, s))
            else {
                return false;
            };
            for debit in &plan.debits {
                let Some(bytes) = container.extract(debit.slot, count(&debit.item) as u32, false)
                else {
                    return false;
                };
                let Ok(actual) = fastnbt::from_bytes::<Value>(&bytes) else {
                    let _ = container.insert(debit.slot, &bytes, false);
                    return false;
                };
                let exact =
                    count(&actual) == count(&debit.item) && same_item(&actual, &debit.item, true);
                debits.push(Debit {
                    slot: debit.slot,
                    item: actual,
                });
                if !exact {
                    return false;
                }
            }
            true
        });
        taken.push((plan.source.at(plan.target), debits));
        if success != Some(true) {
            refund_stock(world, taken);
            return false;
        }
    }
    if !authorize() {
        refund_stock(world, taken);
        return false;
    }
    let mut published: Vec<EntitySnapshot> = Vec::with_capacity(plans.len());
    for (index, plan) in plans.iter().enumerate() {
        if plan.source.visit(world, |world, pos| {
            world.compare_entity(pos, &plan.expected, &replacement[index])
        }) != Some(true)
        {
            // If a previously published output cannot be rolled back, retain
            // its debit rather than restoring a duplicate inventory.
            let mut undo = Vec::new();
            for (i, entry) in taken.into_iter().enumerate() {
                if i >= index
                    || published.get(i).is_some_and(|snapshot| {
                        plans[i].source.visit(world, |world, pos| {
                            world.compare_entity(pos, snapshot, &plans[i].expected.nbt)
                        }) == Some(true)
                    })
                {
                    undo.push(entry);
                }
            }
            let all_retracted = undo.len() == plans.len();
            refund_stock(world, undo);
            if all_retracted {
                compensate();
            }
            // A failed rollback can leave an already-published box in place.
            // Schedule reads of the final state for the affected machines.
            for previous in &plans[..published.len()] {
                let _ = previous
                    .source
                    .visit(world, |world, pos| world.update_comparator_output(pos));
            }
            return false;
        }
        published.push(EntitySnapshot {
            state: plan.expected.state,
            incarnation: plan.expected.incarnation,
            nbt: replacement[index].clone(),
        });
    }
    for plan in plans {
        let _ = plan.source.visit(world, |world, pos| {
            let _ = world.update_comparator_output(pos);
            crate::logistics_stock::sample_packager(world, pos)
        });
    }
    true
}

fn plan(container: &Container<'_>, repack: bool) -> Option<(Vec<Debit>, Vec<Value>)> {
    let stacks = STACKS.get()?;
    let mut items = Vec::new();
    let mut debits = Vec::new();
    for slot in 0..container.slots()? {
        let Some(bytes) = container.extract(slot, 64, true) else {
            continue;
        };
        let info = stacks.info(&bytes)?;
        let item: Value = fastnbt::from_bytes(&bytes).ok()?;
        if repack && !item_id(&item).is_some_and(package::is_package) {
            continue;
        }
        if repack && package::is_fragmented(&item) {
            continue;
        }
        if bulky(&item) && !items.is_empty() {
            continue;
        }
        let moved = append(&mut items, &item, info.max_count as i32);
        if moved == 0 {
            continue;
        }
        debits.push(Debit {
            slot,
            item: with_count(&item, moved),
        });
        if bulky(&item) {
            break;
        }
    }
    (!items.is_empty()).then_some((debits, items))
}

fn plan_repack(container: &Container<'_>) -> Option<(Vec<Debit>, Vec<Value>)> {
    let mut groups: HashMap<i32, Vec<Debit>> = HashMap::new();
    let mut sequence = Vec::new();
    for slot in 0..container.slots()? {
        let Some(bytes) = container.extract(slot, 1, true) else {
            continue;
        };
        let item: Value = fastnbt::from_bytes(&bytes).ok()?;
        if !item_id(&item).is_some_and(package::is_package) {
            continue;
        }
        if !package::is_fragmented(&item) {
            return Some((
                vec![Debit {
                    slot,
                    item: item.clone(),
                }],
                vec![item],
            ));
        }
        let Some(order) = package::order(&item) else {
            continue;
        };
        if !groups.contains_key(&order.order_id) {
            sequence.push(order.order_id);
        }
        groups
            .entry(order.order_id)
            .or_default()
            .push(Debit { slot, item });
    }
    let stacks = STACKS.get()?;
    for id in sequence {
        let debits = groups.remove(&id)?;
        let boxes: Vec<_> = debits.iter().map(|debit| debit.item.clone()).collect();
        if let Some(output) = crate::logistics_order::repack(&boxes, |stack| {
            let bytes = fastnbt::to_bytes(stack).ok()?;
            Some(stacks.info(&bytes)?.max_count as i32)
        }) {
            return Some((debits, output));
        }
    }
    None
}

// Return stacks withdrawn before an unsuccessful commit. In the normal serial
// world tick their original slots remain available. If another inventory writer
// took the room, preserve the remainder as a dropped item instead of deleting it.
fn restore(world: World<'_>, pos: Pos, container: &Container<'_>, taken: Vec<Debit>) {
    for debit in taken {
        let Ok(bytes) = fastnbt::to_bytes(&debit.item) else {
            continue;
        };
        let remainder = container.insert(debit.slot, &bytes, false).unwrap_or(bytes);
        if remainder.is_empty() {
            continue;
        }
        let remainder = container
            .insert_stacked(&remainder, false)
            .unwrap_or(remainder);
        if !remainder.is_empty()
            && let Some(stacks) = STACKS.get()
        {
            let _ = stacks.spawn(
                world,
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ],
                [0.; 3],
                &remainder,
            );
        }
    }
}

fn send(world: World<'_>, pos: Pos, state: PackagerState, data: &mut Data) -> bool {
    let Some(container) = target(world, pos, state) else {
        return false;
    };
    let Some((debits, items)) = (if state.repack {
        plan_repack(&container)
    } else {
        plan(&container, false)
    }) else {
        return false;
    };
    let mut boxes = if state.repack
        || (items.len() == 1 && item_id(&items[0]).is_some_and(package::is_package))
    {
        items
    } else {
        let Some(item) = package::make_package(&items, &data.sign_address) else {
            return false;
        };
        vec![item]
    };
    for item in &mut boxes {
        if (!state.repack || !data.sign_address.trim().is_empty())
            && package::set_address(item, &data.sign_address).is_none()
        {
            return false;
        }
    }
    let Some(stacks) = STACKS.get() else {
        return false;
    };
    if boxes.iter().any(|item| {
        fastnbt::to_bytes(item)
            .ok()
            .and_then(|bytes| stacks.info(&bytes))
            .is_none()
    }) {
        return false;
    }
    let mut next = data.clone();
    let mut boxes = boxes.into_iter();
    next.held_box = boxes.next();
    next.queued_exiting_packages
        .extend(boxes.map(|item_stack| QueuedPackage {
            item_stack,
            count: 1,
        }));
    next.animation_inward = false;
    next.animation_ticks = CYCLE;
    if fastnbt::to_bytes(&next).map_or(true, |bytes| bytes.len() > 60_000) {
        return false;
    }
    let mut taken = Vec::new();
    for debit in debits {
        let Some(bytes) = container.extract(debit.slot, count(&debit.item) as u32, false) else {
            restore(world, pos, &container, taken);
            return false;
        };
        let Ok(actual) = fastnbt::from_bytes::<Value>(&bytes) else {
            // Host output is saved NBT; put back an undecodable result verbatim.
            let _ = container.insert(debit.slot, &bytes, false);
            restore(world, pos, &container, taken);
            return false;
        };
        let exact = count(&actual) == count(&debit.item) && same_item(&actual, &debit.item, true);
        taken.push(Debit {
            slot: debit.slot,
            item: actual,
        });
        if !exact {
            restore(world, pos, &container, taken);
            return false;
        }
    }
    if save(world, pos, &next) {
        *data = next;
        return true;
    }
    restore(world, pos, &container, taken);
    false
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_LOADED.load(Ordering::Acquire) {
        return;
    }
    let positions = {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let worlds = loaded.get_or_insert_with(HashMap::new);
        let positions = if let Some(existing) = worlds.get_mut(&world.id()) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            worlds.entry(world.id()).or_default()
        };
        for event in events {
            if event.reason == content::UNLOADED || state(event.state).is_none() {
                if positions.remove(&event.position) {
                    visual::remove(world, event.position);
                }
            } else {
                positions.insert(event.position);
            }
        }
        let empty = positions.is_empty();
        if empty {
            worlds.remove(&world.id());
        }
        HAS_LOADED.store(!worlds.is_empty(), Ordering::Release);
        if empty {
            return;
        }
        worlds[&world.id()].iter().copied().collect::<Vec<_>>()
    };
    for pos in positions {
        let Some(mut state) = state(read(world, pos)) else {
            visual::remove(world, pos);
            continue;
        };
        let Some(mut data) = load(world, pos) else {
            visual::remove(world, pos);
            continue;
        };
        // This branch cannot send a new package or deliver a pending input.
        let Some(held_before) = held_tick_preimage(world, pos, state, &mut data) else {
            continue;
        };
        let mut previous_signal = signal(&data);
        if data.pending_box.is_some() && !deliver_pending(world, pos, state, &mut data) {
            continue;
        }
        let power = world.has_neighbor_signal(pos);
        let mut changed = false;
        let rising = power && !state.powered;
        let linked = !state.repack && crate::logistics_stock::has_link(world, pos);
        if power != state.powered || linked != state.linked {
            state.powered = power;
            state.linked = linked;
            if let Some(id) = state.id() {
                world.write(&[BlockUpdate {
                    position: pos,
                    state: id,
                    flags: content::UPDATE_CLIENTS,
                }]);
            }
        }
        let animation_before = (data.animation_ticks, data.animation_inward);
        if data.animation_ticks > 0 {
            data.animation_ticks -= 1;
            if data.animation_ticks == 0 {
                data.inserted_box = None;
            }
            changed = true;
        }
        if data.button_cooldown > 0 {
            data.button_cooldown -= 1;
            changed = true;
        }
        if data.active != power {
            data.active = power;
            changed = true;
        }
        if data.animation_ticks == 0
            && data.held_box.is_none()
            && data.pending_box.is_none()
            && let Some(first) = data.queued_exiting_packages.front_mut()
        {
            data.held_box = Some(first.item_stack.clone());
            first.count -= 1;
            if first.count <= 0 {
                data.queued_exiting_packages.pop_front();
            }
            data.animation_inward = false;
            data.animation_ticks = CYCLE;
            changed = true;
        }
        if power
            && !state.linked
            && (rising || time.is_multiple_of(10))
            && data.animation_ticks == 0
            && data.button_cooldown == 0
            && data.held_box.is_none()
            && data.pending_box.is_none()
        {
            update_address(world, pos, &mut data);
            if send(world, pos, state, &mut data) {
                changed = true;
                if previous_signal != signal(&data) {
                    let _ = world.update_comparator_output(pos);
                    previous_signal = signal(&data);
                }
            }
            if rising {
                data.button_cooldown = BUTTON_COOLDOWN;
                changed = true;
            }
        }
        if changed {
            let saved = if let Some(before) = &held_before {
                save_held_tick(world, pos, before, state, &data)
            } else {
                save(world, pos, &data)
            };
            if saved {
                if previous_signal != signal(&data) {
                    let _ = world.update_comparator_output(pos);
                }
                visual::sound(world, pos, animation_before.0, animation_before.1);
            } else if let Some(committed) = load(world, pos) {
                data = committed;
            } else {
                visual::remove(world, pos);
                continue;
            }
        }
        visual::update(world, pos, state, &data, time);
    }
}

/// Remove only the exact held stack from the loaded complete cell image.
/// Leave every other saved field, including any independently owned rows,
/// unchanged. Both the ordinary journal and legacy callback use this fence.
fn held_box_edit(before: &EntitySnapshot, item: &Value) -> Option<Vec<u8>> {
    let data: Data = fastnbt::from_bytes(&before.nbt).ok()?;
    if data.animation_ticks != 0 || data.held_box.as_ref() != Some(item) {
        return None;
    }
    let mut fields: crate::filtering::Compound = fastnbt::from_bytes(&before.nbt).ok()?;
    if fields.get("HeldBox") != Some(item) {
        return None;
    }
    fields.remove("HeldBox")?;
    let bytes = fastnbt::to_bytes(&fields).ok()?;
    (bytes.len() <= 60_000).then_some(bytes)
}

fn pickup_ordinary_package(
    context: &UseBlock<'_>,
    player: moddedmc_api::entities::Entity<'_>,
) -> BlockUseResult {
    let (world, pos) = (context.world, context.position);
    let Some(before) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if before.state != context.state {
        return BlockUseResult::Consume;
    }
    let Ok(data) = fastnbt::from_bytes::<Data>(&before.nbt) else {
        return BlockUseResult::Consume;
    };
    let Some(item) = data.held_box.as_ref() else {
        return BlockUseResult::Success;
    };
    if data.animation_ticks != 0 {
        return BlockUseResult::Success;
    }
    if data.pending_box.is_some()
        || count(item) != i32::from(crate::release_layouts::PACKAGER_SLOT_LIMIT)
        || !item_id(item).is_some_and(package::is_package)
        || package::contents(item).is_none()
    {
        return BlockUseResult::Consume;
    }
    let Some(replacement) = held_box_edit(&before, item) else {
        return BlockUseResult::Consume;
    };
    if !crate::manual_machine_pickup::give(world, pos, player, &before, &replacement, item) {
        return BlockUseResult::Consume;
    }
    let _ = world.update_comparator_output(pos);
    if let (Some(effects), Some(player)) = (crate::EFFECTS.get(), player.as_player())
        && let Some(random) = world.random_float()
    {
        let at = player.position();
        let center = [at.x, at.y, at.z].map(|p| p.floor() + 0.5);
        effects.play_sound(
            world,
            center,
            "minecraft:entity.item.pickup",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.2,
            1.0 + random,
        );
    }
    BlockUseResult::Success
}

fn ordinary_stock_attachment(state: PackagerState, item: &Value, physical_count: u32) -> bool {
    !state.repack
        && !state.linked
        && physical_count > 0
        && item_id(item) == Some(crate::logistics_stock::LINK)
        && u32::try_from(count(item)).ok() == Some(physical_count)
}

#[test]
fn unlinked_packager_admits_only_the_real_stock_link_attachment_offer() {
    let state = PackagerState { repack: false, facing: 3, linked: false, powered: false };
    let link = fastnbt::nbt!({"id": "create:stock_link", "count": 1_i32,
        "components": {"minecraft:custom_data": {"Attachment": 7_i32}}});
    let other = fastnbt::nbt!({"id": "create:factory_gauge", "count": 1_i32});
    assert!(ordinary_stock_attachment(state, &link, 1));
    assert!(!ordinary_stock_attachment(PackagerState { linked: true, ..state }, &link, 1));
    assert!(!ordinary_stock_attachment(PackagerState { repack: true, ..state }, &link, 1));
    assert!(!ordinary_stock_attachment(state, &link, 0));
    assert!(!ordinary_stock_attachment(state, &link, 2));
    assert!(!ordinary_stock_attachment(state, &other, 1));
}

pub(crate) fn use_block(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let state = state(context.state)?;
    let data = load(context.world, context.position)?;
    let held = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    // The release leaves the first Stock Link to its ordinary held-item
    // placement. The Host's default block callback lends an empty scratch
    // stack even when the actual selected slot still holds this item. Skip
    // that unrelated empty retrieval path only for the genuine staged offer.
    if context.with_item
        && context.main_hand
        && !context.creative
        && !context.sneaking
        && context.player.is_some_and(|player| {
            player.may_build()
                && !player.is_simulated_player()
                && player.player_selected_slot().is_some_and(|slot| slot <= 8)
        })
        && held.as_ref().is_some_and(|item| {
            ordinary_stock_attachment(state, item, context.stack.count())
        })
    {
        return Some(if context.world.entity_snapshot(context.position).is_some_and(|snapshot| {
            snapshot.state == context.state
                && snapshot.incarnation != 0
                && fastnbt::from_bytes::<Data>(&snapshot.nbt).is_ok()
        }) {
            BlockUseResult::Pass
        } else {
            BlockUseResult::Consume
        });
    }
    if held.as_ref().and_then(item_id).is_some_and(|id| {
        matches!(
            id,
            crate::WRENCH
                | "create:factory_gauge"
                | "create:stock_link"
                | "create:package_frogport"
        )
    }) {
        return None;
    }
    if context.main_hand
        && !context.creative
        && !context.sneaking
        && held.is_none()
        && context.stack.count() == 0
        && let Some(player) = context.player
        && !player.is_simulated_player()
        && player.may_build()
    {
        if context.with_item && data.held_box.is_some() && data.animation_ticks == 0 {
            // An ordinary empty native item callback is still staged. Delegate
            // only a settled held output to the real default callback.
            return Some(BlockUseResult::TryEmptyHand);
        }
        if !context.with_item {
            match crate::manual_machine_pickup::selected_empty(player) {
                Some(true) => return Some(pickup_ordinary_package(context, player)),
                Some(false) => {} // Other default interactions keep their old behavior.
                None => return Some(BlockUseResult::Consume),
            }
        }
    }
    let Some(item) = data.held_box.as_ref() else {
        if let Some(item) = held
            && receive(context.world, context.position, state, item, false)
        {
            context.stack.shrink(1);
        }
        return Some(BlockUseResult::Success);
    };
    if data.animation_ticks != 0 {
        return Some(BlockUseResult::Success);
    }
    let Ok(bytes) = fastnbt::to_bytes(item) else {
        return Some(BlockUseResult::Fail);
    };
    // Preserve the existing payout path for other hand/mode combinations,
    // but a concurrent ordinary journal may already own and retire this box.
    let Some(before) = context.world.entity_snapshot(context.position) else {
        return Some(BlockUseResult::Fail);
    };
    if before.state != context.state {
        return Some(BlockUseResult::Fail);
    }
    let Some(replacement) = held_box_edit(&before, item) else {
        return Some(BlockUseResult::Fail);
    };
    if !context.world.compare_entity(context.position, &before, &replacement) {
        return Some(BlockUseResult::Fail);
    }
    // Empty stacks can be represented by air with a nonzero raw count.
    // Use the actual serialized hand rather than the count alone.
    let delivered = if context.with_item && held.is_none() {
        context.stack.write(&bytes)
    } else {
        context.give(&bytes)
    };
    if !delivered {
        if !crate::manual_machine_pickup::next_snapshot(
            context.world,
            context.position,
            &before,
            &replacement,
        )
        .is_some_and(|current| {
            context.world.compare_entity(context.position, &current, &before.nbt)
        }) {
            let _ = context.world.update_comparator_output(context.position);
        }
        return Some(BlockUseResult::Fail);
    }
    let _ = context.world.update_comparator_output(context.position);
    Some(BlockUseResult::Success)
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED
        || state(event.previous).is_none()
        || state(event.state).is_some()
    {
        return;
    }
    let Some(data) = load(world, event.position) else {
        return;
    };
    let Some(stacks) = STACKS.get() else {
        return;
    };
    for item in
        [data.held_box, data.pending_box]
            .into_iter()
            .flatten()
            .chain(data.queued_exiting_packages.into_iter().flat_map(|entry| {
                std::iter::repeat_n(entry.item_stack, entry.count.max(0) as usize)
            }))
    {
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let p = event.position;
            let _ = stacks.spawn(
                world,
                [
                    f64::from(p.x) + 0.5,
                    f64::from(p.y) + 0.5,
                    f64::from(p.z) + 0.5,
                ],
                [0.; 3],
                &bytes,
            );
        }
    }
}

#[cfg(test)]
mod manual_package_pickup_tests {
    use super::*;

    fn snapshot(fields: &crate::filtering::Compound, state: u32, incarnation: u64) -> EntitySnapshot {
        EntitySnapshot {
            state,
            incarnation,
            nbt: fastnbt::to_bytes(fields).unwrap(),
        }
    }

    #[test]
    fn held_edit_preserves_exact_other_fields_and_rejects_busy_or_changed_output() {
        let item = fastnbt::nbt!({
            "id": "create:cardboard_package_12x12", "count": 1_i32,
            "components": {"minecraft:custom_data": {"create:package": {"package_address": "Depot"}}}
        });
        let mut data = Data {
            held_box: Some(item.clone()),
            queued_exiting_packages: VecDeque::from([QueuedPackage {
                item_stack: fastnbt::nbt!({"id":"create:cardboard_package_10x8", "count":1_i32}),
                count: 1,
            }]),
            ..Data::default()
        };
        let mut fields: crate::filtering::Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        fields.insert("Unrelated".into(), Value::Long(29));
        let before = snapshot(&fields, 7, 19);
        let replacement = held_box_edit(&before, &item).unwrap();
        let mut expected = fields.clone();
        expected.remove("HeldBox");
        let after: crate::filtering::Compound = fastnbt::from_bytes(&replacement).unwrap();
        assert_eq!(after, expected);
        assert!(held_box_edit(
            &before,
            &fastnbt::nbt!({"id":"create:cardboard_package_12x12", "count":1_i32})
        ).is_none());
        data.animation_ticks = 1;
        let busy: crate::filtering::Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        assert!(held_box_edit(&snapshot(&busy, 7, 19), &item).is_none());
        let transitioned = snapshot(&fields, 8, 19);
        assert!(same_held_tick_image(&before, &transitioned, 8));
        assert!(!same_held_tick_image(&before, &transitioned, 7));
        assert!(!same_held_tick_image(&before, &snapshot(&expected, 8, 19), 8));
        assert!(!same_held_tick_image(&before, &snapshot(&fields, 8, 20), 8));
        fields.insert("Unrelated".into(), Value::Long(30));
        assert!(!same_held_tick_image(&before, &snapshot(&fields, 8, 19), 8));
    }
}
