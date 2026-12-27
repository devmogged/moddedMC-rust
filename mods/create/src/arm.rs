//! Mechanical Arm placement and item transfer from Create 6.0.10.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, Content, EntitySnapshot, Placement, ShapeBox, State, World},
    entities::Entity,
    interaction::{BlockUseResult, Stack, UseBlock, UseOnBlock, UseResult},
};
use serde::{Deserialize, Serialize};

use crate::{
    STACKS, StateIds, WRENCH,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_movement::can_transport_objects,
    filtering::{self, Extraction},
    kinetics::{FACES, Kind, Kinetics, offset},
    processing_recipes::item_id,
};

mod campfire;
mod jukebox;
mod vanilla;

pub(crate) const ID: &str = "create:mechanical_arm";
const UP: u8 = 1;
const LAZY_TICKS: u64 = 10;
const SETTINGS: &str = "CreateArm";

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let shape = [
        ShapeBox {
            min: [2, 0, 2],
            max: [14, 10, 14],
        },
        ShapeBox {
            min: [3, 0, 3],
            max: [13, 14, 13],
        },
        ShapeBox {
            min: [0, 0, 0],
            max: [16, 6, 16],
        },
    ];
    let ceiling_shape = shape.map(|bounds| ShapeBox {
        min: [bounds.min[0], 16 - bounds.max[1], bounds.min[2]],
        max: [bounds.max[0], 16 - bounds.min[1], bounds.max[2]],
    });
    let states = [false, true].map(|ceiling| State {
        properties: properties(ceiling),
        physical: "minecraft:copper_block",
        model: "create:block/mechanical_arm/block",
        rotating_model: "create:block/mechanical_arm/cog",
        x: if ceiling { 180 } else { 0 },
        y: 0,
        orientation: if ceiling {
            [1., 0., 0., 0.]
        } else {
            [0., 0., 0., 1.]
        },
        shape: if ceiling { &ceiling_shape } else { &shape },
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Mechanical Arm",
            entity: ID,
            item_model: "create:item/mechanical_arm",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

const fn properties(ceiling: bool) -> &'static str {
    if ceiling {
        "ceiling=true"
    } else {
        "ceiling=false"
    }
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for ceiling in [false, true] {
        states.add(content, ID, properties(ceiling), Some(Kind::Arm(ceiling)));
    }
}

pub(crate) fn placed(args: Placement<'_>, states: &StateIds) -> Option<u32> {
    states.lookup(&format!("{ID}[{}]", properties(args.face == UP)))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum PointType {
    Basin,
    Belt,
    BlazeBurner,
    Campfire,
    Chute,
    Composter,
    Crafter,
    CrushingWheels,
    Deployer,
    Depot,
    Funnel,
    Jukebox,
    Millstone,
    Packager,
    RespawnAnchor,
    Addon(String),
}

impl From<PointType> for String {
    fn from(point: PointType) -> Self {
        match point {
            PointType::Basin => "basin",
            PointType::Belt => "belt",
            PointType::BlazeBurner => "blaze_burner",
            PointType::Campfire => "campfire",
            PointType::Chute => "chute",
            PointType::Composter => "composter",
            PointType::Crafter => "crafter",
            PointType::CrushingWheels => "crushing_wheels",
            PointType::Deployer => "deployer",
            PointType::Depot => "depot",
            PointType::Funnel => "funnel",
            PointType::Jukebox => "jukebox",
            PointType::Millstone => "millstone",
            PointType::Packager => "packager",
            PointType::RespawnAnchor => "respawn_anchor",
            PointType::Addon(name) => return name,
        }
        .to_owned()
    }
}

impl TryFrom<String> for PointType {
    type Error = &'static str;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        Ok(match name.as_str() {
            "basin" => Self::Basin,
            "belt" => Self::Belt,
            "blaze_burner" => Self::BlazeBurner,
            "campfire" => Self::Campfire,
            "chute" => Self::Chute,
            "composter" => Self::Composter,
            "crafter" => Self::Crafter,
            "crushing_wheels" => Self::CrushingWheels,
            "deployer" => Self::Deployer,
            "depot" => Self::Depot,
            "funnel" => Self::Funnel,
            "jukebox" => Self::Jukebox,
            "millstone" => Self::Millstone,
            "packager" => Self::Packager,
            "respawn_anchor" => Self::RespawnAnchor,
            _ if name
                .split_once(':')
                .is_some_and(|(namespace, path)| !namespace.is_empty() && !path.is_empty()) =>
            {
                Self::Addon(name)
            }
            _ => return Err("invalid arm point type"),
        })
    }
}

impl PointType {
    fn at(world: World<'_>, states: &StateIds, pos: Pos) -> Option<Self> {
        let state = crate::belt_tunnel::read(world, pos);
        if let Some(point) = vanilla::at(state) {
            return Some(match point {
                vanilla::Endpoint::Composter => Self::Composter,
                vanilla::Endpoint::Anchor => Self::RespawnAnchor,
            });
        }
        if jukebox::matches(state) {
            return Some(Self::Jukebox);
        }
        if campfire::matches(state) {
            return Some(Self::Campfire);
        }
        if crate::logistics_packager::is_package_machine(state) {
            return Some(Self::Packager);
        }
        if crate::blaze_burner::is_burner(state) {
            return Some(Self::BlazeBurner);
        }
        if let Some(&funnel) = states.funnels.get(&state) {
            return funnel.is_arm_point().then_some(Self::Funnel);
        }
        if states.chutes.contains_key(&state) {
            return Some(Self::Chute);
        }
        if states.crusher_controllers.contains_key(&state) {
            return Some(Self::CrushingWheels);
        }
        match states.kind(state) {
            Some(Kind::Belt(belt))
                if can_transport_objects(belt)
                    && !states
                        .tunnels
                        .contains_key(&crate::belt_tunnel::read(world, offset(pos, [0, 1, 0]))) =>
            {
                Some(Self::Belt)
            }
            Some(Kind::Crafter(_)) => Some(Self::Crafter),
            Some(Kind::Deployer { .. }) => Some(Self::Deployer),
            Some(Kind::Millstone) => Some(Self::Millstone),
            _ => match states.by_id.get(&state).map(|entry| entry.block) {
                Some(crate::basin::ID) => Some(Self::Basin),
                Some(crate::depot::ID) => Some(Self::Depot),
                _ => addon_name(state).map(|name| Self::Addon(name.to_owned())),
            },
        }
    }

    fn can_take(&self) -> bool {
        !matches!(
            self,
            Self::Funnel
                | Self::Crafter
                | Self::CrushingWheels
                | Self::BlazeBurner
                | Self::Campfire
                | Self::RespawnAnchor
                | Self::Addon(_)
        )
    }

    fn can_take_at(&self, world: World<'_>, pos: Pos) -> bool {
        match self {
            Self::Addon(name) => {
                let state = crate::belt_tunnel::read(world, pos);
                crate::addon_arm_io::name(state) == Some(name.as_str())
                    || crate::addon_arm::can_take(state, name)
            }
            _ => self.can_take(),
        }
    }

    fn insert(
        &self,
        world: World<'_>,
        kinetics: &mut Kinetics,
        pos: Pos,
        item: &Value,
        simulate: bool,
    ) -> (i32, Option<Value>) {
        if let Self::Addon(name) = self {
            if crate::addon_arm_io::name(crate::belt_tunnel::read(world, pos))
                == Some(name.as_str())
            {
                return crate::addon_arm_io::insert(world, pos, name, item, simulate)
                    .unwrap_or((0, None));
            }
            return crate::addon_arm::insert(world, pos, name, item, simulate).unwrap_or((0, None));
        }
        if *self == Self::Jukebox {
            return (
                i32::from(simulate && jukebox::offer(world, pos, item).is_some()),
                None,
            );
        }
        if *self == Self::Campfire {
            return (
                i32::from(simulate && campfire::offer(world, pos, item).is_some()),
                None,
            );
        }
        if *self == Self::Composter {
            return (
                vanilla::put_compost(world, pos, item, simulate).unwrap_or(0),
                None,
            );
        }
        if *self == Self::RespawnAnchor {
            return (
                vanilla::charge(world, pos, item, simulate).unwrap_or(0),
                None,
            );
        }
        if *self == Self::BlazeBurner {
            return crate::blaze_burner::insert_from_arm(
                world,
                &mut kinetics.blaze_burners,
                pos,
                item,
                simulate,
            )
            .map_or((0, None), |replacement| (1, replacement));
        }
        let transport = TransportedItemStack::new(item.clone());
        let accepted = if *self == Self::Funnel {
            crate::funnel::insert_from_arm(world, kinetics, pos, &transport, simulate)
        } else {
            crate::funnel::insert(world, kinetics, pos, UP, &transport, simulate)
        };
        (accepted, None)
    }
}

// Native endpoints settle their actual output against this exact same paying hand.
fn paid_hand(
    setup: &Context<'_>,
    expected_hand: Option<&Value>,
    next: &Arm,
) -> Option<(EntitySnapshot, Vec<u8>)> {
    let snapshot = setup.world.entity_snapshot(setup.pos)?;
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let Some(Value::Compound(saved_arm)) = fields.get("Arm") else {
        return None;
    };
    if saved_arm.get("HeldItem") != expected_hand {
        return None;
    }
    fields.insert("Arm".into(), fastnbt::to_value(next).ok()?);
    let replacement = fastnbt::to_bytes(&fields).ok()?;
    Some((snapshot, replacement))
}

fn addon_name(state: u32) -> Option<&'static str> {
    crate::addon_arm::name(state).or_else(|| crate::addon_arm_io::name(state))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Selection {
    pub(crate) pos: [i32; 3],
    pub(crate) kind: PointType,
    take: bool,
}

impl Selection {
    fn target(&self, anchor: Pos) -> Option<Pos> {
        let [x, y, z] = self.pos;
        if !in_range(self.pos, crate::server_settings::mechanical_arm_range()) {
            return None;
        }
        Some(Pos {
            x: anchor.x.checked_add(x)?,
            y: anchor.y.checked_add(y)?,
            z: anchor.z.checked_add(z)?,
        })
    }

    fn position(&self) -> Pos {
        let [x, y, z] = self.pos;
        Pos { x, y, z }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Setup {
    dimension: String,
    points: Vec<Selection>,
}

fn in_range([x, y, z]: [i32; 3], range: i32) -> bool {
    i64::from(x)
        .pow(2)
        .saturating_add(i64::from(y).pow(2))
        .saturating_add(i64::from(z).pow(2))
        < i64::from(range).pow(2)
}

// Keep settings-backed reach separate from the serialized point-count budget.
const MAX_POINTS: usize =
    (crate::release_settings::MECHANICAL_ARM_RANGE.default * 2 + 1).pow(3) as usize;

fn load_setup(item: &Value, dimension: &str) -> Setup {
    filtering::settings(item, SETTINGS)
        .and_then(|fields| fastnbt::from_value::<Setup>(&Value::Compound(fields.clone())).ok())
        .filter(|setup| setup.dimension == dimension && setup.points.len() <= MAX_POINTS)
        .unwrap_or_else(|| Setup {
            dimension: dimension.to_owned(),
            points: Vec::new(),
        })
}

fn edit_point(
    mut setup: Setup,
    mut item: Value,
    held: &mut Stack<'_>,
    pos: Pos,
    kind: PointType,
    clear: bool,
    can_take: bool,
) -> Option<&'static str> {
    let pos = [pos.x, pos.y, pos.z];
    let entry = setup.points.iter().position(|point| point.pos == pos);
    let status = if let Some(index) = entry.filter(|_| clear) {
        setup.points.remove(index);
        "Point removed"
    } else if let Some(index) = entry {
        let point = &mut setup.points[index];
        point.take = can_take && !point.take;
        point.kind = kind;
        if point.take {
            "Take items here"
        } else {
            "Deposit items here"
        }
    } else if setup.points.len() < MAX_POINTS {
        // The source creates a deposit point and immediately cycles it on the first click.
        let take = can_take;
        setup.points.push(Selection { pos, kind, take });
        if take {
            "Take items here"
        } else {
            "Deposit items here"
        }
    } else {
        return None;
    };
    let Value::Compound(data) = fastnbt::to_value(&setup).ok()? else {
        return None;
    };
    *filtering::settings_mut(&mut item, SETTINGS)? = data;
    held.write(&fastnbt::to_bytes(&item).ok()?)
        .then_some(status)
}

pub(crate) fn pre_use(context: &UseOnBlock<'_>) -> Option<UseResult> {
    if context.item != ID {
        return None;
    }
    let state = crate::belt_tunnel::read(context.world, context.position);
    (vanilla::at(state).is_some()
        || campfire::matches(state)
        || jukebox::matches(state)
        || crate::logistics_packager::is_package_machine(state)
        || addon_name(state).is_some())
    .then_some(UseResult::SkipBlockUse)
}

pub(crate) fn select_custom(
    context: &mut UseBlock<'_>,
    states: &StateIds,
) -> Option<BlockUseResult> {
    if !context.with_item || !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let kind = PointType::at(context.world, states, context.position)?;
    let item = fastnbt::from_bytes::<Value>(&context.stack.read()?).ok()?;
    if item_id(&item) != Some(ID) {
        return None;
    }
    let setup = load_setup(&item, context.world.dimension_id()?);
    let can_take = kind.can_take_at(context.world, context.position);
    if let Some(status) = edit_point(
        setup,
        item,
        &mut context.stack,
        context.position,
        kind,
        context.sneaking,
        can_take,
    ) {
        context.action_bar(status);
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Fail)
    }
}

pub(crate) fn select(context: &mut UseOnBlock<'_>, states: &StateIds) -> UseResult {
    let Some(player) = context.player.filter(|player| player.may_build()) else {
        return UseResult::Fail;
    };
    let Some(bytes) = context.stack.read() else {
        return UseResult::Fail;
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(&bytes) else {
        return UseResult::Fail;
    };
    let Some(dimension) = context.world.dimension_id() else {
        return UseResult::Fail;
    };
    let setup = load_setup(&item, dimension);
    let pos = context.position;
    if let Some(kind) = PointType::at(context.world, states, pos) {
        let can_take = kind.can_take_at(context.world, pos);
        let Some(status) = edit_point(
            setup,
            item,
            &mut context.stack,
            pos,
            kind,
            context.sneaking,
            can_take,
        ) else {
            return UseResult::Fail;
        };
        context.action_bar(status);
        return UseResult::Success;
    }

    let Some(step) = FACES.get(usize::from(context.face)) else {
        return UseResult::Fail;
    };
    let placed = if states
        .replaceable
        .contains(&crate::belt_tunnel::read(context.world, pos))
    {
        pos
    } else {
        offset(pos, *step)
    };
    let mut outside = 0;
    let points = setup
        .points
        .into_iter()
        .filter_map(|point| {
            let target = point.position();
            let [Some(x), Some(y), Some(z)] = [
                target.x.checked_sub(placed.x),
                target.y.checked_sub(placed.y),
                target.z.checked_sub(placed.z),
            ] else {
                outside += 1;
                return None;
            };
            let pos = [x, y, z];
            if !in_range(pos, crate::server_settings::mechanical_arm_range()) {
                outside += 1;
                return None;
            }
            if point.take && !point.kind.can_take_at(context.world, target) {
                return None;
            }
            (PointType::at(context.world, states, target).as_ref() == Some(&point.kind))
                .then_some(Selection { pos, ..point })
        })
        .collect();
    crate::with_world(context.world, |kinetics| {
        kinetics
            .pending_arm_points
            .insert((player.id(), placed), PendingPoints { points, outside });
    });
    UseResult::Pass
}

pub(crate) struct PendingPoints {
    points: Vec<Selection>,
    outside: usize,
}

pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos) {
    let summary = crate::with_world(world, |kinetics| {
        let PendingPoints { points, outside } =
            kinetics.pending_arm_points.remove(&(player.id(), pos))?;
        let input = points.iter().filter(|point| point.take).count();
        let output = points.len() - input;
        kinetics.placed_arm_points.push((pos, points));
        Some((input, output, outside))
    });
    if let Some(((input, output, outside), player)) = summary.zip(player.as_player()) {
        placement_status(player, input, output, outside);
    }
}

fn placement_status(player: moddedmc_api::Player<'_>, input: usize, output: usize, outside: usize) {
    let (key, fallback, color, args, plain) = if outside > 0 {
        (
            "create.mechanical_arm.points_outside_range",
            "%1$s selected interaction point(s) removed due to range limitations.",
            "red",
            vec![outside.to_string()],
            format!("{outside} selected interaction point(s) removed due to range limitations."),
        )
    } else if input + output > 0 {
        (
            "create.mechanical_arm.summary",
            "Mechanical Arm has %1$s input(s) and %2$s output(s).",
            "white",
            vec![input.to_string(), output.to_string()],
            format!("Mechanical Arm has {input} input(s) and {output} output(s)."),
        )
    } else {
        return;
    };
    let component =
        serde_json::json!({"translate":key,"fallback":fallback,"color":color,"with":args});
    if !moddedmc_api::lifecycle::require()
        .is_ok_and(|chat| chat.send_component(player, &component.to_string(), true))
    {
        player.action_bar(&plain);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    #[default]
    SearchInputs,
    MoveToInput,
    SearchOutputs,
    MoveToOutput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    #[default]
    RoundRobin,
    ForcedRoundRobin,
    PreferFirst,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct Arm {
    pub(crate) interaction_points: Vec<Selection>,
    phase: Phase,
    mode: Mode,
    pub(crate) movement_progress: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) held_item: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) target_point_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_input: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_output: Option<usize>,
}

impl Default for Arm {
    fn default() -> Self {
        Self {
            interaction_points: Vec::new(),
            phase: Phase::SearchInputs,
            mode: Mode::RoundRobin,
            movement_progress: 1.0,
            held_item: None,
            target_point_index: None,
            last_input: None,
            last_output: None,
        }
    }
}

impl Arm {
    pub(crate) fn take_held(self) -> Option<Value> {
        self.held_item
    }

    fn phase(&mut self, phase: Phase, target: Option<usize>) {
        self.phase = phase;
        self.target_point_index = target;
        self.movement_progress = 0.0;
    }

    fn valid_target(&self, setup: &Context<'_>, index: usize) -> Option<(&Selection, Pos)> {
        let point = self.interaction_points.get(index)?;
        let target = point.target(setup.pos)?;
        if point.take && !point.kind.can_take_at(setup.world, target) {
            return None;
        }
        let valid = match &point.kind {
            PointType::Addon(name) => {
                addon_name(crate::belt_tunnel::read(setup.world, target)) == Some(name.as_str())
            }
            _ => PointType::at(setup.world, setup.states, target).as_ref() == Some(&point.kind),
        };
        valid.then_some((point, target))
    }

    fn amount_fit(&self, setup: &Context<'_>, kinetics: &mut Kinetics, value: &Value) -> i32 {
        let amount = count(value);
        let mut remaining = amount;
        for (i, _) in self.interaction_points.iter().enumerate() {
            if let Some((point, target)) = self.valid_target(setup, i)
                && !point.take
            {
                // The arm_io contract consumes exactly one. Simulate that
                // unit even when the source offers a stack of filled containers.
                let single = matches!(&point.kind, PointType::Addon(_))
                    && crate::addon_arm_io::name(crate::belt_tunnel::read(setup.world, target))
                        .is_some();
                let offered = with_count(value, if single { 1 } else { remaining });
                let (accepted, returned) =
                    point
                        .kind
                        .insert(setup.world, kinetics, target, &offered, true);
                // A returned container needs the arm's only carried stack.
                if returned.is_some() {
                    return if amount == remaining {
                        accepted
                    } else {
                        amount - remaining
                    };
                }
                remaining -= accepted;
                if remaining <= 0 {
                    break;
                }
            }
        }
        amount - remaining.max(0)
    }

    fn choose(
        &self,
        setup: &Context<'_>,
        take: bool,
        last: &mut Option<usize>,
        mut fits: impl FnMut(&Selection, Pos) -> bool,
    ) -> Option<usize> {
        let start = if self.mode == Mode::PreferFirst {
            0
        } else {
            last.map_or(0, |i| i.saturating_add(1))
        };
        let candidates = self
            .interaction_points
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, point)| point.take == take);
        let limit = if self.mode == Mode::ForcedRoundRobin {
            1
        } else {
            self.interaction_points.len()
        };
        for (idx, _) in candidates.take(limit) {
            if let Some((point, target)) = self.valid_target(setup, idx)
                && fits(point, target)
            {
                *last = self.interaction_points[idx + 1..]
                    .iter()
                    .any(|point| point.take == take)
                    .then_some(idx);
                return Some(idx);
            }
        }
        if self.mode != Mode::ForcedRoundRobin {
            *last = None;
        }
        None
    }

    fn step(
        &mut self,
        setup: &Context<'_>,
        kinetics: &mut Kinetics,
        speed: f32,
        time: u64,
    ) -> (bool, bool) {
        let previous_progress = self.movement_progress;
        self.movement_progress =
            (self.movement_progress + speed.abs().min(256.0) / 1024.0).clamp(0.0, 1.0);
        let changed = previous_progress != self.movement_progress;
        if self.movement_progress < 1.0 {
            if self.phase == Phase::MoveToInput
                && let Some((point, target)) = self
                    .target_point_index
                    .and_then(|i| self.valid_target(setup, i))
                && point.kind == PointType::Belt
            {
                belt_inventory::lock_segment(kinetics, target);
            }
            if self.phase != Phase::SearchOutputs
                || self.movement_progress < 0.5
                || !time.is_multiple_of(LAZY_TICKS)
            {
                return (changed, false);
            }
        }
        match self.phase {
            Phase::SearchInputs => {
                if setup.world.has_neighbor_signal(setup.pos) {
                    return (changed, false);
                }
                let mut last = self.last_input;
                let next = self.choose(setup, true, &mut last, |point, target| {
                    extract(setup.world, kinetics, target, &point.kind, 64, true, None)
                        .is_some_and(|item| self.amount_fit(setup, kinetics, &item) > 0)
                });
                self.last_input = last;
                if next.is_some() {
                    self.phase(Phase::MoveToInput, next);
                    return (true, false);
                }
            }
            Phase::MoveToInput => {
                if let Some((point, target)) = self
                    .target_point_index
                    .and_then(|i| self.valid_target(setup, i))
                    && let Some(sample) =
                        extract(setup.world, kinetics, target, &point.kind, 64, true, None)
                {
                    let amount = self.amount_fit(setup, kinetics, &sample);
                    if amount > 0 && point.kind == PointType::Jukebox {
                        let mut next = self.clone();
                        next.held_item = Some(sample.clone());
                        next.phase(Phase::SearchOutputs, None);
                        if jukebox::take(setup, target, &sample, &next) {
                            *self = next;
                            return (true, false);
                        }
                    } else if amount > 0 {
                        self.held_item = extract(
                            setup.world,
                            kinetics,
                            target,
                            &point.kind,
                            amount,
                            false,
                            Some(&sample),
                        );
                    }
                }
                self.phase(
                    if self.held_item.is_some() {
                        Phase::SearchOutputs
                    } else {
                        Phase::SearchInputs
                    },
                    None,
                );
                return (true, false);
            }
            Phase::SearchOutputs => {
                if let Some(item) = &self.held_item {
                    let mut last = self.last_output;
                    let next = self.choose(setup, false, &mut last, |point, target| {
                        point
                            .kind
                            .insert(setup.world, kinetics, target, item, true)
                            .0
                            > 0
                    });
                    self.last_output = last;
                    if next.is_some() {
                        self.phase(Phase::MoveToOutput, next);
                        return (true, false);
                    }
                }
            }
            Phase::MoveToOutput => {
                if let Some(item) = &self.held_item
                    && let Some((point, target)) = self
                        .target_point_index
                        .and_then(|i| self.valid_target(setup, i))
                    && matches!(point.kind, PointType::Jukebox | PointType::Campfire)
                {
                    let mut next = self.clone();
                    let remaining = count(item) - 1;
                    next.held_item = (remaining > 0).then(|| with_count(item, remaining));
                    next.phase(
                        if next.held_item.is_some() {
                            Phase::SearchOutputs
                        } else {
                            Phase::SearchInputs
                        },
                        None,
                    );
                    let paid = if point.kind == PointType::Campfire {
                        campfire::put(setup, target, item, &next)
                    } else {
                        jukebox::put(setup, target, item, &next)
                    };
                    if paid {
                        *self = next;
                        return (true, true);
                    }
                    self.phase(Phase::SearchOutputs, None);
                    return (true, false);
                }
                let mut deposited = false;
                if let Some(item) = self.held_item.take() {
                    let (accepted, replacement) = self
                        .target_point_index
                        .and_then(|i| self.valid_target(setup, i))
                        .map_or((0, None), |(point, target)| {
                            point
                                .kind
                                .insert(setup.world, kinetics, target, &item, false)
                        });
                    deposited = accepted > 0;
                    let remaining = count(&item) - accepted;
                    self.held_item = replacement
                        .or_else(|| (remaining > 0).then(|| with_count(&item, remaining)));
                }
                self.phase(
                    if self.held_item.is_some() {
                        Phase::SearchOutputs
                    } else {
                        Phase::SearchInputs
                    },
                    None,
                );
                return (true, deposited);
            }
        }
        (changed, false)
    }
}

struct Context<'a> {
    world: World<'a>,
    pos: Pos,
    states: &'a StateIds,
}

fn extract(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    kind: &PointType,
    amount: i32,
    simulate: bool,
    expected: Option<&Value>,
) -> Option<Value> {
    if *kind == PointType::Jukebox {
        if !simulate || amount <= 0 {
            return None;
        }
        return jukebox::sample(world, pos);
    }
    if *kind == PointType::Composter {
        return vanilla::take_compost(world, pos, amount, simulate, expected);
    }
    if let PointType::Addon(name) = kind {
        let state = crate::belt_tunnel::read(world, pos);
        return if crate::addon_arm_io::name(state) == Some(name.as_str()) {
            crate::addon_arm_io::extract(world, pos, name, amount, simulate, expected)
        } else {
            crate::addon_arm::extract(world, pos, name, amount, simulate, expected)
        };
    }
    crate::funnel::extract_at(
        world,
        kinetics,
        pos,
        UP,
        Extraction::up_to(amount),
        simulate,
    )
}

/// The clean stopped Arm and the complete saved subcompound must describe
/// the identical owned stack and phase. Keep every other block field and
/// every unrelated Arm field; reset exactly the existing manual-use phase.
fn ordinary_manual_image(
    mut fields: HashMap<String, Value>,
    live: &Arm,
) -> Option<(Arm, Vec<u8>)> {
    if !matches!(live.phase, Phase::SearchOutputs | Phase::MoveToOutput)
        || live.held_item.is_none()
        || fields.get("Arm") != Some(&fastnbt::to_value(live).ok()?)
        || fields.get("Speed") != Some(&Value::Float(0.0))
    {
        return None;
    }
    let mut next = live.clone();
    next.held_item = None;
    next.phase(Phase::SearchInputs, None);
    fields.insert("Arm".into(), fastnbt::to_value(&next).ok()?);
    Some((next, fastnbt::to_bytes(&fields).ok()?))
}

fn ordinary_manual_take(context: &UseBlock<'_>, arm: &mut Arm) -> BlockUseResult {
    // The staging guard is still live during useItemOn, even for an empty
    // physical hand. Ask for useWithoutItem before using the existing
    // durable give+cell operation, which expressly rejects a staged hand.
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(player) = context.player else {
        return BlockUseResult::Consume;
    };
    if crate::manual_machine_pickup::selected_empty(player) != Some(true) {
        return BlockUseResult::Consume;
    }
    let world = context.world;
    let pos = context.position;
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state {
        return BlockUseResult::Consume;
    }
    let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&expected.nbt) else {
        return BlockUseResult::Consume;
    };
    let Some((next, replacement)) = ordinary_manual_image(fields, arm) else {
        return BlockUseResult::Consume;
    };
    if !arm.held_item.as_ref().is_some_and(|item| {
        crate::manual_machine_pickup::give(world, pos, player, &expected, &replacement, item)
    }) {
        // Native Fail permits the old item route. This selected decline
        // must consume the action with no separate give, debit or reset.
        return BlockUseResult::Consume;
    }
    *arm = next;
    BlockUseResult::Success
}

pub(crate) fn use_block(context: &UseBlock<'_>, kinetics: &mut Kinetics) -> BlockUseResult {
    let Some(be) = kinetics.get_mut(context.position) else {
        return BlockUseResult::TryEmptyHand;
    };
    let ordinary = context.main_hand
        && !context.creative
        && !context.sneaking
        && !be.dirty
        && be.speed == 0.0
        && crate::states().and_then(|states| states.kind(context.state)) == Some(be.kind)
        && matches!(be.kind, Kind::Arm(_))
        && context.stack.count() == 0
        && context.player.is_some_and(|player| {
            player.may_build()
                && player.player_inventory_item(40).is_none()
                && player.player_selected_slot().is_some_and(|slot| {
                    slot < 9 && player.player_inventory_item(slot).is_none()
                })
        });
    let Some(arm) = be.arm.as_mut() else {
        return BlockUseResult::TryEmptyHand;
    };
    if ordinary
        && matches!(arm.phase, Phase::SearchOutputs | Phase::MoveToOutput)
        && arm.held_item.is_some()
    {
        return ordinary_manual_take(context, arm);
    }
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    if item.as_ref().and_then(item_id) == Some(WRENCH)
        && context.player.is_some_and(|player| player.may_build())
    {
        arm.mode = match arm.mode {
            Mode::RoundRobin => Mode::ForcedRoundRobin,
            Mode::ForcedRoundRobin => Mode::PreferFirst,
            Mode::PreferFirst => Mode::RoundRobin,
        };
        context.action_bar(match arm.mode {
            Mode::RoundRobin => "Round Robin",
            Mode::ForcedRoundRobin => "Forced Round Robin",
            Mode::PreferFirst => "Prefer First",
        });
    } else if let Some(item) = &arm.held_item {
        if !fastnbt::to_bytes(item)
            .ok()
            .is_some_and(|bytes| context.give(&bytes))
        {
            return BlockUseResult::Fail;
        }
        arm.held_item = None;
        arm.phase(Phase::SearchInputs, None);
    } else {
        return BlockUseResult::TryEmptyHand;
    }
    be.dirty = true;
    BlockUseResult::Success
}

pub(crate) fn tick(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, time: u64) {
    kinetics.pending_arm_points.clear();
    for (pos, points) in std::mem::take(&mut kinetics.placed_arm_points) {
        if let Some(be) = kinetics.get_mut(pos)
            && let Some(arm) = be.arm.as_mut()
        {
            arm.interaction_points = points;
            be.dirty = true;
        }
    }
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Arm);
    for &pos in &positions {
        let Some((mut arm, speed, Kind::Arm(ceiling))) = kinetics
            .get_mut(pos)
            .and_then(|be| Some((be.arm.take()?, be.get_speed(), be.kind)))
        else {
            continue;
        };
        let (changed, deposited) = arm.step(&Context { world, pos, states }, kinetics, speed, time);
        kinetics
            .arm_displays
            .entry(pos)
            .or_default()
            .render(world, pos, ceiling, &arm);
        if let Some(be) = kinetics.get_mut(pos) {
            if deposited && let Some(owner) = &mut be.advancement_owner {
                owner.award(world, "create:mechanical_arm");
            }
            be.arm = Some(arm);
            be.dirty |= changed;
        }
    }
    kinetics.recycle_positions(positions);
    for (pos, item) in kinetics.dropped_arms.drain(..) {
        if let Some(stacks) = STACKS.get()
            && let Ok(bytes) = fastnbt::to_bytes(&item)
        {
            let center = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
            stacks.spawn(world, center, [0.0; 3], &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_arm_range_is_a_strict_three_dimensional_distance() {
        let config = crate::release_settings::StartupSettings::read(
            &"[logistics]\nmechanicalArmRange = 8".parse().unwrap(),
        );
        let default = crate::release_settings::StartupSettings::DEFAULT.mechanical_arm_range;
        assert_eq!(default, 5);
        assert_eq!(config.mechanical_arm_range, 8);
        assert!(in_range([4, 0, 0], default));
        assert!(!in_range([5, 0, 0], default));
        assert!(!in_range([3, 4, 0], default));
        assert!(in_range([6, 0, 0], config.mechanical_arm_range));
        assert!(!in_range([8, 0, 0], config.mechanical_arm_range));
        assert!(!in_range([i32::MIN, i32::MAX, 1024], i32::MAX));
    }

    #[test]
    fn ordinary_stopped_arm_returns_only_its_exact_saved_marked_stack() {
        let item = fastnbt::nbt!({
            "id": "minecraft:amethyst_shard", "count": 2i32,
            "components": {"minecraft:custom_data": {"ArmManual": 7601i32}}
        });
        let live = Arm {
            phase: Phase::MoveToOutput,
            held_item: Some(item.clone()),
            movement_progress: 0.25,
            target_point_index: Some(1),
            last_input: Some(0),
            last_output: Some(1),
            ..Arm::default()
        };
        let fields = HashMap::from([
            ("Arm".into(), fastnbt::to_value(&live).unwrap()),
            ("Speed".into(), Value::Float(0.0)),
            ("Unknown".into(), Value::Int(73)),
        ]);
        let (next, replacement) = ordinary_manual_image(fields.clone(), &live).unwrap();
        assert_eq!(next.phase, Phase::SearchInputs);
        assert_eq!(next.movement_progress, 0.0);
        assert_eq!(next.last_input, live.last_input);
        assert_eq!(next.last_output, live.last_output);
        assert_eq!(next.mode, live.mode);
        assert_eq!(next.held_item, None);
        assert_eq!(next.target_point_index, None);
        assert_eq!(live.target_point_index, Some(1));
        assert_eq!(live.held_item, Some(item));
        let mut expected = fields.clone();
        expected.insert("Arm".into(), fastnbt::to_value(&next).unwrap());
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap(),
            expected
        );
        let mut moving = fields.clone();
        moving.insert("Speed".into(), Value::Float(1.0));
        assert!(ordinary_manual_image(moving, &live).is_none());
        let mut wrong = fields;
        wrong.insert("Arm".into(), fastnbt::to_value(Arm::default()).unwrap());
        assert!(ordinary_manual_image(wrong, &live).is_none());
    }

    #[test]
    fn vanilla_composting_is_bidirectional_but_an_anchor_is_not_an_input() {
        let composter = PointType::try_from("composter".to_owned()).unwrap();
        let anchor = PointType::try_from("respawn_anchor".to_owned()).unwrap();
        assert!(composter.can_take());
        assert!(!anchor.can_take());
        assert_eq!(String::from(composter), "composter");
        assert_eq!(String::from(anchor), "respawn_anchor");
    }
}
