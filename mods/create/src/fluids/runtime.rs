//! Create 6.0.10 pipe placement, pressure and connected fluid transport.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, Content, ContentEvent, Placement, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
};

use super::{
    blocks::PipeState,
    fittings::{self, Fitting},
    flow_runtime::{EndpointKind, FlowRuntime},
    hose_pulley, item_drain,
    network_graph::BlockFace,
    open_end_runtime::open_cell,
    pipe_states::{OpenFaces, straight_pipe_axis, update_block_state},
    pump_graph::{PumpTopology, distribute_pressure},
    smart_pipe::{self, SmartPipe},
    spout, tank_runtime,
    valve::{self, ValveState},
};
use crate::{
    CONTENT, COPPER_CASING, DIRECTIONS, EFFECTS, FACES, WRENCH, basin,
    contraption::{Blocks, PaletteEntry},
    face_axis,
    kinetics::{Kind as KineticKind, Kinetics},
    nearest_looking_direction, offset,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Normal(PipeState),
    Encased(OpenFaces),
    Glass { axis: u8, alt: bool, wet: bool },
    Pump { facing: u8, wet: bool },
    Valve(ValveState),
    Smart(smart_pipe::PipeState),
}

struct StateIndex {
    kinds: HashMap<u32, Kind>,
    normal: [[[Option<u32>; 4]; 2]; 64],
    glass: [[[Option<u32>; 2]; 2]; 3],
    pump: [[Option<u32>; 2]; 6],
    water: HashSet<u32>,
    endpoints: HashMap<u32, EndpointKind>,
}

static IDS: OnceLock<StateIndex> = OnceLock::new();

fn index() -> Option<&'static StateIndex> {
    let content = *CONTENT.get()?;
    Some(IDS.get_or_init(|| StateIndex::load(content)))
}

impl StateIndex {
    fn load(content: Content) -> Self {
        let mut result = Self {
            kinds: HashMap::with_capacity(216),
            normal: [[[None; 4]; 2]; 64],
            glass: [[[None; 2]; 2]; 3],
            pump: [[None; 2]; 6],
            water: HashSet::new(),
            endpoints: tank_runtime::state_ids(content)
                .into_iter()
                .map(|id| (id, EndpointKind::Tank))
                .chain(
                    content
                        .state(item_drain::ID)
                        .map(|id| (id, EndpointKind::ItemDrain)),
                )
                .chain(content.state(spout::ID).map(|id| (id, EndpointKind::Spout)))
                .chain(
                    crate::portable_interface::fluid_states(content)
                        .map(|state| (state, EndpointKind::Portable)),
                )
                .chain(super::cei_drain::states(content))
                .chain(super::cei_lantern::states(content))
                .chain(super::cei_printer::states(content))
                .chain(super::cei_blaze::states(content))
                .chain(
                    super::addon_tanks::states(content)
                        .keys()
                        .copied()
                        .map(|state| (state, EndpointKind::Addon(state))),
                )
                .chain(hose_pulley::FACINGS.into_iter().filter_map(|facing| {
                    hose_pulley::state(content, facing).map(|id| (id, EndpointKind::Hose(facing)))
                }))
                .chain(basin::FACINGS.into_iter().filter_map(|face| {
                    content
                        .state(&format!("{}[facing={face}]", basin::ID))
                        .map(|state| (state, EndpointKind::Basin))
                }))
                .collect(),
        };
        for mask in 0..64u8 {
            for wet in [false, true] {
                let pipe = PipeState::from_mask(mask, wet);
                for style in pipe.connector_styles() {
                    if let Some(id) = content.state(&format!(
                        "create:fluid_pipe[{}]",
                        pipe.connector_properties(style)
                    )) {
                        result.kinds.insert(id, Kind::Normal(pipe));
                        result.normal[usize::from(mask)][usize::from(wet)][style] = Some(id);
                    }
                }
            }
            let pipe = PipeState::from_mask(mask, false);
            if let Some(id) = content.state(&format!(
                "create:encased_fluid_pipe[{}]",
                pipe.properties(false)
            )) {
                result.kinds.insert(id, Kind::Encased(pipe.openings));
            }
        }
        for (axis, name) in [(0usize, "x"), (1, "y"), (2, "z")] {
            for alt in [false, true] {
                for wet in [false, true] {
                    if let Some(id) = content.state(&format!(
                        "create:glass_fluid_pipe[axis={name},alt={alt},waterlogged={wet}]"
                    )) {
                        result.kinds.insert(
                            id,
                            Kind::Glass {
                                axis: axis as u8,
                                alt,
                                wet,
                            },
                        );
                        result.glass[axis][usize::from(alt)][usize::from(wet)] = Some(id);
                    }
                }
            }
        }
        for (facing, name) in DIRECTIONS.into_iter().enumerate() {
            for wet in [false, true] {
                if let Some(id) = content.state(&format!(
                    "create:mechanical_pump[facing={name},waterlogged={wet}]"
                )) {
                    result.kinds.insert(
                        id,
                        Kind::Pump {
                            facing: facing as u8,
                            wet,
                        },
                    );
                    result.pump[facing][usize::from(wet)] = Some(id);
                }
            }
        }
        for valve in valve::variants() {
            if let Some(id) = content.state(&format!("{}[{}]", valve::ID, valve.properties())) {
                result.kinds.insert(id, Kind::Valve(valve));
            }
        }
        for pipe in smart_pipe::variants() {
            if let Some(id) = content.state(&format!("{}[{}]", smart_pipe::ID, pipe.properties())) {
                result.kinds.insert(id, Kind::Smart(pipe));
            }
        }
        for (&state, placement) in crate::addon_pumps::states(content) {
            result.kinds.entry(state).or_insert(Kind::Pump {
                facing: placement.facing,
                wet: placement.waterlogged,
            });
        }
        // Existing BlockWorld V1 can read vanilla water blocks. Generic
        // waterlogged states and fluid-state APIs are requested in WS-2-02.
        for level in 0..=15 {
            if let Some(id) = content.state(&format!("minecraft:water[level={level}]")) {
                result.water.insert(id);
            }
        }
        if let Some(id) = content.state("minecraft:water") {
            result.water.insert(id);
        }
        result
    }

    fn normal_id(&self, open: OpenFaces, wet: bool) -> Option<u32> {
        self.normal_model_id(
            PipeState {
                openings: open,
                wet,
            },
            0,
        )
    }

    fn normal_model_id(&self, pipe: PipeState, style: usize) -> Option<u32> {
        let PipeState {
            openings: open,
            wet,
        } = pipe;
        let mask = open
            .into_iter()
            .enumerate()
            .fold(
                0usize,
                |mask, (face, connected)| {
                    if connected { mask | (1 << face) } else { mask }
                },
            );
        self.normal[mask][usize::from(wet)][style]
    }

    fn can_connect_to(&self, neighbor: u32, direction: u8) -> bool {
        self.endpoints
            .get(&neighbor)
            .is_some_and(|kind| kind.accessible(direction ^ 1))
            || self
                .kinds
                .get(&neighbor)
                .is_some_and(|kind| can_connect_to(*kind, direction))
    }

    fn fitting_pipe(&self, state: u32) -> Option<Kind> {
        let pipe = *self.kinds.get(&state)?;
        match pipe {
            Kind::Pump { facing, wet } => {
                (self.pump[usize::from(facing)][usize::from(wet)] == Some(state)).then_some(pipe)
            }
            _ => Some(pipe),
        }
    }
}

pub(crate) fn use_smart_pipe(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let Kind::Smart(pipe) = *index()?.kinds.get(&context.state)? else {
        return None;
    };
    Some(crate::with_world(context.world, |kinetics| {
        SmartPipe::configure(&mut kinetics.smart_pipes, context, pipe)
    }))
}

pub fn use_item_on(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    Some(match index()?.endpoints.get(&context.state)? {
        EndpointKind::Tank => crate::with_world(context.world, |kinetics| {
            tank_runtime::use_item_on(context, &kinetics.fluid_tanks, &mut kinetics.boilers)
        }),
        EndpointKind::ItemDrain => crate::with_world(context.world, |kinetics| {
            item_drain::use_item_on(&mut kinetics.item_drains, context)
        }),
        EndpointKind::Spout
        | EndpointKind::Hose(_)
        | EndpointKind::Basin
        | EndpointKind::Portable
        | EndpointKind::CeiDrain(_)
        | EndpointKind::CeiLantern(_)
        | EndpointKind::CeiPrinter
        | EndpointKind::CeiBlaze(_)
        | EndpointKind::Addon(_) => return None,
    })
}

pub fn is_item_drain(state: u32) -> bool {
    index().is_some_and(|ids| ids.endpoints.get(&state) == Some(&EndpointKind::ItemDrain))
}

pub(crate) fn is_tank(state: u32) -> bool {
    index().is_some_and(|ids| ids.endpoints.get(&state) == Some(&EndpointKind::Tank))
}

pub(crate) fn is_boiler_tank(state: u32) -> bool {
    is_tank(state)
        && CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
            .is_some_and(|selector| selector.starts_with("create:"))
}

pub(super) fn endpoint_kind(state: u32) -> Option<EndpointKind> {
    index()?.endpoints.get(&state).copied()
}

pub fn is_spout(state: u32) -> bool {
    index().is_some_and(|ids| ids.endpoints.get(&state) == Some(&EndpointKind::Spout))
}

/// FluidPipeBlock.canConnectTo for the currently registered Create fluid blocks.
/// Other mod fluid handlers and vanilla cauldron targets need the generic ABI.
fn can_connect_to(kind: Kind, direction: u8) -> bool {
    match kind {
        Kind::Normal(_) => true, // unbracketed regular pipe accepts connection
        Kind::Encased(open) => open[usize::from(direction ^ 1)],
        Kind::Pump { facing, .. } => face_axis(direction) == face_axis(facing),
        Kind::Glass { .. } | Kind::Valve(_) | Kind::Smart(_) => {
            axis_pipe(kind) == Some(face_axis(direction))
        }
    }
}

fn neighbor_connections(world: World<'_>, ids: &StateIndex, pos: Pos) -> Option<OpenFaces> {
    let positions = FACES.map(|vector| offset(pos, vector));
    let mut states = [content::UNLOADED_STATE; 6];
    if !world.read(&positions, &mut states) {
        // Unloaded neighbors do not force a chunk load or reject placement.
        // Normal case is one batched read; fallback runs only at borders.
        for (face, pos) in positions.into_iter().enumerate() {
            let mut neighbor = [content::UNLOADED_STATE];
            states[face] = if world.read(&[pos], &mut neighbor) {
                neighbor[0]
            } else {
                content::UNLOADED_STATE
            };
        }
    }
    Some(std::array::from_fn(|face| {
        let state = states[face];
        ids.can_connect_to(state, face as u8)
            && (!matches!(ids.kinds.get(&state), Some(Kind::Normal(pipe))
                if straight_pipe_axis(pipe.openings) != Some(face_axis(face as u8)))
                || crate::bracket::at(world, positions[face]).is_none())
    }))
}

pub(crate) fn bracket_axis(state: u32) -> Option<Option<u8>> {
    match index()?.kinds.get(&state)? {
        Kind::Normal(pipe) => Some(straight_pipe_axis(pipe.openings)),
        Kind::Glass { axis, .. } => Some(Some(*axis)),
        _ => None,
    }
}

pub(crate) fn bracket_pipe_changed(before: u32, after: u32) -> bool {
    index().is_some_and(
        |ids| match (ids.kinds.get(&before), ids.kinds.get(&after)) {
            (Some(Kind::Normal(before)), Some(Kind::Normal(after))) => before != after,
            (Some(Kind::Glass { .. }), Some(Kind::Glass { .. })) => before != after,
            _ => false,
        },
    )
}

pub(crate) fn use_on_pipe(context: &UseOnBlock<'_>) -> Option<UseResult> {
    if !matches!(context.item, WRENCH | COPPER_CASING)
        || context.sneaking
        || !context.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let world = context.world;
    let pos = context.position;
    let ids = index()?;
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let kind = *ids.kinds.get(&state[0])?;
    let to_regular = |open, preferred, wet| {
        ids.normal_id(
            update_block_state(
                open,
                preferred,
                None,
                neighbor_connections(world, ids, pos)?,
                false,
            ),
            wet,
        )
    };
    let selected = match (context.item, kind) {
        (WRENCH, Kind::Normal(pipe)) => {
            let face = face_axis(context.face);
            let axis = straight_pipe_axis(pipe.openings)
                .unwrap_or_else(|| closest_perpendicular_axis(context.face, context.hit));
            if face == axis {
                return None;
            }
            ids.glass[usize::from(axis)][0][usize::from(pipe.wet)]
        }
        (WRENCH, Kind::Glass { axis, wet, .. }) => {
            let open = std::array::from_fn(|face| face_axis(face as u8) == axis);
            let positive_face = [5, 1, 3][usize::from(axis)];
            to_regular(open, positive_face, wet)
        }
        (WRENCH, Kind::Encased(open)) => {
            let preferred = open
                .iter()
                .position(|&open| open)
                .map_or(1, |face| face as u8);
            to_regular(open, preferred, false)
        }
        (COPPER_CASING, Kind::Normal(pipe)) => encased_state(pipe.openings),
        (COPPER_CASING, Kind::Glass { axis, .. }) => {
            encased_state(std::array::from_fn(|face| face_axis(face as u8) == axis))
        }
        _ => return None,
    };

    // FlowRuntime keeps each connection at the same position and face across a state swap.
    if !selected.is_some_and(|state| {
        world.write(&[BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
    }) {
        return Some(UseResult::Fail);
    }
    if context.item == COPPER_CASING
        && matches!(kind, Kind::Normal(_))
        && let Some(effects) = EFFECTS.get()
    {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5),
            "minecraft:block.copper.place",
            SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    Some(UseResult::Success)
}

fn closest_perpendicular_axis(clicked: u8, hit: [f32; 3]) -> u8 {
    let mut closest = (f32::INFINITY, 1);
    for (face, normal) in FACES.into_iter().enumerate() {
        let axis = face_axis(face as u8);
        if axis != face_axis(clicked) {
            let distance = hit
                .into_iter()
                .zip(normal)
                .map(|(coordinate, offset)| {
                    let delta = coordinate - (0.5 + offset as f32);
                    delta * delta
                })
                .sum();
            if distance < closest.0 {
                closest = (distance, axis);
            }
        }
    }
    closest.1
}

fn encased_state(openings: OpenFaces) -> Option<u32> {
    let pipe = PipeState {
        openings,
        wet: false,
    };
    CONTENT.get()?.state(&format!(
        "create:encased_fluid_pipe[{}]",
        pipe.properties(false)
    ))
}

pub(super) fn hose_pipe_neighbors(world: World<'_>, pos: Pos) -> Option<OpenFaces> {
    neighbor_connections(world, index()?, pos)
}

fn current_water(world: World<'_>, ids: &StateIndex, pos: Pos) -> Option<bool> {
    let mut states = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut states) {
        return None;
    }
    Some(ids.water.contains(&states[0]))
}

pub(crate) fn addon_pump_placement(
    world: World<'_>,
    pos: Pos,
    look: u8,
    sneak: bool,
) -> Option<moddedmc_api::services::create_fluid_pumps::Placement> {
    let ids = index()?;
    Some(moddedmc_api::services::create_fluid_pumps::Placement {
        facing: pump_facing(look, sneak, neighbor_connections(world, ids, pos)?),
        waterlogged: current_water(world, ids, pos)?,
    })
}

/// FluidPipeBlock.getStateForPlacement, GlassFluidPipeBlock.getStateForPlacement,
/// and the basic PumpBlock.getStateForPlacement axis rule.
///
/// For pipes, the host-specific FluidState and fluid capability checks are
/// intentionally kept behind neighbor_connections / current_water.
pub fn placed_state(args: &Placement<'_>) -> Option<u32> {
    let ids = index()?;
    let kind = *ids.kinds.get(&args.state)?;
    let look = nearest_looking_direction(args.yaw, args.pitch);
    let wet = if matches!(kind, Kind::Smart(_)) {
        args.world.fluid_id(args.position)? == "minecraft:water"
    } else {
        current_water(args.world, ids, args.position)?
    };
    match kind {
        Kind::Normal(_) => {
            let neighbors = neighbor_connections(args.world, ids, args.position)?;
            let connections = update_block_state([false; 6], look, None, neighbors, false);
            ids.normal_id(connections, wet)
        }
        Kind::Glass { .. } => {
            // AxisPipeBlock inherits RotatedPillarBlock.getStateForPlacement:
            // axis is clicked face, unlike FluidPipeBlock's preferred look.
            ids.glass[usize::from(face_axis(args.face))][0][usize::from(wet)]
        }
        Kind::Pump { .. } => {
            let neighbors = neighbor_connections(args.world, ids, args.position)?;
            let facing = pump_facing(look, args.sneak, neighbors);
            ids.pump[usize::from(facing)][usize::from(wet)]
        }
        Kind::Valve(_) => {
            let facing = if args.sneak { look } else { look ^ 1 };
            let pipe = neighbor_connections(args.world, ids, args.position)?;
            let states = crate::states()?;
            let positions = FACES.map(|direction| offset(args.position, direction));
            let mut neighbors = [content::UNLOADED_STATE; 6];
            args.world.read(&positions, &mut neighbors);
            let shaft = std::array::from_fn(|side| {
                states
                    .kind(neighbors[side])
                    .is_some_and(|kind| kind.has_shaft_towards(side as u8 ^ 1))
            });
            let along_first = valve_alignment(
                face_axis(facing),
                face_axis(nearest_looking_direction(args.yaw, 0.0)),
                shaft,
                pipe,
            );
            let valve = ValveState {
                facing,
                along_first,
                enabled: false,
                wet,
            };
            CONTENT
                .get()?
                .state(&format!("{}[{}]", valve::ID, valve.properties()))
        }
        Kind::Smart(_) => {
            let connected = neighbor_connections(args.world, ids, args.position)?;
            let pipe = smart_pipe::PipeState::placed(args.yaw, look, connected, wet);
            CONTENT
                .get()?
                .state(&format!("{}[{}]", smart_pipe::ID, pipe.properties()))
        }
        Kind::Encased(_) => Some(args.state),
    }
}

fn valve_alignment(facing_axis: u8, look_axis: u8, shaft: OpenFaces, pipe: OpenFaces) -> bool {
    if facing_axis == 1 {
        let prefer_x = shaft[4] || shaft[5] || pipe[2] || pipe[3];
        let prefer_z = shaft[2] || shaft[3] || pipe[4] || pipe[5];
        return if prefer_x == prefer_z {
            look_axis == 0
        } else {
            prefer_x
        };
    }
    let perpendicular = if facing_axis == 0 { 3 } else { 5 };
    let prefer_vertical_shaft =
        shaft[0] || shaft[1] || pipe[perpendicular] || pipe[perpendicular ^ 1];
    (facing_axis == 0) == prefer_vertical_shaft
}

/// PumpBlock.getStateForPlacement: the default is nearest-looking opposite
/// (nearest-looking when sneaking); when unsneaked, prefer a connected fluid
/// direction on a different axis. Same-distance choices use the last face.
fn pump_facing(look: u8, sneak: bool, connected: OpenFaces) -> u8 {
    let target = if sneak { look } else { look ^ 1 };
    if sneak {
        return target;
    }
    let mut closest: Option<(u8, u8)> = None;
    for direction in 0..6u8 {
        if !connected[usize::from(direction)] {
            continue;
        }
        let distance = if direction == target {
            0
        } else if direction == (target ^ 1) {
            4
        } else {
            2
        };
        if closest.is_none_or(|(_, best_distance)| distance <= best_distance) {
            closest = Some((direction, distance));
        }
    }
    match closest {
        Some((direction, _)) if face_axis(direction) != face_axis(target) => direction,
        _ => target,
    }
}

/// FluidPipeBlock.updateShape-like recomputation for a loaded neighbor event.
/// Content V1 does not identify the triggering face; unlike Java updateShape,
/// we must check all six faces (ignore=None).
pub(crate) fn event(world: World<'_>, kinetics: &mut Kinetics, event: &ContentEvent) {
    let Some(ids) = index() else { return };
    let current = ids.kinds.get(&event.state).copied();
    let previous = ids.kinds.get(&event.previous).copied();
    let pipes = &mut kinetics.smart_pipes;
    match current {
        Some(Kind::Smart(pipe)) => SmartPipe::event(pipes, world, event, Some(pipe)),
        _ if pipes.contains_key(&event.position) => SmartPipe::event(pipes, world, event, None),
        _ => {}
    }
    if matches!(
        event.reason,
        content::NEIGHBOR_CHANGED | content::MOVED_STATE_CHANGED
    ) {
        refresh_pipe(world, event.position, event.state);
    }

    let pos = event.position;
    if (matches!(previous, Some(Kind::Valve(_))) || matches!(current, Some(Kind::Valve(_))))
        && (event.reason == content::UNLOADED || !matches!(current, Some(Kind::Valve(_))))
        && let Some(pointer) = kinetics.valve_pointers.remove(&pos)
    {
        pointer.clear(world);
    }
    let fittings = &mut kinetics.pipe_fittings;
    let has_fittings =
        ids.fitting_pipe(event.state).is_some() || ids.fitting_pipe(event.previous).is_some();
    if event.reason == content::UNLOADED {
        if has_fittings {
            fittings.clear(world, pos);
        }
    } else if has_fittings {
        refresh_fittings(world, ids, fittings, pos);
    }
    if event.reason != content::NEIGHBOR_CHANGED
        && (current.is_some()
            || previous.is_some()
            || ids.endpoints.contains_key(&event.state)
            || ids.endpoints.contains_key(&event.previous))
    {
        for direction in FACES {
            refresh_fittings(world, ids, fittings, offset(pos, direction));
        }
    }
}

fn axis_pipe(pipe: Kind) -> Option<u8> {
    match pipe {
        Kind::Glass { axis, .. } => Some(axis),
        Kind::Smart(pipe) => Some(pipe.axis()),
        Kind::Valve(valve) => Some(valve.pipe_axis()),
        _ => None,
    }
}

fn drain_endpoint(endpoint: Option<EndpointKind>, side: u8) -> bool {
    endpoint.is_some_and(|endpoint| {
        !matches!(endpoint, EndpointKind::Hose(_)) && endpoint.accessible(side ^ 1)
    })
}

/// StraightPipeFluidTransportBehaviour adds fittings to the base pipe-body model.
fn straight_fitting(
    pipe: Kind,
    axis: u8,
    side: u8,
    neighbor: Option<Kind>,
    endpoint: Option<EndpointKind>,
) -> Option<Fitting> {
    if matches!(neighbor, Some(Kind::Pump { facing, .. }) if facing == side ^ 1) {
        return None;
    }
    if drain_endpoint(endpoint, side) {
        return (neighbor.and_then(axis_pipe) != Some(axis)).then_some(Fitting::Drain);
    }
    if matches!(pipe, Kind::Valve(_)) || matches!(neighbor, Some(Kind::Normal(_))) {
        return None;
    }
    if !matches!(pipe, Kind::Glass { .. }) && matches!(neighbor, Some(Kind::Glass { .. })) {
        return Some(Fitting::Rim);
    }
    (neighbor.and_then(axis_pipe) != Some(axis)).then_some(Fitting::Rim)
}

#[derive(Default)]
struct FittingNeighbor {
    kind: Option<Kind>,
    endpoint: Option<EndpointKind>,
    bracketed: bool,
}

/// StandardPipeFluidTransportBehaviour gives every open face an arm.
fn normal_fitting(straight: bool, side: u8, neighbor: FittingNeighbor) -> (bool, Option<Fitting>) {
    let FittingNeighbor {
        kind,
        endpoint,
        bracketed,
    } = neighbor;
    if matches!(kind, Some(Kind::Pump { facing, .. }) if facing == side ^ 1) {
        return (true, None);
    }
    if drain_endpoint(endpoint, side) {
        return (true, Some(Fitting::Drain));
    }
    match kind {
        Some(Kind::Normal(other))
            if !bracketed || straight_pipe_axis(other.openings) == Some(face_axis(side)) =>
        {
            (!straight, None)
        }
        Some(other @ (Kind::Pump { .. } | Kind::Smart(_) | Kind::Valve(_)))
            if can_connect_to(other, side) =>
        {
            (true, None)
        }
        _ => (true, Some(Fitting::Rim)),
    }
}

fn refresh_fittings(
    world: World<'_>,
    ids: &'static StateIndex,
    fittings: &mut fittings::Active,
    pos: Pos,
) {
    let topology = LoadedTopology { world, states: ids };
    let Some((state, pipe)) = topology
        .read(pos)
        .and_then(|(state, _)| Some((state, ids.fitting_pipe(state)?)))
    else {
        fittings.clear(world, pos);
        return;
    };
    let (needed, style) = fittings_for(pipe, |side| {
        let neighbor = offset(pos, FACES[side]);
        topology
            .read(neighbor)
            .map(|(state, kind)| FittingNeighbor {
                kind,
                endpoint: topology.endpoint(state),
                bracketed: matches!((pipe, kind), (Kind::Normal(_), Some(Kind::Normal(other)))
                    if straight_pipe_axis(other.openings) != Some(face_axis(side as u8)))
                    && crate::bracket::at(world, neighbor).is_some(),
            })
            .unwrap_or_default()
    });
    if let Kind::Normal(pipe) = pipe
        && let Some(next) = ids.normal_model_id(pipe, style)
        && next != state
    {
        world.write(&[BlockUpdate {
            position: pos,
            state: next,
            flags: content::UPDATE_CLIENTS | content::UPDATE_KNOWN_SHAPE,
        }]);
    }
    for (side, next) in needed.into_iter().enumerate() {
        fittings.set(world, pos, side as u8, next);
    }
}

fn fittings_for(
    pipe: Kind,
    mut neighbor: impl FnMut(usize) -> FittingNeighbor,
) -> ([Option<Fitting>; 6], usize) {
    if let Kind::Normal(pipe) = pipe {
        let straight = straight_pipe_axis(pipe.openings).is_some();
        let mut style = 0;
        let parts = std::array::from_fn(|side| {
            if !pipe.openings[side] {
                return None;
            }
            let (detailed, part) = normal_fitting(straight, side as u8, neighbor(side));
            if straight && detailed {
                style |= 1 << (side % 2);
            }
            part
        });
        return (parts, style);
    }
    if let Kind::Encased(openings) = pipe {
        let parts = std::array::from_fn(|side| {
            (openings[side] && drain_endpoint(neighbor(side).endpoint, side as u8))
                .then_some(Fitting::DrainWithConnector)
        });
        return (parts, 0);
    }
    if let Kind::Pump { facing, .. } = pipe {
        let parts = std::array::from_fn(|side| {
            let direction = side as u8;
            if face_axis(direction) != face_axis(facing) {
                return None;
            }
            let FittingNeighbor { kind, endpoint, .. } = neighbor(side);
            // PumpBlockEntity keeps drains and suppresses ordinary rims.
            (!matches!(kind, Some(Kind::Pump { facing, .. }) if facing == direction ^ 1)
                && drain_endpoint(endpoint, direction))
            .then_some(Fitting::DrainWithConnector)
        });
        return (parts, 0);
    }
    let Some(axis) = axis_pipe(pipe) else {
        return ([None; 6], 0);
    };
    let parts = std::array::from_fn(|side| {
        if face_axis(side as u8) != axis {
            return None;
        }
        let FittingNeighbor { kind, endpoint, .. } = neighbor(side);
        straight_fitting(pipe, axis, side as u8, kind, endpoint)
    });
    (parts, 0)
}

pub(crate) fn mounted_fittings(blocks: &Blocks) -> fittings::MountedPipes {
    let Some(ids) = index() else {
        return fittings::MountedPipes::default();
    };
    if !blocks.palette.iter().any(|entry| {
        matches!(
            entry.name.as_str(),
            super::blocks::PIPE
                | super::blocks::GLASS_PIPE
                | super::blocks::ENCASED_PIPE
                | super::blocks::PUMP
                | smart_pipe::ID
                | valve::ID
        )
    }) {
        return fittings::MountedPipes::default();
    }
    let palette: Vec<_> = blocks.palette.iter().map(PaletteEntry::state).collect();
    let states: HashMap<_, _> = blocks
        .block_list
        .iter()
        .filter_map(|block| Some((block.local_pos(), (palette[block.palette_index()]?, block))))
        .collect();
    let mut result = fittings::MountedPipes::default();
    for (i, block) in blocks.block_list.iter().enumerate() {
        let local = block.local_pos();
        let Some(state) = palette[block.palette_index()] else {
            continue;
        };
        let Some(pipe) = ids.fitting_pipe(state) else {
            continue;
        };
        let (needed, style) = fittings_for(pipe, |side| {
            let [dx, dy, dz] = FACES[side];
            let [x, y, z] = local;
            states
                .get(&[x + dx, y + dy, z + dz])
                .map(|(state, block)| FittingNeighbor {
                    kind: ids.kinds.get(state).copied(),
                    endpoint: ids.endpoints.get(state).copied(),
                    bracketed: matches!(pipe, Kind::Normal(_))
                        && block
                            .nbt
                            .as_ref()
                            .and_then(crate::bracket::Attachment::saved)
                            .is_some(),
                })
                .unwrap_or_default()
        });
        if let Kind::Normal(pipe) = pipe
            && let Some(visual) = ids.normal_model_id(pipe, style)
            && visual != state
        {
            result.visual_states.insert(i, visual);
        }
        result.parts.extend(
            needed
                .into_iter()
                .enumerate()
                .filter_map(|(side, fitting)| {
                    Some(fittings::Mounted::new(local, side as u8, fitting?))
                }),
        );
    }
    result
}

pub(crate) fn refresh_pipe(world: World<'_>, pos: Pos, state: u32) {
    let Some(ids) = index() else { return };
    // Ignore unrelated Create/vanilla neighbor events without world lookups.
    let Some(Kind::Normal(previous)) = ids.kinds.get(&state).copied() else {
        return;
    };
    let mut current = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut current)
        || current[0] != state
        || crate::bracket::at(world, pos).is_some()
    {
        return;
    }
    let Some(neighbors) = neighbor_connections(world, ids, pos) else {
        return;
    };
    let preferred = previous
        .openings
        .into_iter()
        .position(|open| open)
        .unwrap_or(1) as u8;
    let next = update_block_state(previous.openings, preferred, None, neighbors, false);
    if next == previous.openings {
        return;
    }
    let Some(next_id) = ids.normal_id(next, previous.wet) else {
        return;
    };
    world.write(&[BlockUpdate {
        position: pos,
        state: next_id,
        flags: content::UPDATE_ALL,
    }]);
}

fn describe(kind: Kind) -> String {
    match kind {
        Kind::Normal(state) => format!("create:fluid_pipe[{}]", state.properties(true)),
        Kind::Encased(openings) => format!(
            "create:encased_fluid_pipe[{}]",
            PipeState {
                openings,
                wet: false
            }
            .properties(false)
        ),
        Kind::Glass { axis, alt, wet } => format!(
            "create:glass_fluid_pipe[axis={},alt={alt},waterlogged={wet}]",
            ["x", "y", "z"][usize::from(axis)]
        ),
        Kind::Pump { facing, wet } => format!(
            "create:mechanical_pump[facing={},waterlogged={wet}]",
            DIRECTIONS[usize::from(facing)]
        ),
        Kind::Valve(valve) => format!("{}[{}]", valve::ID, valve.properties()),
        Kind::Smart(pipe) => format!("{}[{}]", smart_pipe::ID, pipe.properties()),
    }
}

/// Read the exact registered fluid state for the administrator diagnostic.
/// This does not mutate the world or force chunk loading.
pub fn inspect(world: World<'_>, pos: Pos) -> Option<String> {
    let ids = index()?;
    let mut current = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut current) {
        return None;
    }
    if let Some(kind) = ids.endpoints.get(&current[0]) {
        let tank = if *kind == EndpointKind::Tank {
            tank_runtime::canonical(world, pos)?.1
        } else {
            kind.load(world, pos)?
        };
        return Some(format!(
            "{}{}",
            CONTENT.get()?.describe_state(current[0])?,
            tank_runtime::describe(&tank)
        ));
    }
    let kind = *ids.kinds.get(&current[0])?;
    if crate::addon_pumps::states(*CONTENT.get()?).contains_key(&current[0]) {
        return CONTENT.get()?.describe_state(current[0]);
    }
    Some(describe(kind))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PumpSource {
    pos: Pos,
    facing: u8,
    speed: f32,
}

#[derive(Default)]
struct WorldPressure {
    pumps: Vec<PumpSource>,
    /// PipeConnection pressure (inbound, outward) by position and face.
    faces: HashMap<(Pos, u8), [f32; 2]>,
    flow: FlowRuntime,
}

static PRESSURES: Mutex<Option<HashMap<usize, WorldPressure>>> = Mutex::new(None);

pub(crate) fn has_transport(state: u32) -> bool {
    index().is_some_and(|ids| ids.kinds.contains_key(&state))
}

pub(crate) fn completed_inbound(
    world: World<'_>,
    pos: Pos,
    matches: impl Fn(&super::pipe_connection::FluidStack) -> bool,
) -> bool {
    let cache = PRESSURES.lock().unwrap_or_else(PoisonError::into_inner);
    cache
        .as_ref()
        .and_then(|worlds| worlds.get(&world.id()))
        .is_some_and(|pressure| pressure.flow.completed_inbound(pos, matches))
}

/// Read-only block topology from the currently loaded server world.
pub(super) struct LoadedTopology<'a> {
    pub(super) world: World<'a>,
    states: &'static StateIndex,
}

impl LoadedTopology<'_> {
    pub(super) fn endpoint(&self, state: u32) -> Option<EndpointKind> {
        self.states.endpoints.get(&state).copied()
    }

    pub(super) fn is_transport(&self, state: u32) -> bool {
        self.states.kinds.contains_key(&state)
    }

    fn read(&self, pos: Pos) -> Option<(u32, Option<Kind>)> {
        let mut current = [content::UNLOADED_STATE];
        if !self.world.read(&[pos], &mut current) || current[0] == content::UNLOADED_STATE {
            return None;
        }
        Some((current[0], self.states.kinds.get(&current[0]).copied()))
    }

    fn closed_valve(&self, pos: Pos) -> bool {
        matches!(self.read(pos), Some((_, Some(Kind::Valve(valve)))) if !valve.enabled)
    }
}

fn pipe_faces(kind: Kind) -> Option<OpenFaces> {
    match kind {
        Kind::Normal(pipe) => Some(pipe.openings),
        Kind::Encased(open) => Some(open),
        Kind::Pump { .. } => None,
        Kind::Glass { .. } | Kind::Valve(_) | Kind::Smart(_) => {
            let axis = axis_pipe(kind)?;
            Some(std::array::from_fn(|face| face_axis(face as u8) == axis))
        }
    }
}

impl PumpTopology for LoadedTopology<'_> {
    fn is_loaded(&self, pos: Pos) -> bool {
        self.read(pos).is_some()
    }

    fn pipe_faces(&self, pos: Pos) -> Option<OpenFaces> {
        pipe_faces(self.read(pos)?.1?)
    }

    fn has_valid_endpoint(&self, pipe: Pos, face: u8, pull: bool) -> bool {
        if usize::from(face) >= FACES.len() {
            return false;
        }
        let connected = offset(pipe, FACES[usize::from(face)]);
        let Some((state, kind)) = self.read(connected) else {
            return false;
        };
        match kind {
            // PumpBlockEntity.hasReachedValidEndpoint: two pumps can meet
            // only along their fluid axes and when facing transfer oppositely.
            Some(Kind::Pump { facing, .. }) if face_axis(facing) == face_axis(face) => {
                let neighbor_front = facing == (face ^ 1);
                return (!neighbor_front) != pull;
            }
            // A neighboring Create transport is not an open-world source.
            Some(_) => return false,
            None => {}
        }
        if let Some(kind) = self.states.endpoints.get(&state) {
            kind.accessible(face ^ 1)
        } else {
            open_cell(
                self.world,
                BlockFace {
                    pos: pipe,
                    side: face,
                },
            )
            .is_some()
        }
    }
}

fn add_pressure(map: &mut HashMap<(Pos, u8), [f32; 2]>, face: super::pump_graph::PressureFace) {
    let slot = map.entry((face.pos, face.face)).or_insert([0.0, 0.0]);
    slot[usize::from(!face.inbound)] += face.pressure;
}

/// Recompute pump-induced PipeConnection pressure after the kinetic tick,
/// only when absolute RPM, topology, or a pump's facing changes. Java
/// PumpBlockEntity.onSpeedChanged similarly ignores sign-only changes.
/// Advance fluid networks after the pump pressure update.
pub fn pressure_tick(
    world: World<'_>,
    kinetics: &mut Kinetics,
    events: &[ContentEvent],
    valve_changed: bool,
) {
    let Some(states) = index() else { return };
    let mut pumps: Vec<_> = kinetics
        .positions(|kind| matches!(kind, KineticKind::Pump(_)))
        .into_iter()
        .filter_map(|pos| {
            let be = kinetics.get(pos)?;
            let KineticKind::Pump(facing) = be.kind else {
                return None;
            };
            let speed = be.get_speed().abs();
            speed
                .is_finite()
                .then_some(PumpSource { pos, facing, speed })
        })
        .collect();
    pumps.extend(
        crate::addon_pumps::sources(world, events)
            .into_iter()
            .map(|(pos, facing, speed)| PumpSource { pos, facing, speed }),
    );
    pumps.sort_by_key(|pump| (pump.pos.x, pump.pos.y, pump.pos.z, pump.facing));

    let topology_changed = events.iter().any(|event| {
        if event.reason == content::STATE_CHANGED
            && states.endpoints.get(&event.previous) == Some(&EndpointKind::Portable)
            && crate::portable_interface::same_port(event.previous, event.state)
        {
            return false;
        }
        if event.reason == content::STATE_CHANGED
            && matches!(
                (states.kinds.get(&event.previous), states.kinds.get(&event.state)),
                (Some(Kind::Normal(before)), Some(Kind::Normal(after))) if before == after
            )
        {
            return false;
        }
        [event.previous, event.state]
            .into_iter()
            .any(|state| states.kinds.contains_key(&state) || states.endpoints.contains_key(&state))
    });
    let refresh = {
        let cache = PRESSURES.lock().unwrap_or_else(PoisonError::into_inner);
        valve_changed
            || topology_changed
            || cache
                .as_ref()
                .and_then(|worlds| worlds.get(&world.id()))
                .is_none_or(|before| before.pumps != pumps)
    };
    let topology = LoadedTopology { world, states };
    let faces = refresh.then(|| {
        let mut faces = HashMap::new();
        for pump in &pumps {
            if pump.speed == 0.0 {
                continue;
            }
            for side in [pump.facing, pump.facing ^ 1] {
                let pull = side != pump.facing;
                for face in distribute_pressure(
                    &topology, pump.pos, side, pull, pump.speed,
                    16, // CFluids.mechanicalPumpRange default (configurable in Java)
                ) {
                    add_pressure(&mut faces, face);
                }
            }
        }
        faces
    });
    let refreshed_filters: Vec<_> = kinetics
        .smart_pipes
        .iter_mut()
        .filter_map(|(&pos, pipe)| pipe.tick(world, pos).then_some(pos))
        .collect();
    let mut cache = PRESSURES.lock().unwrap_or_else(PoisonError::into_inner);
    let pressure = cache
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    if let Some(faces) = faces {
        let closed_valves: HashSet<_> = kinetics
            .positions(|kind| matches!(kind, KineticKind::Valve(_)))
            .into_iter()
            .filter(|&pos| topology.closed_valve(pos))
            .collect();
        pressure.flow.update_pressure(
            faces
                .iter()
                .filter(|((pos, _), _)| !closed_valves.contains(pos))
                .map(|(&(pos, face), &values)| (pos, face, values))
                .chain(
                    pumps
                        .iter()
                        .filter(|pump| pump.speed > 0.0)
                        .flat_map(|pump| {
                            [
                                (pump.pos, pump.facing, [0.0, pump.speed]),
                                (pump.pos, pump.facing ^ 1, [pump.speed, 0.0]),
                            ]
                        }),
                ),
        );
        pressure.pumps = pumps;
        pressure.faces = faces;
    }
    for position in refreshed_filters {
        pressure.flow.reset_filter(position);
    }
    let mut mounted = if kinetics.portable_interfaces.has_loaded() {
        super::mounted_transfer::DockedFluids::collect(
            world,
            &mut kinetics.bes,
            &mut kinetics.train_runtime,
        )
    } else {
        super::mounted_transfer::DockedFluids::default()
    };
    pressure.flow.tick(
        &topology,
        &kinetics.fluid_tanks,
        &mut kinetics.hose_pulleys,
        &mut kinetics.boilers,
        &kinetics.smart_pipes,
        &mut mounted,
    );
    let changed = std::mem::take(&mut mounted.changed);
    let extensions = std::mem::take(&mut mounted.extensions);
    drop(mounted);
    kinetics.portable_interfaces.sync(world, extensions);
    use crate::portable_interface::Controller;
    let trains = changed
        .into_iter()
        .filter_map(|controller| match controller {
            Controller::Actuator(pos) => {
                if let Some(be) = kinetics.bes.get_mut(&pos) {
                    be.dirty = true;
                }
                None
            }
            Controller::Train(id) => Some(id),
        });
    kinetics.train_runtime.save_dock_cargo(world, trains);
}

pub fn tick_valves(world: World<'_>, kinetics: &mut Kinetics) -> bool {
    let Some((states, content)) = index().zip(CONTENT.get()) else {
        return false;
    };
    let topology = LoadedTopology { world, states };
    let mut changed = false;
    for pos in kinetics.positions(|kind| matches!(kind, KineticKind::Valve(_))) {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let rpm = be.get_speed();
        let pointer = be.valve.get_or_insert_with(Default::default);
        let previous = *pointer;
        let enabled = pointer.advance(rpm);
        let pointer = *pointer;
        be.dirty |= pointer != previous;
        let Some((_, Some(Kind::Valve(mut valve)))) = topology.read(pos) else {
            continue;
        };
        kinetics
            .valve_pointers
            .entry(pos)
            .or_default()
            .show(world, pos, valve, pointer);
        let Some(enabled) = enabled.filter(|&enabled| enabled != valve.enabled) else {
            continue;
        };
        valve.enabled = enabled;
        if let Some(state) = content.state(&format!("{}[{}]", valve::ID, valve.properties())) {
            changed |= world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: content::UPDATE_ALL,
            }]) == 1;
        }
    }
    changed
}

/// Pending engine ABI integration, show computed pressure as the two
/// Create/NeoForge directional values for each pipe face.
pub fn pressure_text(world: World<'_>, pos: Pos) -> String {
    let cache = PRESSURES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pressure) = cache.as_ref().and_then(|worlds| worlds.get(&world.id())) else {
        return String::new();
    };
    let mut parts = Vec::new();
    for (face, name) in DIRECTIONS.into_iter().enumerate() {
        if let Some([inbound, outward]) = pressure.faces.get(&(pos, face as u8))
            && (*inbound != 0.0 || *outward != 0.0)
        {
            parts.push(format!("{name}={inbound:.2}/{outward:.2}"));
        }
    }
    if parts.is_empty() {
        " Pressure(none)".into()
    } else {
        format!(" Pressure({})", parts.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, add_pressure, can_connect_to, describe, pipe_faces, pump_facing};
    use crate::fluids::pump_graph::PressureFace;
    use moddedmc_api::Pos;
    use std::collections::HashMap;

    #[test]
    fn pump_geometry_is_not_a_traversable_pipe_and_glass_has_two_axis_faces() {
        assert!(
            pipe_faces(Kind::Pump {
                facing: 1,
                wet: false
            })
            .is_none()
        );
        let horizontal = pipe_faces(Kind::Glass {
            axis: 0,
            alt: true,
            wet: false,
        })
        .unwrap();
        assert_eq!(horizontal, [false, false, false, false, true, true]);
    }

    #[test]
    fn pressure_values_accumulate_inbound_and_outward_independently() {
        let pos = Pos { x: 1, y: 2, z: 3 };
        let mut pressures = HashMap::new();
        add_pressure(
            &mut pressures,
            PressureFace {
                pos,
                face: 0,
                inbound: true,
                pressure: 32.0,
            },
        );
        add_pressure(
            &mut pressures,
            PressureFace {
                pos,
                face: 0,
                inbound: false,
                pressure: 16.0,
            },
        );
        add_pressure(
            &mut pressures,
            PressureFace {
                pos,
                face: 0,
                inbound: true,
                pressure: 8.0,
            },
        );
        assert_eq!(pressures.get(&(pos, 0)), Some(&[40.0, 16.0]));
    }

    #[test]
    fn state_diagnostics_preserve_all_create_properties() {
        let mut openings = [false; 6];
        openings[4] = true;
        openings[5] = true;
        let normal = Kind::Normal(super::PipeState {
            openings,
            wet: true,
        });
        assert_eq!(
            describe(normal),
            "create:fluid_pipe[down=false,up=false,north=false,south=false,west=true,east=true,waterlogged=true]"
        );
        assert_eq!(
            describe(Kind::Encased(openings)),
            "create:encased_fluid_pipe[down=false,up=false,north=false,south=false,west=true,east=true]"
        );
        assert_eq!(
            describe(Kind::Glass {
                axis: 1,
                alt: true,
                wet: false
            }),
            "create:glass_fluid_pipe[axis=y,alt=true,waterlogged=false]"
        );
        assert_eq!(
            describe(Kind::Pump {
                facing: 4,
                wet: true
            }),
            "create:mechanical_pump[facing=west,waterlogged=true]"
        );
    }

    #[test]
    fn source_pipe_neighbor_rules_match_axis_and_encased_openings() {
        assert!(can_connect_to(
            Kind::Normal(super::PipeState {
                openings: [false; 6],
                wet: false
            }),
            4
        ));
        assert!(!can_connect_to(Kind::Encased([false; 6]), 5));
        let mut encased = [false; 6];
        encased[4] = true;
        assert!(can_connect_to(Kind::Encased(encased), 5));
        assert!(!can_connect_to(Kind::Encased(encased), 4));
        assert!(can_connect_to(
            Kind::Glass {
                axis: 0,
                alt: false,
                wet: false
            },
            4
        ));
        assert!(!can_connect_to(
            Kind::Glass {
                axis: 0,
                alt: true,
                wet: false
            },
            2
        ));
        assert!(can_connect_to(
            Kind::Pump {
                facing: 3,
                wet: false
            },
            2
        ));
        assert!(!can_connect_to(
            Kind::Pump {
                facing: 3,
                wet: true
            },
            0
        ));
    }
    #[test]
    fn pump_uses_opposite_look_until_a_cross_axis_neighbor_is_present() {
        assert_eq!(pump_facing(4, false, [false; 6]), 5);
        assert_eq!(pump_facing(4, true, [false; 6]), 4);
        let mut connected = [false; 6];
        connected[2] = true;
        assert_eq!(pump_facing(4, false, connected), 2);
        connected[5] = true;
        assert_eq!(pump_facing(4, false, connected), 5);
        assert_eq!(pump_facing(4, true, connected), 4);
    }
    #[test]
    fn pump_tie_breaking_matches_java_direction_iteration() {
        let mut connected = [false; 6];
        connected[0] = true;
        connected[3] = true;
        assert_eq!(pump_facing(4, false, connected), 3);
    }
}
