//! Create 6.0.10's Redstone Link and `RedstoneLinkNetworkHandler`.

use rustc_hash::FxHashMap;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State,
        World,
    },
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    DIRECTIONS, EFFECTS, StateIds, WRENCH,
    belt_inventory::{self, TransportedItemStack, with_count},
    belt_tunnel::{read, shift},
    directed_detector::orientation,
    filtering,
    linked_controller::Key,
    processing_recipes::item_id,
    steam_engine::{compose, spin},
};

pub(crate) const ID: &str = "create:redstone_link";
const LINKED_CONTROLLER: &str = "create:linked_controller";
const UP: u8 = 1;
/// `RedstoneLinkFrequencySlot.getScale()` over `ValueBoxTransform.Dual.testHit`'s 3.5.
const SLOT_RADIUS: f32 = 0.4975 / 3.5;
/// `RedstoneLinkFrequencySlot` places both slots 3.01 px in front of the attached side.
const SLOT_DEPTH: f32 = 3.01 / 16.0;
const SLOT_HIGH: f32 = 10.5 / 16.0;
const SLOT_LOW: f32 = 5.5 / 16.0;
const FREQUENCY_SCALE: f32 = 0.24;
/// Blockstate rotations from the release `redstone_link.json`, by facing.
const ROTATIONS: [(i16, i16); 6] = [
    (180, 180),
    (0, 180),
    (270, 180),
    (270, 0),
    (270, 90),
    (270, 270),
];
/// `AllShapes.REDSTONE_BRIDGE`, by facing.
const SHAPES: [ShapeBox; 6] = [
    ShapeBox {
        min: [2, 13, 2],
        max: [14, 17, 14],
    },
    ShapeBox {
        min: [2, -1, 2],
        max: [14, 3, 14],
    },
    ShapeBox {
        min: [3, 1, 13],
        max: [13, 15, 17],
    },
    ShapeBox {
        min: [3, 1, -1],
        max: [13, 15, 3],
    },
    ShapeBox {
        min: [13, 1, 3],
        max: [17, 15, 13],
    },
    ShapeBox {
        min: [-1, 1, 3],
        max: [3, 15, 13],
    },
];

/// Received strength by world and receiver position, read by redstone queries while the
/// world's kinetics are locked.
static RECEIVED: Mutex<Option<HashMap<(usize, Pos), u8>>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LinkState {
    pub(crate) facing: u8,
    pub(crate) powered: bool,
    pub(crate) receiver: bool,
}

impl LinkState {
    fn all() -> impl Iterator<Item = Self> {
        (0..6).flat_map(|facing| {
            [false, true].into_iter().flat_map(move |powered| {
                [false, true].map(|receiver| Self {
                    facing,
                    powered,
                    receiver,
                })
            })
        })
    }

    fn properties(self) -> String {
        format!(
            "facing={},powered={},receiver={}",
            DIRECTIONS[usize::from(self.facing)],
            self.powered,
            self.receiver
        )
    }

    fn id(self, states: &StateIds) -> Option<u32> {
        states.lookup(&format!("{ID}[{}]", self.properties()))
    }

    fn model(self) -> String {
        format!(
            "create:block/redstone_link/{}{}{}",
            if self.receiver {
                "receiver"
            } else {
                "transmitter"
            },
            if self.facing >= 2 { "_vertical" } else { "" },
            if self.powered { "_powered" } else { "" }
        )
    }

    const fn attached(self) -> u8 {
        self.facing ^ 1
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = LinkState::all()
        .map(|state| (state, state.properties(), state.model()))
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(state, properties, model)| {
            let (x, y) = ROTATIONS[usize::from(state.facing)];
            // Drawn as a display so all 24 states share the display-only carrier.
            State {
                properties,
                physical: "minecraft:stripped_spruce_wood",
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                // Undo the Java item display's final Y half-turn before the blockstate rotation.
                orientation: compose(orientation(x, y), spin(1, std::f32::consts::PI)),
                shape: std::slice::from_ref(&SHAPES[usize::from(state.facing)]),
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Redstone Link",
            entity: ID,
            item_model: "create:item/redstone_link",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:stripped_spruce_wood",
            hardness: None,
            map_color: Some("terracotta_brown"),
        },
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for state in LinkState::all() {
        states.add(content, ID, &state.properties(), None);
        if let Some(id) = state.id(states) {
            states.links.insert(id, state);
        }
    }
}

/// `RedstoneLinkBlock.getStateForPlacement`: facing the clicked face. `Placement::face` points
/// toward the clicked block.
pub(crate) fn place(args: &Placement<'_>, states: &StateIds) -> Option<u32> {
    LinkState {
        facing: args.face ^ 1,
        powered: false,
        receiver: false,
    }
    .id(states)
}

/// `isSignalSource() && canConnectRedstone(side)`.
pub(crate) const fn connects(state: LinkState) -> bool {
    state.powered && state.receiver
}

/// `RedstoneLinkBlock.getSignal` and `getDirectSignal`.
pub(crate) fn signal(state: LinkState, query: &RedstoneQuery<'_>) -> u8 {
    if !state.receiver || (query.direct && query.direction != state.facing) {
        return 0;
    }
    lock_received()
        .as_ref()
        .and_then(|received| received.get(&(query.world.id(), query.position)))
        .copied()
        .unwrap_or(0)
}

fn lock_received() -> std::sync::MutexGuard<'static, Option<HashMap<(usize, Pos), u8>>> {
    RECEIVED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_received(world: World<'_>, pos: Pos, strength: Option<u8>) {
    let mut received = lock_received();
    let map = received.get_or_insert_with(HashMap::new);
    match strength {
        Some(strength) if strength > 0 => {
            map.insert((world.id(), pos), strength);
        }
        _ => {
            map.remove(&(world.id(), pos));
        }
    }
}

fn empty_stack() -> Value {
    Value::Compound(HashMap::default())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Data {
    transmitter: bool,
    receive: i32,
    received_changed: bool,
    transmit: i32,
    frequency_first: Value,
    frequency_last: Value,
    last_known_position: i64,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            transmitter: true,
            receive: 0,
            received_changed: false,
            transmit: 0,
            frequency_first: empty_stack(),
            frequency_last: empty_stack(),
            last_known_position: 0,
        }
    }
}

/// Virtual contraptions do not join the wireless network. Preserve the live
/// frequency pair and mode, but never transport an old world's signal.
pub(crate) fn capture_mounted(
    world: World<'_>,
    pos: Pos,
    links: &FxHashMap<Pos, Link>,
) -> Option<HashMap<String, Value>> {
    let mut data = if let Some(link) = links.get(&pos) {
        link.data.clone()
    } else {
        fastnbt::from_bytes(&world.entity(pos)?).ok()?
    };
    data.receive = 0;
    data.transmit = 0;
    data.received_changed = false;
    fastnbt::from_bytes(&fastnbt::to_bytes(&data).ok()?).ok()
}

/// `RedstoneLinkNetworkHandler.Frequency`: the item and its dye color.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Frequency(Option<String>, i32);

impl Frequency {
    pub(crate) fn sample(&self) -> moddedmc_api::services::create_wireless_inputs::FrequencySample {
        moddedmc_api::services::create_wireless_inputs::FrequencySample {
            item: self.0.clone(),
            dye: self.1,
        }
    }

    pub(crate) fn from_sample(
        sample: &moddedmc_api::services::create_wireless_inputs::FrequencySample,
    ) -> Self {
        Self(sample.item.clone(), sample.dye)
    }

    pub(crate) fn of(stack: &Value) -> Self {
        let color = filtering::compound(stack)
            .and_then(|fields| filtering::compound(fields.get("components")?))
            .and_then(|parts| parts.get("minecraft:dyed_color"))
            .and_then(|color| match color {
                Value::Int(rgb) => Some(*rgb),
                Value::Compound(fields) => match fields.get("rgb") {
                    Some(Value::Int(rgb)) => Some(*rgb),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or(-1);
        Self(item_id(stack).map(str::to_owned), color)
    }
}

pub(crate) struct Link {
    data: Data,
    key: (Frequency, Frequency),
    displays: [Option<TransportedItemStack>; 2],
    dirty: bool,
}

impl Link {
    pub(crate) fn clipboard_frequencies(&self) -> [Value; 2] {
        [
            self.data.frequency_first.clone(),
            self.data.frequency_last.clone(),
        ]
    }
    fn load(world: World<'_>, pos: Pos, state: LinkState) -> Self {
        let mut data = world
            .entity(pos)
            .as_deref()
            .and_then(|bytes| fastnbt::from_bytes::<Data>(bytes).ok())
            .unwrap_or_default();
        data.receive = data.receive.clamp(0, 15);
        data.transmit = data.transmit.clamp(0, 15);
        data.transmitter = !state.receiver;
        let key = (
            Frequency::of(&data.frequency_first),
            Frequency::of(&data.frequency_last),
        );
        Self {
            data,
            key,
            displays: [None, None],
            dirty: true,
        }
    }

    const fn transmitted(&self) -> i32 {
        if self.data.transmitter {
            self.data.transmit
        } else {
            0
        }
    }

    fn set_frequency(&mut self, first: bool, stack: Option<&Value>) -> bool {
        let stack = stack.map_or_else(empty_stack, |stack| with_count(stack, 1));
        let slot = if first {
            &mut self.data.frequency_first
        } else {
            &mut self.data.frequency_last
        };
        if *slot == stack {
            return false;
        }
        *slot = stack;
        self.key = (
            Frequency::of(&self.data.frequency_first),
            Frequency::of(&self.data.frequency_last),
        );
        self.dirty = true;
        true
    }

    fn remove_displays(&mut self, world: World<'_>) {
        for display in self.displays.iter_mut().filter_map(Option::take) {
            belt_inventory::remove_display(world, &display);
        }
    }
}

/// `Vec3i.closerThan(other, linkRange)`.
fn within_range(a: Pos, b: Pos) -> bool {
    within_range_with(a, b, crate::server_settings::link_range())
}

fn within_range_with(a: Pos, b: Pos, range: i32) -> bool {
    let range = i128::from(range);
    let [dx, dy, dz] = [
        i128::from(a.x) - i128::from(b.x),
        i128::from(a.y) - i128::from(b.y),
        i128::from(a.z) - i128::from(b.z),
    ];
    if [dx, dy, dz].into_iter().any(|d| d.abs() >= range) {
        return false;
    }
    dx * dx + dy * dy + dz * dz < range * range
}

/// Observe multiple receiver frequencies at a moving actor in one network scan.
pub(crate) fn strengths<const N: usize>(
    world: World<'_>,
    links: &FxHashMap<Pos, Link>,
    actor: Pos,
    keys: &[(Frequency, Frequency); N],
) -> [u8; N] {
    let mut result = crate::linked_controller::with_inputs(world, |inputs| {
        observed_strengths(links, inputs, actor, keys)
    });
    for (strength, key) in result.iter_mut().zip(keys) {
        *strength = (*strength).max(crate::trains::schedule_signal::power_in(
            world,
            key,
            |position| within_range(actor, position),
        ));
    }
    result
}

fn observed_strengths<const N: usize>(
    links: &FxHashMap<Pos, Link>,
    inputs: &crate::linked_controller::Inputs,
    actor: Pos,
    keys: &[(Frequency, Frequency); N],
) -> [u8; N] {
    let mut result = [0; N];
    for (pos, link) in links {
        let power = link.transmitted().clamp(0, 15) as u8;
        if power == 0 || !within_range(actor, *pos) {
            continue;
        }
        for (index, key) in keys.iter().enumerate() {
            if link.key == *key {
                result[index] = result[index].max(power);
            }
        }
    }
    for entry in inputs.active() {
        if within_range(actor, entry.position) {
            for (index, key) in keys.iter().enumerate() {
                if entry.key == *key {
                    result[index] = 15;
                }
            }
        }
    }
    result
}

// Station waits run with the world map locked. Index the transmitting blocks
// as they join, change frequency or power, and leave the loaded networks.
static TRANSMITTING: LazyLock<Mutex<HashMap<(usize, Pos), Key>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// RedstoneLinkNetworkHandler.hasAnyLoadedPower ignores distance and dimension.
pub(crate) fn any_loaded_power(world: World<'_>, key: &Key) -> bool {
    let powered = TRANSMITTING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|active| active == key);
    powered
        || crate::linked_controller::any_pressed(key)
        || crate::trains::schedule_signal::any(world, key)
}

/// `RedstoneLinkNetworkHandler.updateNetworkOf`, with `actor` already added or removed.
pub(crate) fn update_network(
    world: World<'_>,
    links: &mut FxHashMap<Pos, Link>,
    actor: Pos,
    key: &(Frequency, Frequency),
) {
    {
        let mut active = TRANSMITTING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(link) = links.get(&actor).filter(|link| link.transmitted() > 0) {
            active.insert((world.id(), actor), link.key.clone());
        } else {
            active.remove(&(world.id(), actor));
        }
    }
    let manual = crate::linked_controller::with_inputs(world, |inputs| {
        inputs
            .active()
            .any(|entry| entry.key == *key && within_range(actor, entry.position))
    });
    let power = if manual {
        15
    } else {
        links
            .iter()
            .filter(|(pos, link)| link.key == *key && within_range(actor, **pos))
            .map(|(_, link)| link.transmitted())
            .max()
            .unwrap_or(0)
            .min(15)
    };
    let power = power.max(i32::from(crate::trains::schedule_signal::power_in(
        world,
        key,
        |position| within_range(actor, position),
    )));
    for (&pos, link) in links.iter_mut() {
        if link.key != *key || link.data.transmitter || !within_range(actor, pos) {
            continue;
        }
        if link.data.receive != power {
            link.data.receive = power;
            link.data.received_changed = true;
            link.dirty = true;
            set_received(world, pos, u8::try_from(power).ok());
        }
    }
}

/// `RedstoneLinkBlock.getPower`, including the dust-shaped query on every unattached side.
fn input_power(world: World<'_>, pos: Pos, state: LinkState) -> i32 {
    let mut power = 0;
    for direction in 0..6 {
        power = power.max(world.signal(shift(pos, direction), direction));
    }
    for direction in (0..6).filter(|&direction| direction != state.attached()) {
        power = power.max(world.signal(shift(pos, direction), UP));
    }
    i32::from(power)
}

fn write(world: World<'_>, states: &StateIds, pos: Pos, state: LinkState, flags: u8) {
    if let Some(id) = state.id(states) {
        world.write(&[BlockUpdate {
            position: pos,
            state: id,
            flags,
        }]);
    }
}

/// `RedstoneLinkBlock.updateTransmittedSignal`.
fn update_transmitted(
    world: World<'_>,
    states: &StateIds,
    links: &mut FxHashMap<Pos, Link>,
    pos: Pos,
    state: LinkState,
) {
    if let Some(power) = sample_transmission(world, states, pos, state)
        && links
            .get(&pos)
            .is_some_and(|link| link.data.transmit != power)
    {
        transmit(world, links, pos, power);
    }
}

fn sample_transmission(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    state: LinkState,
) -> Option<i32> {
    if state.receiver {
        return None;
    }
    let panel_power = crate::logistics_factory::support_power(world, pos)?;
    let power = input_power(world, pos, state).max(panel_power);
    if state.powered != (power > 0) {
        write(
            world,
            states,
            pos,
            LinkState {
                powered: power > 0,
                ..state
            },
            content::UPDATE_CLIENTS,
        );
    }
    Some(power)
}

/// `RedstoneLinkBlockEntity.transmit`.
fn transmit(world: World<'_>, links: &mut FxHashMap<Pos, Link>, pos: Pos, power: i32) {
    let Some(link) = links.get_mut(&pos) else {
        return;
    };
    if link.data.transmit != power {
        link.data.transmit = power;
        link.dirty = true;
    }
    let key = link.key.clone();
    update_network(world, links, pos, &key);
}

/// `RedstoneLinkBlockEntity.updateSelfAndAttached`.
fn update_self_and_attached(world: World<'_>, pos: Pos, state: LinkState) {
    world.update_neighbors(pos);
    world.update_neighbors(shift(pos, state.attached()));
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    links: &mut FxHashMap<Pos, Link>,
    event: &ContentEvent,
) {
    let pos = event.position;
    // Events arrive a tick late; act on the live state so a stale one is never written back.
    let live = (event.reason != content::UNLOADED)
        .then(|| states.links.get(&read(world, pos)).copied())
        .flatten();
    // A move can replace a link with another link at the same position before
    // the queued events are processed. Re-read the restored entity, not the
    // old in-memory frequency pair or received strength.
    let moved = event.reason == content::MOVED_STATE_CHANGED
        && (states.links.contains_key(&event.previous) || states.links.contains_key(&event.state));
    if moved
        && live.is_some()
        && let Some(mut link) = links.remove(&pos)
    {
        link.remove_displays(world);
        set_received(world, pos, None);
        update_network(world, links, pos, &link.key);
    }
    match live {
        Some(state) => {
            if let Entry::Vacant(entry) = links.entry(pos) {
                let link = entry.insert(Link::load(world, pos, state));
                set_received(
                    world,
                    pos,
                    (!link.data.transmitter)
                        .then(|| u8::try_from(link.data.receive).ok())
                        .flatten(),
                );
                // A save can land between a source change and the queued neighbor
                // tick. Sample before joining so receivers never see that stale pulse.
                if let Some(power) = sample_transmission(world, states, pos, state) {
                    link.data.transmit = power;
                }
                let key = link.key.clone();
                update_network(world, links, pos, &key);
            }
            if event.reason == content::NEIGHBOR_CHANGED {
                neighbor_changed(world, states, links, pos, state);
            }
        }
        _ => {
            let Some(mut link) = links.remove(&pos) else {
                return;
            };
            link.remove_displays(world);
            set_received(world, pos, None);
            update_network(world, links, pos, &link.key);
            if event.reason != content::UNLOADED
                && let Some(&previous) = states
                    .links
                    .get(&event.previous)
                    .or_else(|| states.links.get(&event.state))
            {
                update_self_and_attached(world, pos, previous);
            }
        }
    }
}

/// `RedstoneLinkBlock.neighborChanged` followed by its scheduled `tick`.
fn neighbor_changed(
    world: World<'_>,
    states: &StateIds,
    links: &mut FxHashMap<Pos, Link>,
    pos: Pos,
    state: LinkState,
) {
    let support = read(world, shift(pos, state.attached()));
    if support != content::UNLOADED_STATE && states.replaceable.contains(&support) {
        world.destroy(pos, true);
        return;
    }
    update_transmitted(world, states, links, pos, state);
    if !state.receiver {
        update_self_and_attached(world, pos, state);
    }
}

/// `RedstoneLinkBlockEntity.tick` and the frequency displays.
pub(crate) fn tick(world: World<'_>, states: &StateIds, links: &mut FxHashMap<Pos, Link>) {
    crate::linked_controller::validate_sessions(world);
    let expired = crate::linked_controller::with_inputs(world, |inputs| inputs.tick());
    for entry in expired {
        update_network(world, links, entry.position, &entry.key);
    }
    for (position, key) in crate::trains::schedule_signal::changed(world) {
        update_network(world, links, position, &key);
    }
    if links.is_empty() {
        return;
    }
    let positions: Vec<Pos> = links.keys().copied().collect();
    for pos in positions {
        let Some(&state) = states.links.get(&read(world, pos)) else {
            continue;
        };
        if !state.receiver && crate::logistics_factory::support_tracked(world, pos) {
            update_transmitted(world, states, links, pos, state);
        }
        let Some(link) = links.get_mut(&pos) else {
            continue;
        };
        if link.data.transmitter == state.receiver {
            link.data.transmitter = !state.receiver;
            link.dirty = true;
            set_received(
                world,
                pos,
                state
                    .receiver
                    .then(|| u8::try_from(link.data.receive).ok())
                    .flatten(),
            );
            let key = link.key.clone();
            update_network(world, links, pos, &key);
        }
        let Some(link) = links.get_mut(&pos) else {
            continue;
        };
        if state.receiver {
            let mut current = state;
            if (link.data.receive > 0) != state.powered {
                link.data.received_changed = true;
                current.powered = link.data.receive > 0;
                write(world, states, pos, current, content::UPDATE_ALL);
            }
            if link.data.received_changed {
                link.data.received_changed = false;
                link.dirty = true;
                update_self_and_attached(world, pos, current);
            }
        }
        link.data.last_known_position = pos_as_long(pos);
        if link.dirty
            && let Some(before) = world.entity_snapshot(pos)
            && let Ok(mut fields) = fastnbt::from_bytes::<filtering::Compound>(&before.nbt)
            && let Ok(bytes) = fastnbt::to_bytes(&link.data)
            && let Ok(update) = fastnbt::from_bytes::<filtering::Compound>(&bytes)
            && {
                fields.extend(update);
                true
            }
            && let Ok(bytes) = fastnbt::to_bytes(&fields)
            && world.compare_entity(pos, &before, &bytes)
        {
            link.dirty = false;
        }
        render(world, pos, state, link);
    }
}

/// `BlockPos.asLong`.
const fn pos_as_long(pos: Pos) -> i64 {
    ((pos.x as i64 & 0x3FF_FFFF) << 38)
        | ((pos.z as i64 & 0x3FF_FFFF) << 12)
        | (pos.y as i64 & 0xFFF)
}

/// `RedstoneLinkFrequencySlot.getLocalOffset`.
fn slot_offset(facing: u8, first: bool) -> [f32; 3] {
    let height = if first { SLOT_HIGH } else { SLOT_LOW };
    match facing {
        0 => [0.5, 1.0 - SLOT_DEPTH, 1.0 - height],
        1 => [0.5, SLOT_DEPTH, height],
        2 => [0.5, height, 1.0 - SLOT_DEPTH],
        3 => [0.5, height, SLOT_DEPTH],
        4 => [1.0 - SLOT_DEPTH, height, 0.5],
        _ => [SLOT_DEPTH, height, 0.5],
    }
}

/// `ValueBoxTransform.Dual.testHit`, ignoring depth: stock clients aim at the carrier's full
/// outline, not the plate.
fn slot_hit(facing: u8, first: bool, hit: [f32; 3]) -> bool {
    let slot = slot_offset(facing, first);
    let depth = usize::from(crate::kinetics::face_axis(facing));
    let distance: f32 = (0..3)
        .filter(|&axis| axis != depth)
        .map(|axis| (hit[axis] - slot[axis]).powi(2))
        .sum();
    distance.sqrt() < SLOT_RADIUS
}

fn frequency_pose(pos: [i32; 3], facing: u8, first: bool) -> moddedmc_api::stacks::ItemDisplay {
    let offsets = slot_offset(facing, first).map(f64::from);
    let position = std::array::from_fn(|axis| f64::from(pos[axis]) + offsets[axis]);
    let mut shown = if facing >= 2 {
        belt_inventory::item_display(position, filtering::preview_angle(facing), true)
    } else {
        belt_inventory::item_display(position, 0, false)
    };
    if facing == 0 {
        shown.rotation = orientation(180, 0);
    }
    shown.scale = FREQUENCY_SCALE;
    shown
}

fn render(world: World<'_>, pos: Pos, state: LinkState, link: &mut Link) {
    for (index, first) in [true, false].into_iter().enumerate() {
        let stack = if first {
            &link.data.frequency_first
        } else {
            &link.data.frequency_last
        };
        let sample = item_id(stack).is_some().then_some(stack);
        let shown = frequency_pose([pos.x, pos.y, pos.z], state.facing, first);
        filtering::render(world, sample, &mut link.displays[index], shown);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct MountedFrequencies {
    pos: [i32; 3],
    facing: u8,
    samples: [Option<TransportedItemStack>; 2],
}

impl MountedFrequencies {
    pub(crate) fn capture(
        pos: [i32; 3],
        entry: &crate::contraption::PaletteEntry,
        nbt: &filtering::Compound,
    ) -> Option<Self> {
        if entry.name != ID {
            return None;
        }
        let facing = entry.facing()?;
        let samples = ["FrequencyFirst", "FrequencyLast"].map(|key| {
            let stack = nbt.get(key)?;
            item_id(stack)?;
            Some(TransportedItemStack::new(stack.clone()))
        });
        Some(Self {
            pos,
            facing,
            samples,
        })
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        transform: crate::contraption::StructureTransform,
        translation: [f32; 3],
        interpolation: i32,
    ) {
        let Some(&displays) = crate::DISPLAYS.get() else {
            return;
        };
        for (i, sample) in self.samples.iter_mut().enumerate() {
            if let Some(sample) = sample {
                let mut pose = frequency_pose(self.pos, self.facing, i == 0);
                pose.interpolation = interpolation;
                belt_inventory::render_stack(
                    world,
                    displays,
                    sample,
                    transform.item_display(pose, translation),
                );
            }
        }
    }

    pub(crate) fn clear(self, world: World<'_>) {
        for sample in self.samples.into_iter().flatten() {
            belt_inventory::remove_display(world, &sample);
        }
    }
}

/// `RedstoneLinkBlock.toggleMode`, then the scheduled tick's transmitter update.
fn toggle_mode(
    world: World<'_>,
    states: &StateIds,
    links: &mut FxHashMap<Pos, Link>,
    pos: Pos,
    state: LinkState,
) {
    let next = LinkState {
        receiver: !state.receiver,
        powered: world.has_neighbor_signal(pos),
        ..state
    };
    let power = if state.receiver {
        0
    } else {
        input_power(world, pos, state)
    };
    // Neighbors read the received strength during the state write, so set it first.
    if let Some(link) = links.get_mut(&pos) {
        link.data.transmitter = !next.receiver;
        link.dirty = true;
        set_received(
            world,
            pos,
            next.receiver
                .then(|| u8::try_from(link.data.receive).ok())
                .flatten(),
        );
    }
    transmit(world, links, pos, power);
    write(world, states, pos, next, content::UPDATE_ALL);
    update_transmitted(world, states, links, pos, next);
    if !next.receiver {
        update_self_and_attached(world, pos, next);
    }
}

/// `LinkHandler.onBlockActivated`, `useWithoutItem` and `onWrenched`.
pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    states: &StateIds,
    state: LinkState,
    links: &mut FxHashMap<Pos, Link>,
) -> BlockUseResult {
    let pos = context.position;
    links
        .entry(pos)
        .or_insert_with(|| Link::load(context.world, pos, state));
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let held = item.as_ref().and_then(item_id);
    if !context.with_item {
        if context.sneaking {
            toggle_mode(context.world, states, links, pos, state);
            return BlockUseResult::Success;
        }
        return BlockUseResult::Pass;
    }
    if context.sneaking || !context.main_hand {
        return BlockUseResult::TryEmptyHand;
    }
    if held == Some(WRENCH) {
        toggle_mode(context.world, states, links, pos, state);
        return BlockUseResult::Success;
    }
    if held == Some(LINKED_CONTROLLER) {
        return BlockUseResult::TryEmptyHand;
    }
    for first in [false, true] {
        if !slot_hit(state.facing, first, context.hit) {
            continue;
        }
        let Some(link) = links.get_mut(&pos) else {
            return BlockUseResult::Pass;
        };
        let previous = link.key.clone();
        if link.set_frequency(first, item.as_ref()) && link.key != previous {
            update_network(context.world, links, pos, &previous);
            let key = links.get(&pos).map(|link| link.key.clone());
            if let Some(key) = key {
                update_network(context.world, links, pos, &key);
            }
        }
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                context.world,
                [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
                "minecraft:entity.item_frame.add_item",
                SOUND_BLOCKS,
                0.25,
                0.1,
            );
        }
        return BlockUseResult::Success;
    }
    BlockUseResult::TryEmptyHand
}

#[cfg(test)]
mod link_range_tests {
    use super::{Pos, within_range_with};

    fn pos(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    #[test]
    fn configured_range_keeps_strict_euclidean_boundaries() {
        let origin = pos(0, 0, 0);
        assert!(within_range_with(origin, origin, 1));
        assert!(!within_range_with(origin, pos(1, 0, 0), 1));
        assert!(within_range_with(origin, pos(255, 0, 0), 256));
        assert!(!within_range_with(origin, pos(-256, 0, 0), 256));
        assert!(within_range_with(origin, pos(181, 181, 0), 256));
        assert!(!within_range_with(origin, pos(182, 181, 0), 256));
        assert!(!within_range_with(origin, pos(3, -4, 0), 5));
        assert!(within_range_with(origin, pos(3, -4, 0), 6));
        assert!(within_range_with(pos(3, -4, 0), origin, 6));
        assert!(within_range_with(origin, pos(256, 0, 0), 512));
        assert!(!within_range_with(origin, pos(512, 0, 0), 512));
    }

    #[test]
    fn largest_configured_range_cannot_wrap_coordinate_or_square_sums() {
        let origin = pos(0, 0, 0);
        let near = i32::MAX - 1;
        assert!(within_range_with(origin, pos(near, 0, 0), i32::MAX));
        assert!(!within_range_with(origin, pos(i32::MAX, 0, 0), i32::MAX));
        assert!(!within_range_with(origin, pos(near, near, near), i32::MAX));
        assert!(!within_range_with(
            pos(i32::MIN, 0, 0),
            pos(i32::MAX, 0, 0),
            i32::MAX
        ));
    }
}
