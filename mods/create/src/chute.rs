//! Create 6.0.10's ChuteBlock and ChuteBlockEntity.

use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::EntityView,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    entities::{ENTITY_ALIVE, ENTITY_ITEM, Entity},
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    multi_entity_cas::Participant,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTAINERS, DIRECTIONS, DISPLAYS, EFFECTS, ENTITIES, STACKS, StateIds, WRENCH,
    belt_inventory::{
        self, TransportedItemStack, count, item_display, remove_display, render_stack, with_count,
    },
    filtering::{self, Extraction, Filter},
    funnel,
    kinetics::{FACES, Kind, Kinetics, offset},
};

pub const ID: &str = "create:chute";
const SMART: &str = "create:smart_chute";
const DOWN: u8 = 0;
const UP: u8 = 1;
const HORIZONTAL: [u8; 4] = [3, 4, 2, 5];
const EXTRACTION_AMOUNT: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Normal,
    Window,
    Intersection,
    Encased,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChuteState {
    facing: u8,
    shape: Shape,
    wet: bool,
    powered: Option<bool>,
}

impl ChuteState {
    fn all() -> impl Iterator<Item = Self> {
        [DOWN, 3, 4, 2, 5]
            .into_iter()
            .flat_map(|facing| {
                [
                    Shape::Normal,
                    Shape::Window,
                    Shape::Intersection,
                    Shape::Encased,
                ]
                .into_iter()
                .flat_map(move |shape| {
                    [false, true].map(|wet| Self {
                        facing,
                        shape,
                        wet,
                        powered: None,
                    })
                })
            })
            .chain([true, false].map(|powered| Self {
                facing: DOWN,
                shape: Shape::Normal,
                wet: false,
                powered: Some(powered),
            }))
    }

    fn id(self) -> &'static str {
        if self.powered.is_some() { SMART } else { ID }
    }

    fn state_id(self, states: &StateIds) -> Option<u32> {
        states.lookup(&format!("{}[{}]", self.id(), self.properties()))
    }

    fn properties(self) -> String {
        if let Some(powered) = self.powered {
            return format!("powered={powered}");
        }
        let shape = match self.shape {
            Shape::Normal => "normal",
            Shape::Window => "window",
            Shape::Intersection => "intersection",
            Shape::Encased => "encased",
        };
        format!(
            "facing={},shape={shape},waterlogged={}",
            DIRECTIONS[usize::from(self.facing)],
            self.wet
        )
    }

    fn model(self) -> &'static str {
        if let Some(powered) = self.powered {
            return if powered {
                "create:block/smart_chute/block_powered"
            } else {
                "create:block/smart_chute/block"
            };
        }
        match (self.facing == DOWN, self.shape) {
            (true, Shape::Normal) => "create:block/chute/block",
            (true, Shape::Window) => "create:block/chute/block_windowed",
            (true, _) => "create:block/chute/block_intersection",
            (false, Shape::Intersection) => "create:block/chute/block_diagonal_intersection",
            (false, Shape::Encased) => "create:block/chute/block_diagonal_encased",
            (false, _) => "create:block/chute/block_diagonal",
        }
    }

    const fn rotation(self) -> i16 {
        match self.facing {
            4 => 90,
            2 => 180,
            5 => 270,
            _ => 0,
        }
    }

    fn collision_shape(self) -> Vec<ShapeBox> {
        let cube = ShapeBox {
            min: [0; 3],
            max: [16; 3],
        };
        let intersection = matches!(self.shape, Shape::Intersection | Shape::Encased);
        if intersection {
            return vec![cube];
        }
        if self.facing == DOWN {
            return vec![
                ShapeBox {
                    min: [1, 8, 1],
                    max: [15, 16, 15],
                },
                ShapeBox {
                    min: [2, 0, 2],
                    max: [14, 8, 14],
                },
            ];
        }
        let mut boxes = Vec::new();
        for i in 0..16 {
            let low = (i - 15).max(0);
            let high = i + 4;
            let (min, max) = match self.facing {
                2 => ([1, low, 15 - i], [15, high, 16 - i]),
                4 => ([15 - i, low, 1], [16 - i, high, 15]),
                5 => ([i, low, 1], [i + 1, high, 15]),
                _ => ([1, low, i], [15, high, i + 1]),
            };
            boxes.push(ShapeBox { min, max });
        }
        boxes
    }

    fn target(self, pos: Pos) -> Pos {
        let below = shift(pos, DOWN);
        if self.facing == DOWN {
            below
        } else {
            shift(below, self.facing ^ 1)
        }
    }

    fn active(self) -> bool {
        self.powered != Some(true)
    }

    const fn is_open(self) -> bool {
        self.facing == DOWN || matches!(self.shape, Shape::Intersection)
    }
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (id, name, physical, item_model) in [
        (ID, "Chute", "minecraft:iron_block", "create:item/chute"),
        (
            SMART,
            "Smart Chute",
            "minecraft:copper_grate",
            "create:block/smart_chute/block",
        ),
    ] {
        let rows: Vec<_> = ChuteState::all()
            .filter(|state| state.id() == id)
            .map(|state| (state, state.properties(), state.collision_shape()))
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(state, properties, shape)| State {
                properties,
                physical,
                model: state.model(),
                rotating_model: "",
                x: 0,
                y: state.rotation(),
                orientation: [0., 0., 0., 1.],
                shape,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: id,
                item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for state in ChuteState::all() {
        let properties = state.properties();
        states.add(content, state.id(), &properties, None);
        if let Some(id) = state.state_id(states) {
            states.chutes.insert(id, state);
        }
    }
}

fn shift(pos: Pos, face: u8) -> Pos {
    offset(pos, FACES[usize::from(face)])
}

fn read(world: World<'_>, pos: Pos) -> u32 {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state);
    state[0]
}

fn update_chute_state(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    mut state: ChuteState,
) -> ChuteState {
    if state.powered.is_some() {
        state.powered = Some(world.has_neighbor_signal(pos));
        return state;
    }
    if state.facing != DOWN && !states.chutes.contains_key(&read(world, state.target(pos))) {
        state.facing = DOWN;
        state.shape = Shape::Normal;
        return state;
    }
    let above = shift(pos, UP);
    let diagonals = HORIZONTAL.map(|face| {
        states
            .chutes
            .get(&read(world, shift(above, face)))
            .is_some_and(|chute| chute.facing == face)
    });
    let connections = diagonals.into_iter().filter(|&connected| connected).count();
    if state.facing == DOWN {
        state.shape = if connections != 0 {
            Shape::Intersection
        } else if state.shape == Shape::Intersection {
            Shape::Normal
        } else {
            state.shape
        };
    } else {
        let straight_input = connections == 1
            && HORIZONTAL
                .into_iter()
                .zip(diagonals)
                .any(|(face, connected)| face == state.facing && connected);
        let vertical_input = states
            .chutes
            .get(&read(world, above))
            .is_some_and(|above| above.facing == DOWN);
        state.shape = if straight_input && !vertical_input {
            if state.shape == Shape::Encased {
                Shape::Encased
            } else {
                Shape::Normal
            }
        } else {
            Shape::Intersection
        };
    }
    state
}

pub fn placed_state(args: Placement<'_>, states: &StateIds) -> Option<u32> {
    if let Some(&state) = states.chutes.get(&args.state)
        && state.powered.is_some()
    {
        return update_chute_state(args.world, states, args.position, state).state_id(states);
    }
    let mut state = ChuteState {
        facing: DOWN,
        shape: Shape::Normal,
        wet: states.wet(read(args.world, args.position)),
        powered: None,
    };
    if args.face >= 2 && !args.sneak {
        state.facing = args.face;
        state = update_chute_state(args.world, states, args.position, state);
    }
    states.lookup(&format!("{ID}[{}]", state.properties()))
}

/// `ChuteItem.place` connects to the side one level up.
pub fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(states) = crate::states() else {
        return UseResult::Pass;
    };
    if context.sneaking
        || !(2..=5).contains(&context.face)
        || !states
            .chutes
            .contains_key(&read(context.world, context.position))
    {
        return UseResult::Pass;
    }
    let world = context.world;
    let position = shift(shift(context.position, context.face), UP);
    let old = read(world, position);
    let replaced = states.replaceable.contains(&old);
    let mut state = if replaced {
        ChuteState {
            facing: DOWN,
            shape: Shape::Normal,
            wet: states.wet(old),
            powered: None,
        }
    } else if let Some(&state) = states.chutes.get(&old)
        && state.facing == DOWN
        && state.powered.is_none()
    {
        state
    } else {
        return UseResult::Fail;
    };
    state.facing = context.face;
    let state = update_chute_state(world, states, position, state);
    let Some(state) = states.lookup(&format!("{ID}[{}]", state.properties())) else {
        return UseResult::Fail;
    };
    if world.write(&[BlockUpdate {
        position,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return UseResult::Fail;
    }
    if replaced && !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}

#[derive(Default)]
pub struct Chutes {
    pub entries: HashMap<Pos, ChuteBlockEntity>,
    order: Vec<Pos>,
    shape_updates: HashSet<Pos>,
    fan_sources: Vec<(Pos, u8, f32)>,
    flowing: HashSet<Pos>,
    flow_dirty: bool,
}

#[derive(Clone, Copy, Default)]
struct Airflow {
    push: f32,
    pull: f32,
}

impl Airflow {
    fn pull_range(self) -> f32 {
        let pull = self.pull - self.push;
        if pull >= 128.0 {
            3.0
        } else if pull >= 64.0 {
            2.0
        } else {
            (pull / 32.0).clamp(0.0, 1.0)
        }
    }

    fn item_motion(self) -> f32 {
        let pressure = (self.push + self.pull) / 64.0;
        let gravity = if pressure > 0.0 { 0.0 } else { -4.0 };
        (pressure.clamp(-20.0, 20.0) + gravity) / 20.0
    }
}

fn input_sites(pos: Pos) -> [Pos; 5] {
    let above = shift(pos, UP);
    // The released enumeration checks the upper chute first, then reversed horizontal faces.
    [
        above,
        shift(above, 3),
        shift(above, 2),
        shift(above, 5),
        shift(above, 4),
    ]
}

fn input_chutes(
    entries: &HashMap<Pos, ChuteBlockEntity>,
    pos: Pos,
) -> impl Iterator<Item = Pos> + '_ {
    input_sites(pos).into_iter().filter(move |other| {
        entries
            .get(other)
            .is_some_and(|entry| entry.state.target(*other) == pos)
    })
}

fn refresh_airflow(kinetics: &mut Kinetics) {
    if kinetics.chutes.entries.is_empty() {
        kinetics.chutes.fan_sources.clear();
        kinetics.chutes.flowing.clear();
        return;
    }
    let mut sources: Vec<_> = kinetics
        .positions_of(crate::kinetics::KindBucket::Fan)
        .into_iter()
        .filter_map(|pos| {
            let fan = kinetics.get(pos)?;
            if let Kind::Fan(face @ (UP | DOWN)) = fan.kind
                && kinetics.chutes.entries.contains_key(&shift(pos, face))
            {
                return Some((pos, face, fan.get_speed()));
            }
            None
        })
        .collect();
    sources.sort_unstable_by_key(|(pos, _, _)| (pos.x, pos.y, pos.z));
    let chutes = &mut kinetics.chutes;
    if !chutes.flow_dirty && chutes.fan_sources == sources {
        return;
    }
    chutes.fan_sources = sources;
    chutes.flow_dirty = false;

    let mut pending: Vec<_> = chutes
        .fan_sources
        .iter()
        .filter(|(_, _, speed)| *speed != 0.0)
        .map(|(pos, face, _)| shift(*pos, *face))
        .collect();
    let mut positions = HashSet::new();
    while let Some(pos) = pending.pop() {
        let Some(chute) = chutes.entries.get(&pos) else {
            continue;
        };
        if positions.insert(pos) {
            pending.push(chute.state.target(pos));
            pending.extend(input_chutes(&chutes.entries, pos));
        }
    }
    let mut ordered: Vec<_> = positions.iter().copied().collect();
    ordered.sort_unstable_by_key(|pos| (pos.y, pos.x, pos.z));
    let mut flow = HashMap::<Pos, Airflow>::with_capacity(ordered.len());
    let fans: HashMap<_, _> = chutes
        .fan_sources
        .iter()
        .map(|&(pos, face, speed)| ((pos, face), speed))
        .collect();
    // Every connection advances one level. Upward fan push splits over input
    // chutes, while downward-facing fans or the sum of inputs pull from above.
    for &pos in &ordered {
        let state = chutes.entries[&pos].state;
        let target = state.target(pos);
        let push = fans
            .get(&(shift(pos, DOWN), UP))
            .copied()
            .unwrap_or_else(|| {
                flow.get(&target).map_or(0.0, |lower| {
                    lower.push / input_chutes(&chutes.entries, target).count().max(1) as f32
                })
            });
        flow.entry(pos).or_default().push = push;
    }
    for &pos in ordered.iter().rev() {
        let pull = fans
            .get(&(shift(pos, UP), DOWN))
            .copied()
            .unwrap_or_else(|| {
                input_chutes(&chutes.entries, pos)
                    .filter_map(|other| flow.get(&other))
                    .map(|upper| upper.pull)
                    .sum()
            });
        flow.entry(pos).or_default().pull = pull;
    }
    for pos in positions.union(&chutes.flowing) {
        let Some(chute) = chutes.entries.get_mut(pos) else {
            continue;
        };
        let next = flow.get(pos).copied().unwrap_or_default();
        if chute.air.push != next.push || chute.air.pull != next.pull {
            chute.air = next;
            chute.pull_dirty = true;
            chute.dirty = true;
        }
    }
    chutes.flowing = positions;
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct ChuteData {
    item: Value,
    item_position: f32,
    pull: f32,
    push: f32,
    bottom_air_flow_distance: f32,
    #[serde(flatten)]
    filter: Filter,
}

impl Default for ChuteData {
    fn default() -> Self {
        Self {
            item: Value::Compound(HashMap::new()),
            item_position: 0.0,
            pull: 0.0,
            push: 0.0,
            bottom_air_flow_distance: 0.0,
            filter: Filter::default(),
        }
    }
}

pub(crate) struct BasinArrival {
    item: TransportedItemStack,
    position: f32,
}

pub struct ChuteBlockEntity {
    state: ChuteState,
    item: Option<TransportedItemStack>,
    item_position: f32,
    air: Airflow,
    bottom_pull_distance: f32,
    pull_dirty: bool,
    entity_search_cooldown: u8,
    filter: Filter,
    filter_display: Option<TransportedItemStack>,
    dirty: bool,
}

impl ChuteBlockEntity {
    pub(crate) fn held(&self) -> Option<&TransportedItemStack> {
        self.item.as_ref()
    }

    fn load(world: World<'_>, pos: Pos, state: ChuteState) -> Self {
        let data: ChuteData = world
            .entity(pos)
            .and_then(|nbt| fastnbt::from_bytes(&nbt).ok())
            .unwrap_or_default();
        let item = nonempty(&data.item).then(|| TransportedItemStack::new(data.item));
        Self {
            state,
            item,
            item_position: data.item_position,
            air: Airflow::default(),
            bottom_pull_distance: 0.0,
            pull_dirty: true,
            entity_search_cooldown: 0,
            filter: data.filter,
            filter_display: None,
            dirty: false,
        }
    }

    fn accepted_count(&self, stack: &TransportedItemStack) -> i32 {
        if self.item.is_some()
            || !self.state.active()
            || (self.state.powered.is_some() && !self.filter.matches(&stack.item))
        {
            return 0;
        }
        stack.max_count().min(count(&stack.item))
    }

    pub fn insert(&mut self, stack: &TransportedItemStack, position: f32, simulate: bool) -> i32 {
        let inserted = self.accepted_count(stack);
        if inserted > 0 && !simulate {
            self.item = Some(TransportedItemStack::new(with_count(&stack.item, inserted)));
            self.item_position = position;
            self.dirty = true;
        }
        inserted
    }

    pub(crate) fn prepare_basin_arrival(
        &self,
        world: World<'_>,
        states: &StateIds,
        pos: Pos,
        before: &EntitySnapshot,
        item: &Value,
    ) -> Option<(i32, Vec<u8>, BasinArrival)> {
        let rising = self.air.item_motion() > 0.0;
        if states.chutes.get(&before.state) != Some(&self.state)
            || !can_directly_insert(world, states, pos, self.state, rising)
        {
            return None;
        }
        self.prepare_arrival(before, item, if rising { 0.0 } else { 1.0 })
    }

    fn prepare_arrival(
        &self,
        before: &EntitySnapshot,
        item: &Value,
        position: f32,
    ) -> Option<(i32, Vec<u8>, BasinArrival)> {
        let stack = TransportedItemStack::new(item.clone());
        let accepted = self.accepted_count(&stack);
        if accepted <= 0 {
            return None;
        }
        let mut data = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        if data.get("Item").is_some_and(nonempty) {
            return None;
        }
        let held = with_count(item, accepted);
        data.insert("Item".into(), held.clone());
        data.insert("ItemPosition".into(), Value::Float(position));
        Some((
            accepted,
            fastnbt::to_bytes(&data).ok()?,
            BasinArrival {
                item: TransportedItemStack::new(held),
                position,
            },
        ))
    }

    pub(crate) fn apply_basin_arrival(&mut self, arrival: BasinArrival) {
        self.item = Some(arrival.item);
        self.item_position = arrival.position;
    }

    pub fn extract(&mut self, world: World<'_>, limit: i32, simulate: bool) -> Option<Value> {
        let item = self.item.as_mut()?;
        let count = count(&item.item);
        let amount = count.min(limit);
        if amount <= 0 {
            return None;
        }
        let extracted = with_count(&item.item, amount);
        if !simulate {
            if amount == count {
                remove_display(world, item);
                self.item = None;
            } else {
                item.resize(world, count - amount);
            }
            self.item_position = 1.0;
            self.dirty = true;
        }
        Some(extracted)
    }

    fn remove(self, world: World<'_>, pos: Pos, drop: bool) {
        if let Some(item) = self.filter_display {
            remove_display(world, &item);
        }
        if let Some(item) = self.item {
            remove_display(world, &item);
            if drop && let (Some(&stacks), Some(bytes)) = (STACKS.get(), item.bytes()) {
                stacks.spawn(world, center(pos, 0.5), [0.0; 3], &bytes);
            }
        }
    }
}

fn nonempty(item: &Value) -> bool {
    matches!(item, Value::Compound(fields) if fields.contains_key("id")) && count(item) > 0
}

pub fn event(world: World<'_>, chutes: &mut Chutes, states: &StateIds, event: &ContentEvent) {
    let pos = event.position;
    let before = states.chutes.get(&event.previous).copied();
    let after = states.chutes.get(&event.state).copied();
    if before.is_none() && after.is_none() && !chutes.entries.contains_key(&pos) {
        return;
    }
    if before.map(|state| state.facing) != after.map(|state| state.facing)
        || event.reason == content::UNLOADED
        || !chutes.entries.contains_key(&pos)
    {
        chutes.flow_dirty = true;
    }
    if event.reason == content::UNLOADED || after.is_none() {
        if let Some(old) = chutes.entries.remove(&pos) {
            if event.reason == content::STATE_CHANGED {
                old.filter.drop_item(world, pos);
            }
            old.remove(world, pos, event.reason != content::UNLOADED);
            chutes.order.retain(|other| *other != pos);
        }
    } else if let Some(state) = after {
        if let Some(chute) = chutes.entries.get_mut(&pos) {
            chute.state = state;
        } else {
            chutes.order.push(pos);
            chutes
                .entries
                .insert(pos, ChuteBlockEntity::load(world, pos, state));
        }
        chutes.shape_updates.insert(pos);
    }
    for state in [before, after].into_iter().flatten() {
        chutes.shape_updates.insert(state.target(pos));
    }
    for face in HORIZONTAL {
        chutes.shape_updates.insert(shift(shift(pos, UP), face));
    }
}

pub fn direct_insert(
    world: World<'_>,
    states: &StateIds,
    chutes: &mut Chutes,
    pos: Pos,
    item: &TransportedItemStack,
    simulate: bool,
) -> i32 {
    let Some(chute) = chutes.entries.get_mut(&pos) else {
        return 0;
    };
    let rising = chute.air.item_motion() > 0.0;
    if !can_directly_insert(world, states, pos, chute.state, rising) {
        return 0;
    }
    chute.insert(item, if rising { 0.0 } else { 1.0 }, simulate)
}

pub(crate) fn supports_direct_input(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    state: u32,
) -> bool {
    states.chutes.get(&state).is_some_and(|&chute| {
        let rising = world
            .entity(pos)
            .and_then(|data| fastnbt::from_bytes::<ChuteData>(&data).ok())
            .is_some_and(|data| {
                (Airflow {
                    push: data.push,
                    pull: data.pull,
                })
                .item_motion()
                    > 0.0
            });
        can_directly_insert(world, states, pos, chute, rising)
    })
}

fn can_directly_insert(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    state: ChuteState,
    rising: bool,
) -> bool {
    state.active()
        && state.is_open()
        && !states
            .chutes
            .get(&read(world, shift(pos, UP)))
            .is_some_and(|above| above.facing == DOWN)
        && (!rising
            || input_sites(pos).into_iter().skip(1).any(|other| {
                states
                    .chutes
                    .get(&read(world, other))
                    .is_some_and(|chute| chute.target(other) == pos)
            }))
}

fn landing_item(world: World<'_>, states: &StateIds, pos: Pos, chute: &mut ChuteBlockEntity) {
    let rising = chute.air.item_motion() > 0.0;
    let position = if rising { 0.0 } else { 1.0 };
    if !can_directly_insert(world, states, pos, chute.state, rising) {
        return;
    }
    let [x, y, z] = center(pos, 1.0);
    let min = [x - 0.5, y - 0.05, z - 0.5];
    let max = [x + 0.5, y + 0.05, z + 0.5];
    collect_loose_item(world, chute, min, max, |_, view| {
        (view.on_ground
            && view.motion[1] <= 0.0
            && (view.position[1] - y).abs() <= 0.0001
            && view.position[0].floor() == f64::from(pos.x)
            && view.position[2].floor() == f64::from(pos.z))
        .then_some(position)
    });
}

fn collect_loose_item(
    world: World<'_>,
    chute: &mut ChuteBlockEntity,
    min: [f64; 3],
    max: [f64; 3],
    item_position: impl Fn(Entity<'_>, EntityView) -> Option<f32>,
) {
    let (Some(&entities), Some(&stacks)) = (ENTITIES.get(), STACKS.get()) else {
        return;
    };
    for id in entities.entities_in(world, min, max, 0) {
        let accepted = entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else {
                return false;
            };
            if view.kind & ENTITY_ITEM == 0 || entity.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            let Some(position) = item_position(entity, view) else {
                return false;
            };
            let Some(item) = stacks
                .entity_stack(entity)
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
            else {
                return false;
            };
            let item = TransportedItemStack::new(item);
            let inserted = chute.insert(&item, position, true);
            if inserted == 0 {
                return false;
            }
            let rest = count(&item.item) - inserted;
            let mut remainder = Vec::new();
            if rest > 0 {
                let Ok(bytes) = fastnbt::to_bytes(&with_count(&item.item, rest)) else {
                    return false;
                };
                remainder = bytes;
            }
            if !stacks.set_entity_stack(entity, &remainder) {
                return false;
            }
            chute.insert(&item, position, false) > 0
        });
        if accepted == Some(true) {
            break;
        }
    }
}

fn tick_suction(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    chute: &mut ChuteBlockEntity,
    time: u64,
) {
    let rising = chute.air.item_motion() > 0.0;
    if std::mem::take(&mut chute.pull_dirty)
        || time.is_multiple_of(u64::from(crate::fan::FAN_BLOCK_CHECK_RATE))
    {
        let range = chute.air.pull_range();
        let distance =
            if rising && range > 0.0 && !states.chutes.contains_key(&read(world, shift(pos, DOWN)))
            {
                crate::fan::chute_pull_limit(world, pos, range)
            } else {
                0.0
            };
        if distance != chute.bottom_pull_distance {
            chute.bottom_pull_distance = distance;
            chute.dirty = true;
        }
    }

    chute.entity_search_cooldown = chute.entity_search_cooldown.saturating_sub(1);
    if !rising
        || !chute.state.active()
        || chute.bottom_pull_distance <= 0.0
        || chute.item.is_some()
        || chute.entity_search_cooldown > 0
    {
        return;
    }
    // Released findEntities scans the centered bottom column every five ticks.
    chute.entity_search_cooldown = 5;
    let [x, y, z] = center(pos, 0.0);
    let inflate = f64::from(0.45_f32);
    let min = [
        x - inflate,
        y - f64::from(chute.bottom_pull_distance) - inflate,
        z - inflate,
    ];
    let max = [x + inflate, y + inflate, z + inflate];
    collect_loose_item(world, chute, min, max, |entity, _| {
        let body = entity.body()?;
        Some(((body.min[1] + body.max[1]) / 2.0 - y) as f32)
    });
}

fn tick_centered_suction(
    world: World<'_>,
    states: &StateIds,
    kinetics: &mut Kinetics,
    pos: Pos,
    chute: &mut ChuteBlockEntity,
) -> Option<()> {
    if chute.item.is_some() || !chute.state.active() || chute.air.item_motion() <= 0.0 {
        return None;
    }
    // The released scan includes the surface terminating the air, and chooses
    // the nearest handler even if it currently holds nothing.
    let (depth, source, belt) = (1..=4)
        .take_while(|depth| *depth as f32 <= chute.bottom_pull_distance + 1.0)
        .find_map(|depth| {
            let source = Pos {
                y: pos.y - depth,
                ..pos
            };
            let id = read(world, source);
            let belt = matches!(states.kind(id), Some(Kind::Belt(_)))
                && belt_inventory::supports_centered(kinetics, source);
            (belt || crate::depot::is_depot(states, id)).then_some((depth, source, belt))
        })?;
    let expected = world.entity_snapshot(pos)?;
    if states.chutes.get(&expected.state) != Some(&chute.state) {
        return None;
    }
    let eligible = |stack: &TransportedItemStack| {
        let count = count(&stack.item);
        count > 0 && chute.accepted_count(stack) == count
    };
    let (slot, item) = if belt {
        let (slot, stack) = belt_inventory::centered_candidate(kinetics, source, eligible)?;
        (Some(slot), &stack.item)
    } else {
        let (held, _, _) = kinetics.depots.get(&source)?.stock_slots();
        (None, &held.filter(|stack| eligible(stack))?.item)
    };
    let (_, replacement, arrival) = chute.prepare_arrival(&expected, item, 1.0 - depth as f32)?;
    let recipient = Participant {
        position: pos,
        expected: &expected,
        replacement: &replacement,
    };
    if let Some(slot) = slot {
        belt_inventory::take_centered(world, kinetics, source, slot, recipient)?;
    } else {
        kinetics
            .depots
            .get_mut(&source)?
            .take_centered(world, source, recipient)?;
    }
    chute.apply_basin_arrival(arrival);
    Some(())
}

fn show_airflow(world: World<'_>, pos: Pos, chute: &ChuteBlockEntity) {
    let Some(effects) = EFFECTS.get() else {
        return;
    };
    if chute.air.push == 0.0 && chute.air.pull == 0.0 {
        return;
    }
    let motion = chute.air.item_motion();
    let rising = motion > 0.0;
    let speed = motion.abs();
    if speed == 0.0 {
        return;
    }
    let clear = |face| {
        world
            .collision_shape(shift(pos, face))
            .is_some_and(|shape| shape.is_empty())
    };
    let emit = |id, start: f64, end: f64| {
        // Release particles start in the middle half of the opening and occur
        // with probability twice the speed. The receiver uses this as a path.
        const SAMPLE_COUNT: u32 = 1 << 24;
        let random = || f64::from(belt_inventory::next_int(SAMPLE_COUNT)) / f64::from(SAMPLE_COUNT);
        if random() >= f64::from(speed) * 2.0 {
            return;
        }
        effects.custom_particles(
            world,
            id,
            [
                f64::from(pos.x) + 0.25 + random() / 2.0,
                f64::from(pos.y) + start,
                f64::from(pos.z) + 0.25 + random() / 2.0,
            ],
            [0.0, end - start, 0.0],
            speed,
            0,
            32.0,
        );
    };
    const OUTLET: &str = "create:chute_airflow_outlet";
    const WINDOW: &str = "create:chute_airflow_window";
    const SUCTION: &str = "create:chute_airflow_suction";
    if rising && chute.state.is_open() && clear(UP) {
        emit(OUTLET, 1.0, 2.0);
    }
    if chute.state.facing != DOWN {
        return;
    }
    if chute.state.shape == Shape::Window {
        if rising {
            emit(WINDOW, 0.0, 1.0);
        } else {
            emit(WINDOW, 1.0, 0.0);
        }
    }
    if !rising && clear(DOWN) {
        emit(OUTLET, 0.0, -1.0);
    }
    if rising && chute.state.active() && chute.bottom_pull_distance > 0.0 {
        let start = -f64::from(chute.bottom_pull_distance);
        emit(SUCTION, start, 0.0);
        emit(SUCTION, start, 0.0);
    }
}

fn center(pos: Pos, y: f64) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + y,
        f64::from(pos.z) + 0.5,
    ]
}

struct ManualPickupImage {
    item: Value,
    position: f32,
    nbt: Vec<u8>,
}

fn manual_pickup_image(
    bytes: &[u8],
    state: ChuteState,
    live: Option<&ChuteBlockEntity>,
) -> Option<Option<ManualPickupImage>> {
    use crate::manual_machine_pickup::stack_shape;
    let mut saved = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
    let data = fastnbt::from_bytes::<ChuteData>(bytes).ok()?;
    let (
        Some(item),
        Some(Value::Float(position)),
        Some(Value::Float(push)),
        Some(Value::Float(pull)),
        Some(Value::Float(bottom)),
    ) = (
        saved.get("Item"),
        saved.get("ItemPosition"),
        saved.get("Push"),
        saved.get("Pull"),
        saved.get("BottomAirFlowDistance"),
    ) else {
        return None;
    };
    if !position.is_finite()
        || !push.is_finite()
        || !pull.is_finite()
        || !(push + pull).is_finite()
        || !bottom.is_finite()
    {
        return None;
    }
    let empty = matches!(item, Value::Compound(stack) if stack.is_empty());
    if !empty && !stack_shape(item) {
        return None;
    }
    if let Some(live) = live {
        let filter_image = |filter: &Filter| {
            fastnbt::to_bytes(filter)
                .ok()
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
        };
        let live_filter = filter_image(&live.filter)?;
        if live.dirty
            || live.state != state
            || live.item.as_ref().map(|item| &item.item) != (!empty).then_some(item)
            || live.item_position.to_bits() != position.to_bits()
            || live.air.push.to_bits() != push.to_bits()
            || live.air.pull.to_bits() != pull.to_bits()
            || live.bottom_pull_distance.to_bits() != bottom.to_bits()
            || filter_image(&data.filter).as_ref() != Some(&live_filter)
        {
            return None;
        }
    }
    if empty {
        return Some(None);
    }
    let item = item.clone();
    let air = Airflow {
        push: *push,
        pull: *pull,
    };
    // Released ChuteBlockEntity.setItem(EMPTY) starts at the flow entry.
    let position = if air.item_motion() < 0.0 { 1.0 } else { 0.0 };
    saved.insert("Item".into(), Value::Compound(HashMap::new()));
    saved.insert("ItemPosition".into(), Value::Float(position));
    Some(Some(ManualPickupImage {
        item,
        position,
        nbt: fastnbt::to_bytes(&saved).ok()?,
    }))
}

/// Ordinary empty-main retrieval is a real player/cell settlement, including
/// before the first world tick following a frozen restart.
fn pickup_without_item(
    chutes: &mut Chutes,
    context: &UseBlock<'_>,
    player: Entity<'_>,
    state: ChuteState,
) -> BlockUseResult {
    use crate::manual_machine_pickup::{give, selected_empty};
    match selected_empty(player) {
        Some(true) => {}
        Some(false) => return BlockUseResult::TryEmptyHand,
        None => return BlockUseResult::Consume,
    }
    let (world, pos) = (context.world, context.position);
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state {
        return BlockUseResult::Consume;
    }
    let live = chutes.entries.get_mut(&pos);
    let Some(image) = manual_pickup_image(&expected.nbt, state, live.as_deref()) else {
        return BlockUseResult::Consume;
    };
    let Some(image) = image else {
        return BlockUseResult::TryEmptyHand;
    };
    if !give(world, pos, player, &expected, &image.nbt, &image.item) {
        return BlockUseResult::Consume;
    }
    if let Some(live) = live {
        if let Some(item) = live.item.take() {
            remove_display(world, &item);
        }
        live.item_position = image.position;
    }
    BlockUseResult::Success
}

pub fn use_item_on(
    world: World<'_>,
    chutes: &mut Chutes,
    context: &mut UseBlock<'_>,
) -> BlockUseResult {
    if context.main_hand
        && !context.creative
        && !context.sneaking
        && let Some(player) = context.player
        && !player.is_simulated_player()
        && player.may_build()
        && let Some(state) = crate::states().and_then(|states| states.chutes.get(&context.state))
        && !state.wet
        && state.facing == DOWN
        && matches!(state.shape, Shape::Normal | Shape::Window)
        && !(state.powered.is_some()
            && (context.hit[1] - 11.0 / 16.0).abs() <= 0.16
            && filtering::slot_column(context.face, context.hit).is_some())
    {
        if !context.with_item {
            return pickup_without_item(chutes, context, player, *state);
        }
        // Native offers the staged item callback even for an empty hand.
        // Do not let the old cache-and-give branch consume that ordinary
        // gesture before the real default block callback can settle it.
        if context.stack.count() == 0 {
            return BlockUseResult::TryEmptyHand;
        }
    }
    let Some(chute) = chutes.entries.get_mut(&context.position) else {
        return BlockUseResult::TryEmptyHand;
    };
    if chute.state.powered.is_some()
        && (context.hit[1] - 11.0 / 16.0).abs() <= 0.16
        && let Some(column) = filtering::slot_column(context.face, context.hit)
    {
        let sample = context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
        let count_visible = extraction_count_visible(world, context.position);
        if chute
            .filter
            .configure(context, sample.as_ref(), column, count_visible)
        {
            chute.dirty = true;
            return BlockUseResult::Success;
        }
    }
    if !context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    if let Some(bytes) = context.stack.read() {
        let Some(Value::Compound(item)) = fastnbt::from_bytes::<Value>(&bytes).ok() else {
            return BlockUseResult::TryEmptyHand;
        };
        if !matches!(item.get("id"), Some(Value::String(id)) if id == WRENCH)
            || chute.state.powered.is_some()
            || chute.state.shape == Shape::Intersection
        {
            return BlockUseResult::TryEmptyHand;
        }
        let shape = match chute.state.shape {
            Shape::Encased => Shape::Normal,
            Shape::Normal if chute.state.facing == DOWN => Shape::Window,
            Shape::Window if chute.state.facing == DOWN => Shape::Normal,
            _ => return BlockUseResult::Success,
        };
        let next = ChuteState {
            shape,
            ..chute.state
        };
        if let Some(id) = crate::states()
            .and_then(|states| states.lookup(&format!("{ID}[{}]", next.properties())))
            && world.write(&[BlockUpdate {
                position: context.position,
                state: id,
                flags: content::UPDATE_ALL,
            }]) == 1
        {
            chute.state = next;
        }
        return BlockUseResult::Success;
    }
    let Some(item) = &chute.item else {
        return BlockUseResult::TryEmptyHand;
    };
    if !item.bytes().is_some_and(|bytes| context.give(&bytes)) {
        return BlockUseResult::Fail;
    }
    remove_display(world, item);
    chute.item = None;
    chute.item_position = 1.0;
    chute.dirty = true;
    BlockUseResult::Success
}

/// `ChuteBlockEntity.handleDownwardOutput` returns how much the outlet can take.
fn handle_downward_output(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    state: ChuteState,
    item: &TransportedItemStack,
    simulate: bool,
) -> i32 {
    if !state.active() {
        return 0;
    }
    let below = shift(pos, DOWN);
    let amount = count(&item.item);
    let via_inventory = if let Some(accepted) =
        crate::portable_storage::insert(world, kinetics, below, &item.item, simulate)
    {
        Some(accepted)
    } else if crate::creative_crate::is_at(world, below) {
        Some(crate::creative_crate::insert(&item.item))
    } else if kinetics.tunnels.contains_key(&below) {
        Some(crate::belt_tunnel::insert(
            world, kinetics, below, item, simulate,
        ))
    } else if matches!(kinetics.kind(below), Some(Kind::Belt(_))) {
        Some(belt_inventory::insert_into_segment(
            kinetics, below, item, simulate,
        ))
    } else if let Some(depot) = kinetics.depots.get_mut(&below) {
        Some(depot.insert_item(world, below, item, simulate))
    } else if kinetics.kind(below) == Some(Kind::Millstone) {
        Some(crate::millstone::insert(
            kinetics, below, &item.item, simulate,
        ))
    } else if let Some(accepted) = crate::crafter::insert(kinetics, below, &item.item, simulate) {
        Some(accepted)
    } else if let Some(accepted) = crate::deployer::insert(kinetics, below, item, simulate) {
        Some(accepted)
    } else if crate::crusher::is_controller(kinetics, below, DOWN) {
        Some(crate::crusher::insert(
            kinetics, below, &item.item, simulate,
        ))
    } else if let Some(accepted) = crate::basin::insert(world, below, &item.item, simulate) {
        Some(accepted)
    } else if let Some(accepted) =
        crate::logistics_transport::insert(world, below, UP, item, simulate)
    {
        Some(accepted)
    } else if let Some(container) = CONTAINERS
        .get()
        .and_then(|containers| containers.at(world, below, UP))
    {
        let insert = item
            .bytes()
            .and_then(|bytes| container.insert_stacked(&bytes, simulate));
        Some(insert.map_or(0, |bytes| amount - stack_count(&bytes)))
    } else {
        None
    };
    if let Some(accepted) = via_inventory
        && (accepted > 0 || state.facing == DOWN)
    {
        return accepted;
    }
    if let Some(target) = kinetics.chutes.entries.get_mut(&state.target(pos)) {
        let position = if state.facing == DOWN { 1.0 } else { 0.51 };
        return target.insert(item, position, simulate);
    }
    if state.facing != DOWN
        || read(world, below) == content::UNLOADED_STATE
        || world.face_sturdy(below, UP)
        || crate::funnel::blocks_chute(&kinetics.funnels, below, DOWN)
    {
        return 0;
    }
    if simulate
        || item.bytes().is_some_and(|bytes| {
            STACKS
                .get()
                .and_then(|stacks| stacks.spawn(world, center(pos, -0.25), [0., -0.25, 0.], &bytes))
                .is_some()
        })
    {
        amount
    } else {
        0
    }
}

fn handle_upward_output(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    state: ChuteState,
    item: &TransportedItemStack,
    motion: f32,
    simulate: bool,
) -> i32 {
    if !state.active() {
        return 0;
    }
    let above = shift(pos, UP);
    let amount = count(&item.item);
    if state.is_open()
        && let Some(container) = CONTAINERS.get().and_then(|api| api.at(world, above, DOWN))
    {
        return item
            .bytes()
            .and_then(|bytes| container.insert_stacked(&bytes, simulate))
            .map_or(0, |rest| amount - stack_count(&rest));
    }
    let mut best = None;
    let mut has_inputs = false;
    for target in input_chutes(&kinetics.chutes.entries, pos) {
        has_inputs = true;
        let chute = &kinetics.chutes.entries[&target];
        let speed = chute.air.item_motion();
        if speed >= 0.0
            && chute.accepted_count(item) > 0
            && best.is_none_or(|(_, current_speed)| speed > current_speed)
        {
            best = Some((target, speed));
        }
    }
    if let Some((target, _)) = best {
        return kinetics
            .chutes
            .entries
            .get_mut(&target)
            .map_or(0, |chute| chute.insert(item, 0.0, simulate));
    }
    if has_inputs
        || read(world, above) == content::UNLOADED_STATE
        || world.face_sturdy(above, DOWN)
        || crate::funnel::blocks_chute(&kinetics.funnels, above, UP)
    {
        return 0;
    }
    if simulate
        || item.bytes().is_some_and(|bytes| {
            STACKS
                .get()
                .and_then(|stacks| {
                    stacks.spawn(
                        world,
                        center(pos, 1.0),
                        [0.0, f64::from(motion) * 2.0, 0.0],
                        &bytes,
                    )
                })
                .is_some()
        })
    {
        amount
    } else {
        0
    }
}

fn stack_count(bytes: &[u8]) -> i32 {
    fastnbt::from_bytes::<Value>(bytes).map_or(0, |item| count(&item))
}

fn extraction_count_visible(world: World<'_>, pos: Pos) -> bool {
    let Some(states) = crate::states() else {
        return false;
    };
    let state = read(world, shift(pos, DOWN));
    state != content::UNLOADED_STATE
        && !states.chutes.contains_key(&state)
        && !states.replaceable.contains(&state)
}

fn extract_from_end(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    chute: &ChuteBlockEntity,
    direction: u8,
) -> Option<Value> {
    let source = shift(pos, direction);
    if kinetics.chutes.entries.contains_key(&source) || !chute.state.active() {
        return None;
    }
    let extraction = if chute.state.powered.is_some() {
        chute
            .filter
            .extraction(extraction_count_visible(world, pos))
    } else {
        Extraction::up_to(EXTRACTION_AMOUNT as i32)
    };
    funnel::extract_at(world, kinetics, source, direction ^ 1, extraction, false)
}

pub(crate) fn extract_container_when(
    container: moddedmc_api::containers::Container<'_>,
    limit: u32,
    simulate: bool,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let mut extracting: Option<Value> = None;
    let mut total = 0;
    for slot in 0..container.slots()? {
        let Some(bytes) = container.extract(slot, limit - total, true) else {
            continue;
        };
        let Ok(item) = fastnbt::from_bytes::<Value>(&bytes) else {
            continue;
        };
        let Some(info) = STACKS.get().and_then(|stacks| stacks.info(&bytes)) else {
            continue;
        };
        let amount = (count(&item).max(0) as u32).min(info.max_count.saturating_sub(total));
        if amount == 0
            || !accepts(&item)
            || extracting
                .as_ref()
                .is_some_and(|prior| with_count(prior, 1) != with_count(&item, 1))
        {
            continue;
        }
        let taken = if simulate {
            amount
        } else {
            container
                .extract(slot, amount, false)
                .map_or(0, |bytes| stack_count(&bytes).max(0) as u32)
        };
        if taken == 0 {
            continue;
        }
        total += taken;
        extracting = Some(with_count(&item, total as i32));
        if total >= limit.min(info.max_count) {
            break;
        }
    }
    extracting
}

fn advance(position: f32, motion: f32, output_ready: bool) -> f32 {
    let next = position + motion;
    if !output_ready && (if motion > 0.0 { next > 0.5 } else { next < 0.5 }) {
        0.5
    } else {
        next
    }
}

enum CheckedIntake {
    NotApplicable,
    Retained,
    Committed(Value),
}

fn plain_native_container(world: World<'_>, position: Pos) -> Option<u32> {
    let state = read(world, position);
    let descriptor = crate::CONTENT.get()?.describe_state(state)?;
    let (block, properties) = descriptor.split_once('[').unwrap_or((&descriptor, ""));
    (block == "minecraft:barrel"
        || (matches!(block, "minecraft:chest" | "minecraft:trapped_chest")
            && properties
                .trim_end_matches(']')
                .split(',')
                .any(|entry| entry == "type=single")))
    .then_some(state)
}

fn resolved_native_tag(world: World<'_>, position: Pos) -> bool {
    world
        .block_entity(position)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
        .is_some_and(|tag| !tag.contains_key("LootTable"))
}

/// A normal chute can claim one native barrel/chest slot together with its
/// full receiver image. Multi-slot batching and add-on handlers stay on
/// their existing paths; rejected checked commits never fall through.
fn checked_native_intake(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    chute: &ChuteBlockEntity,
    direction: u8,
) -> CheckedIntake {
    if chute.state.powered.is_some() || !chute.state.active() {
        return CheckedIntake::NotApplicable;
    }
    let source = shift(pos, direction);
    let Some(source_state) = plain_native_container(world, source) else {
        return CheckedIntake::NotApplicable;
    };
    let Ok(transfer) = moddedmc_api::containers::require_mixed_item_transfer() else {
        return CheckedIntake::NotApplicable;
    };
    if !resolved_native_tag(world, source) {
        return CheckedIntake::Retained;
    }
    let Some(container) = CONTAINERS
        .get()
        .and_then(|api| api.at(world, source, direction ^ 1))
    else {
        return CheckedIntake::Retained;
    };
    let Some(batch) = extract_container_when(container, EXTRACTION_AMOUNT, true, |_| true) else {
        return CheckedIntake::Retained;
    };
    let amount = count(&batch);
    if amount <= 0 {
        return CheckedIntake::Retained;
    }
    let Some(slots) = container.slots() else {
        return CheckedIntake::Retained;
    };
    let Some((slot, expected)) = (0..slots).find_map(|slot| {
        let full = container.stack(slot)?;
        let offered = container.extract(slot, amount as u32, true)?;
        let item = fastnbt::from_bytes::<Value>(&offered).ok()?;
        (item == batch).then_some((slot, full))
    }) else {
        return CheckedIntake::NotApplicable;
    };
    if chute.dirty {
        return CheckedIntake::Retained;
    }
    let Some(before) = world
        .entity_snapshot(pos)
        .filter(|snapshot| states.chutes.get(&snapshot.state) == Some(&chute.state))
    else {
        return CheckedIntake::Retained;
    };
    let (Ok(mut tag), Ok(port)) = (
        fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt),
        fastnbt::from_bytes::<ChuteData>(&before.nbt),
    ) else {
        return CheckedIntake::Retained;
    };
    if nonempty(&port.item) {
        return CheckedIntake::Retained;
    }
    tag.insert("Item".into(), batch.clone());
    tag.insert(
        "ItemPosition".into(),
        Value::Float(if direction == DOWN { 0.0 } else { 1.0 }),
    );
    let (Ok(after), Ok(moved)) = (fastnbt::to_bytes(&tag), fastnbt::to_bytes(&batch)) else {
        return CheckedIntake::Retained;
    };
    let participant = moddedmc_api::multi_entity_cas::Participant {
        position: pos,
        expected: &before,
        replacement: &after,
    };
    if transfer.compare(
        &container,
        slot,
        source_state,
        &expected,
        &moved,
        false,
        &[participant],
    ) {
        CheckedIntake::Committed(batch)
    } else {
        CheckedIntake::Retained
    }
}

/// None means the existing output path applies; Some(0) cannot fall back after
/// this guarded native route was identified and its transaction refused.
fn checked_native_outlet(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    chute: &ChuteBlockEntity,
    item: &TransportedItemStack,
    simulate: bool,
    direction: u8,
) -> Option<i32> {
    if chute.state.powered.is_some()
        || !chute.state.active()
        || if direction == UP {
            !chute.state.is_open()
        } else {
            chute.state.facing != DOWN
        }
    {
        return None;
    }
    let target = shift(pos, direction);
    let state = plain_native_container(world, target)?;
    let transfer = moddedmc_api::containers::require_mixed_item_transfer().ok()?;
    if !resolved_native_tag(world, target) {
        return Some(0);
    }
    let Some(container) = CONTAINERS
        .get()
        .and_then(|api| api.at(world, target, direction ^ 1))
    else {
        return Some(0);
    };
    let (Some(bytes), Some(slots)) = (item.bytes(), container.slots()) else {
        return Some(0);
    };
    let amount = count(&item.item);
    let Some(rest) = container.insert_stacked(&bytes, true) else {
        return Some(0);
    };
    let accepted = amount - stack_count(&rest);
    if accepted <= 0 {
        return Some(0);
    }

    // Match the normal handler's occupied-before-empty slot preference.
    let mut candidate = None;
    for empty in [false, true] {
        for slot in 0..slots {
            let expected = container.stack(slot).unwrap_or_default();
            if expected.is_empty() != empty {
                continue;
            }
            let Some(tail) = container.insert(slot, &bytes, true) else {
                continue;
            };
            let fits = amount - stack_count(&tail);
            if fits > 0 {
                candidate = Some((slot, expected, fits));
                break;
            }
        }
        if candidate.is_some() {
            break;
        }
    }
    let Some((slot, expected, single_slot)) = candidate else {
        return Some(0);
    };
    if single_slot != accepted {
        return None;
    }
    if simulate {
        return Some(accepted);
    }
    if chute.dirty {
        return Some(0);
    }
    let Some(before) = world
        .entity_snapshot(pos)
        .filter(|snapshot| states.chutes.get(&snapshot.state) == Some(&chute.state))
    else {
        return Some(0);
    };
    let (Ok(mut tag), Ok(port)) = (
        fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt),
        fastnbt::from_bytes::<ChuteData>(&before.nbt),
    ) else {
        return Some(0);
    };
    if port.item != item.item {
        return Some(0);
    }
    let left = amount - accepted;
    if left == 0 {
        tag.insert("Item".into(), Value::Compound(HashMap::new()));
        tag.insert(
            "ItemPosition".into(),
            Value::Float(if direction == UP { 0.0 } else { 1.0 }),
        );
    } else {
        tag.insert("Item".into(), with_count(&item.item, left));
    }
    let Value::Compound(moved) = with_count(&item.item, accepted) else {
        return Some(0);
    };
    let (Ok(after), Some(moved)) = (
        fastnbt::to_bytes(&tag),
        moddedmc_block_components::stack_images::native_image(moved),
    ) else {
        return Some(0);
    };
    let participant = moddedmc_api::multi_entity_cas::Participant {
        position: pos,
        expected: &before,
        replacement: &after,
    };
    if transfer.compare(
        &container,
        slot,
        state,
        &expected,
        &moved,
        true,
        &[participant],
    ) {
        Some(accepted)
    } else {
        Some(0)
    }
}

fn tick_items(
    world: World<'_>,
    states: &StateIds,
    kinetics: &mut Kinetics,
    pos: Pos,
    chute: &mut ChuteBlockEntity,
) {
    let motion = chute.air.item_motion();
    let rising = motion > 0.0;
    let direction = if rising { UP } else { DOWN };
    let entry = if rising { 0.0 } else { 1.0 };
    let Some(item) = chute.item.as_ref() else {
        match checked_native_intake(world, states, pos, chute, direction ^ 1) {
            CheckedIntake::Committed(item) => {
                chute.item = Some(TransportedItemStack::new(item));
                chute.item_position = entry;
                return;
            }
            CheckedIntake::Retained => {
                landing_item(world, states, pos, chute);
                return;
            }
            CheckedIntake::NotApplicable => {}
        }
        if let Some(item) = extract_from_end(world, kinetics, pos, chute, direction ^ 1) {
            chute.item = Some(TransportedItemStack::new(item));
            chute.item_position = entry;
            chute.dirty = true;
        } else {
            landing_item(world, states, pos, chute);
        }
        return;
    };
    let fallback = |kinetics: &mut Kinetics, simulate| {
        if rising {
            handle_upward_output(world, kinetics, pos, chute.state, item, motion, simulate)
        } else {
            handle_downward_output(world, kinetics, pos, chute.state, item, simulate)
        }
    };
    let old = chute.item_position;
    let moved = old + motion;
    let before_middle = if rising { moved <= 0.5 } else { moved >= 0.5 };
    let can_output = before_middle
        || checked_native_outlet(world, states, pos, chute, item, true, direction)
            .unwrap_or_else(|| fallback(kinetics, true))
            > 0;
    let next = advance(old, motion, can_output);
    if if rising { next > 1.0 } else { next < 0.0 } {
        let checked = checked_native_outlet(world, states, pos, chute, item, false, direction);
        let accepted = checked.unwrap_or_else(|| fallback(kinetics, false));
        let Some(item) = chute.item.as_mut() else {
            return;
        };
        let rest = count(&item.item) - accepted;
        if accepted > 0 {
            if rest == 0 {
                remove_display(world, item);
                chute.item = None;
                chute.item_position = entry;
            } else {
                item.resize(world, rest);
            }
            chute.dirty = checked.is_none();
        }
    } else if next != old {
        chute.item_position = next;
        chute.dirty = true;
    }
}

fn flush(world: World<'_>, pos: Pos, chute: &mut ChuteBlockEntity) {
    if chute.state.powered.is_some() {
        let side = chute.filter.side(3);
        let [x, _, z] = FACES[usize::from(side)].map(f64::from);
        let mut shown = item_display(
            [
                f64::from(pos.x) + 0.5 + x * 0.484375,
                f64::from(pos.y) + 11.0 / 16.0,
                f64::from(pos.z) + 0.5 + z * 0.484375,
            ],
            filtering::preview_angle(side),
            true,
        );
        shown.scale = 0.24;
        filtering::render(
            world,
            chute.filter.stack.as_ref(),
            &mut chute.filter_display,
            shown,
        );
    }
    if let Some(item) = &mut chute.item {
        if chute.state.facing == DOWN && chute.state.shape == Shape::Window {
            if let Some(&displays) = DISPLAYS.get() {
                let half_angle = chute.item_position * std::f32::consts::FRAC_PI_2;
                let (sin, cos) = half_angle.sin_cos();
                let mut display =
                    item_display(center(pos, f64::from(chute.item_position)), 0, true);
                display.rotation = [sin * cos, cos * sin, sin * sin, cos * cos];
                display.interpolation = 1;
                render_stack(world, displays, item, display);
            }
        } else {
            remove_display(world, item);
            item.clear_display();
        }
    }
    if chute.dirty {
        let mut data = ChuteData {
            item_position: chute.item_position,
            push: chute.air.push,
            pull: chute.air.pull,
            bottom_air_flow_distance: chute.bottom_pull_distance,
            filter: chute.filter.clone(),
            ..ChuteData::default()
        };
        if let Some(item) = &chute.item {
            data.item = item.item.clone();
        }
        if let Ok(bytes) = fastnbt::to_bytes(&data)
            && world.set_entity(pos, &bytes)
        {
            chute.dirty = false;
        }
    }
}

pub fn tick(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, time: u64) {
    if kinetics.chutes.shape_updates.is_empty() && kinetics.chutes.order.is_empty() {
        return;
    }
    for pos in kinetics.chutes.shape_updates.drain() {
        let Some(chute) = kinetics.chutes.entries.get_mut(&pos) else {
            continue;
        };
        let updated = update_chute_state(world, states, pos, chute.state);
        if updated != chute.state
            && let Some(id) = updated.state_id(states)
            && world.write(&[BlockUpdate {
                position: pos,
                state: id,
                flags: if updated.powered.is_some() {
                    content::UPDATE_CLIENTS
                } else {
                    content::UPDATE_ALL
                },
            }]) == 1
        {
            chute.state = updated;
        }
    }
    refresh_airflow(kinetics);
    let order = std::mem::take(&mut kinetics.chutes.order);
    for &pos in &order {
        let Some(mut chute) = kinetics.chutes.entries.remove(&pos) else {
            continue;
        };
        tick_suction(world, states, pos, &mut chute, time);
        show_airflow(world, pos, &chute);
        tick_items(world, states, kinetics, pos, &mut chute);
        let _ = tick_centered_suction(world, states, kinetics, pos, &mut chute);
        flush(world, pos, &mut chute);
        kinetics.chutes.entries.insert(pos, chute);
    }
    kinetics.chutes.order = order;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_pickup_keeps_the_filter_and_released_flow_entry() {
        let state = ChuteState {
            facing: DOWN,
            shape: Shape::Normal,
            wet: false,
            powered: Some(true),
        };
        let item = fastnbt::nbt!({"id": "minecraft:iron_ingot", "count": 3_i32,
            "components": {"minecraft:custom_data": {"ChutePickup": 976_i32}}});
        for (push, pull, position) in [(0.0_f32, 0.0_f32, 1.0_f32), (64.0, 0.0, 0.0)] {
            let raw = HashMap::from([
                ("Item", item.clone()),
                ("ItemPosition", Value::Float(0.5)),
                ("Push", Value::Float(push)),
                ("Pull", Value::Float(pull)),
                ("BottomAirFlowDistance", Value::Float(0.0)),
                ("Filter", fastnbt::nbt!({"id": "minecraft:iron_ingot", "count": 1_i32})),
                ("FilterAmount", Value::Int(3)),
                ("Other", Value::Int(41)),
            ]);
            let bytes = fastnbt::to_bytes(&raw).unwrap();
            let data = fastnbt::from_bytes::<ChuteData>(&bytes).unwrap();
            let mut live = ChuteBlockEntity {
                state,
                item: Some(TransportedItemStack::new(item.clone())),
                item_position: 0.5,
                air: Airflow { push, pull },
                bottom_pull_distance: 0.0,
                pull_dirty: false,
                entity_search_cooldown: 0,
                filter: data.filter,
                filter_display: None,
                dirty: false,
            };
            let image = manual_pickup_image(&bytes, state, Some(&live))
                .unwrap()
                .unwrap();
            assert_eq!(image.item, item);
            assert_eq!(image.position, position);
            live.dirty = true;
            assert!(manual_pickup_image(&bytes, state, Some(&live)).is_none());
            live.dirty = false;
            live.item_position = 0.8;
            assert!(manual_pickup_image(&bytes, state, Some(&live)).is_none());
            let mut malformed = raw.clone();
            malformed.insert("ItemPosition", Value::Int(0));
            assert!(manual_pickup_image(&fastnbt::to_bytes(&malformed).unwrap(), state, None).is_none());
            let mut expected = fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).unwrap();
            expected.insert("Item".into(), Value::Compound(HashMap::new()));
            expected.insert("ItemPosition".into(), Value::Float(position));
            assert_eq!(fastnbt::from_bytes::<HashMap<String, Value>>(&image.nbt).unwrap(), expected);
            assert!(manual_pickup_image(&image.nbt, state, None).unwrap().is_none());
        }
    }

    #[test]
    fn suction_uses_the_release_cutoffs_and_subtracts_the_opposite_push() {
        for (pull, push, range) in [
            (0.0, 128.0, 0.0),
            (16.0, 0.0, 0.5),
            (32.0, 0.0, 1.0),
            (63.0, 0.0, 1.0),
            (64.0, 0.0, 2.0),
            (127.0, 0.0, 2.0),
            (128.0, 0.0, 3.0),
            (64.0, 32.0, 1.0),
        ] {
            assert_eq!(Airflow { push, pull }.pull_range(), range);
        }
    }
}
