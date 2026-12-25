//! Train Signal block state and its boundary on a directed railway edge.
use super::{
    carriage::Train,
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    math::Vec3,
    railway, runtime,
    save::RailwayData,
    sections::{self, Cut, Sections},
    signal_intersections::{Links, Section},
    station,
    targeting::{self, Selection, TargetUse, coords, pos, state_at},
};
use crate::display_model::ModelDisplay;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, ShapeBox, State, World},
    interaction::{ItemUse, ItemUseResult, UseOnBlock, UseResult},
    saved_data::{Key, SavedData},
    services::create_tracks::SignalAspect as Aspect,
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

pub(crate) const ID: &str = "create:track_signal";
const PROPERTIES: [&str; 4] = [
    "type=entry_signal,powered=false",
    "type=entry_signal,powered=true",
    "type=cross_signal,powered=false",
    "type=cross_signal,powered=true",
];
const BLINK_PERIOD: i32 = 40;
const RED_TICKS: i32 = 3;
static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();
static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Signal {
    position: [i32; 3],
    target: Selection,
    axis: [i8; 3],
    powered: bool,
    cross: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct Signals {
    #[serde(rename = "Signals")]
    signals: Vec<Signal>,
}

#[derive(Default)]
struct Indicator {
    shown: Option<Aspect>,
    on: ModelDisplay,
    off: ModelDisplay,
}

impl Indicator {
    fn clear(&mut self, world: World<'_>) {
        self.on.clear(world);
        self.off.clear(world);
    }

    fn show(&mut self, world: World<'_>, pos: Pos, aspect: Aspect) {
        if self.shown == Some(aspect) {
            return;
        }
        self.clear(world);
        self.shown = Some(aspect);
        let transform = ItemDisplay {
            position: coords(pos).map(|n| f64::from(n) + 0.5),
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
            context: 0,
            interpolation: 0,
        };
        // SignalState.isRedLight selects the same two partials for Entry and Cross signals.
        for (display, lit, model, window) in [
            (
                &mut self.on,
                true,
                "create:moddedmc/parts/track_signal/on",
                [BLINK_PERIOD, 0, RED_TICKS],
            ),
            (
                &mut self.off,
                false,
                "create:moddedmc/parts/track_signal/off",
                [BLINK_PERIOD, RED_TICKS, BLINK_PERIOD],
            ),
        ] {
            if aspect != Aspect::Invalid && (aspect == Aspect::Red) != lit {
                continue;
            }
            let mut custom = HashMap::new();
            if lit {
                custom.insert("moddedmc:display_full_block_light", fastnbt::Value::Byte(1));
            }
            if aspect == Aspect::Invalid {
                custom.insert(
                    "moddedmc:display_tick_window",
                    fastnbt::Value::IntArray(fastnbt::IntArray::new(window.to_vec())),
                );
            }
            let stack = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {"minecraft:item_model": model, "minecraft:custom_data": custom}
            });
            if let Ok(bytes) = fastnbt::to_bytes(&stack) {
                display.show_stack(world, model, &bytes, &transform);
            }
        }
    }
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    saved: SavedData,
) -> Result<(), RegistrationError> {
    let key = saved.register(registry, "create_signals")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)?;
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Train Signal",
            item_model: "create:block/track_signal/item",
            entity: ID,
            states: &std::array::from_fn::<_, 4, _>(|i| State {
                properties: PROPERTIES[i],
                physical: "minecraft:stone",
                model: if i < 2 {
                    "create:block/track_signal/block_entry_signal"
                } else {
                    "create:block/track_signal/block_cross_signal"
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[ShapeBox {
                    min: [0, 0, 0],
                    max: [16, 16, 16],
                }],
            }),
        },
        None,
    )
}

fn read(world: World<'_>) -> Option<Signals> {
    let &(save, key) = SAVE.get()?;
    match save.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Signals::default()),
    }
}

fn write(world: World<'_>, signals: &Signals) -> bool {
    let (Some(&(save, key)), Ok(bytes)) = (SAVE.get(), fastnbt::to_bytes(signals)) else {
        return false;
    };
    save.write(&world, key, &bytes)
}

fn states(content: Content) -> &'static [Option<u32>; 4] {
    STATES.get_or_init(|| PROPERTIES.map(|props| content.state(&format!("{ID}[{props}]"))))
}

pub(crate) fn has_state(content: Content, state: u32) -> bool {
    states(content).contains(&Some(state))
}

pub(super) fn claimed(world: World<'_>, selection: &Selection) -> bool {
    read(world).is_none_or(|data| {
        data.signals
            .iter()
            .any(|signal| same_track(&signal.target, selection))
    })
}

fn same_track(a: &Selection, b: &Selection) -> bool {
    targeting::same_track_window(a, b)
}

impl Signal {
    fn locate<'a>(
        &self,
        world: World<'_>,
        content: Content,
        network: &'a RailwayData,
    ) -> Option<(&'a TrackEdge, f64)> {
        if state_at(world, pos(self.target.target)).is_some() {
            targeting::directed_edge(network, world, content, &self.target)
        } else {
            let [x, y, z] = self.axis.map(f64::from);
            targeting::locate(network, &self.target, Vec3 { x, y, z })
        }
    }
}

pub(super) fn overlay_points<'a>(
    world: World<'_>,
    network: &'a RailwayData,
) -> Option<Vec<Cut<'a>>> {
    let dimension = world.dimension_id()?;
    let content = *crate::CONTENT.get()?;
    Some(
        read(world)?
            .signals
            .iter()
            .filter(|signal| signal.target.dimension == dimension)
            .filter_map(|signal| {
                let (edge, distance) = signal.locate(world, content, network)?;
                Some(Cut { edge, distance })
            })
            .collect(),
    )
}

fn available(world: World<'_>, content: Content, selection: &Selection) -> bool {
    !station::claimed(world, selection) && !super::observer::claimed(world, content, selection)
}

pub(crate) fn use_item(context: &mut ItemUse<'_>, content: Content) -> ItemUseResult {
    targeting::use_curve_item(context, |world, target| available(world, content, target))
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, content: Content) -> UseResult {
    if let Some(result) =
        targeting::use_curve_on_block(context, |world, target| available(world, content, target))
    {
        return result;
    }
    match targeting::use_target(context, content, |world, target| {
        available(world, content, target)
    }) {
        TargetUse::Handled(result) => result,
        TargetUse::Place(selection, clicked) => {
            let world = context.world;
            crate::with_world(world, |kinetics| {
                let result = place(context, content, selection, clicked);
                if result == UseResult::Success {
                    kinetics.signal_updates.dirty = true;
                    super::switches::signal_topology_changed();
                }
                result
            })
        }
    }
}

fn place(
    context: &mut UseOnBlock<'_>,
    content: Content,
    selection: Selection,
    clicked: u32,
) -> UseResult {
    let world = context.world;
    let (Some(mut data), Some(placement)) = (
        read(world),
        targeting::placement(context, content, &selection, clicked),
    ) else {
        return UseResult::Fail;
    };
    if !available(world, content, &selection) {
        return UseResult::Fail;
    }
    let Some((shape, _)) = state_at(world, pos(selection.target))
        .and_then(|state| runtime::track_state(content, state))
    else {
        return UseResult::Fail;
    };
    let [axis] = shape.axes() else {
        return UseResult::Fail;
    };
    let axis = [axis.x as i8, axis.y as i8, axis.z as i8];
    let shared = data.signals.iter().find(|signal| {
        same_track(&signal.target, &selection) && signal.target.front == selection.front
    });
    let cross = shared.is_some_and(|signal| signal.cross);
    // The physical item keeps the clicked segment; all signals within the
    // released overlap window operate on one existing boundary in each direction.
    let mut boundary = selection.clone();
    if let Some(owner) = data
        .signals
        .iter()
        .find(|signal| same_track(&signal.target, &selection))
    {
        boundary.curve = owner.target.curve;
    }
    let powered = world.has_neighbor_signal(placement.0);
    let Some(state) = states(content)[usize::from(cross) * 2 + usize::from(powered)] else {
        return UseResult::Fail;
    };
    let position = coords(placement.0);
    data.signals.retain(|signal| {
        signal.position != position || signal.target.dimension != selection.dimension
    });
    data.signals.push(Signal {
        position,
        target: boundary,
        axis,
        powered,
        cross,
    });
    targeting::place_block(context, &selection, placement, state, || {
        write(world, &data)
    })
}

pub(crate) fn wrench(world: World<'_>, content: Content, position: Pos) -> bool {
    crate::with_world(world, |kinetics| {
        let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
            return false;
        };
        let Some(signal) = data.signals.iter().find(|signal| {
            signal.position == coords(position) && signal.target.dimension == dimension
        }) else {
            return false;
        };
        let target = signal.target.clone();
        if !railway::read(&world)
            .is_ok_and(|data| targeting::directed_edge(&data, world, content, &target).is_some())
        {
            return false;
        }
        let cross = !signal.cross;
        for signal in &mut data.signals {
            if same_track(&signal.target, &target) && signal.target.front == target.front {
                signal.cross = cross;
            }
        }
        if !write(world, &data) {
            return false;
        }
        kinetics.signal_updates.dirty = true;
        targeting::sound(world, position, "minecraft:block.lever.click", 1.0);
        true
    })
}

struct GraphSignals<'a> {
    graph: &'a TrackGraph,
    cuts: Vec<Cut<'a>>,
    indices: Vec<usize>,
    sections: Sections<'a>,
    occupied: HashMap<usize, HashSet<i32>>,
    // Claims remember the entry boundary, not only the claiming train.
    reserved: HashMap<usize, HashSet<(i32, usize)>>,
    targets: Vec<Selection>,
    powered: Vec<bool>,
    chained: Vec<Option<Vec<usize>>>,
}

fn same_boundary(a: &Cut<'_>, b: &Cut<'_>) -> bool {
    (std::ptr::eq(a.edge, b.edge) && (a.distance - b.distance).abs() < 1.0e-6)
        || (a.edge.from == b.edge.to
            && a.edge.to == b.edge.from
            && (a.edge.length() - a.distance - b.distance).abs() < 1.0e-6)
}

impl GraphSignals<'_> {
    fn group_busy(&self, group: usize, ignore: Option<i32>) -> bool {
        self.occupied
            .get(&group)
            .is_some_and(|ids| ids.iter().any(|&id| Some(id) != ignore))
            || self
                .reserved
                .get(&group)
                .is_some_and(|claims| claims.iter().any(|&(id, _)| Some(id) != ignore))
    }

    fn section_cut(&self, target: &Selection) -> Option<(usize, usize)> {
        let index = self
            .targets
            .iter()
            .position(|candidate| candidate == target)?;
        let [before, after] = self.sections.adjacent[index];
        (before != after).then_some((after, index))
    }

    fn section_after(&self, target: &Selection) -> Option<usize> {
        self.section_cut(target).map(|(group, _)| group)
    }

    fn replace_reservations(&mut self, train: i32, targets: &[Selection]) -> bool {
        let previous: HashSet<_> = self
            .reserved
            .iter()
            .flat_map(|(&group, claims)| {
                claims
                    .iter()
                    .filter_map(move |&(id, cut)| (id == train).then_some((group, cut)))
            })
            .collect();
        let next: HashSet<_> = targets
            .iter()
            .filter_map(|target| self.section_cut(target))
            .collect();
        if previous == next {
            return false;
        }
        for &(group, cut) in previous.difference(&next) {
            if let Some(claims) = self.reserved.get_mut(&group) {
                claims.remove(&(train, cut));
            }
        }
        for &(group, cut) in next.difference(&previous) {
            self.reserved.entry(group).or_default().insert((train, cut));
        }
        true
    }

    // SignalEdgeGroup.isOccupiedUnless(boundary), not isOccupiedUnless(train):
    // actual wheels always count, but a claim from this same physical cut does not.
    fn occupied_unless(&self, group: usize, from: Option<&Cut<'_>>) -> bool {
        self.occupied
            .get(&group)
            .is_some_and(|trains| !trains.is_empty())
            || self.reserved.get(&group).is_some_and(|claims| {
                claims.iter().any(|&(_, index)| {
                    let claimed = &self.cuts[index];
                    from.is_none_or(|from| !same_boundary(from, claimed))
                })
            })
    }

    fn update_train(&mut self, train: &Train) -> bool {
        let mut groups = HashSet::new();
        if !train.visit_track_spans(self.graph, |edge, start, end| {
            self.sections.occupy(edge, start, end, &mut groups);
        }) {
            return false;
        }
        let previous: HashSet<_> = self
            .occupied
            .iter()
            .filter_map(|(&group, ids)| ids.contains(&train.id).then_some(group))
            .collect();
        if groups == previous {
            return false;
        }
        for group in previous.difference(&groups) {
            if let Some(ids) = self.occupied.get_mut(group) {
                ids.remove(&train.id);
            }
        }
        for &group in groups.difference(&previous) {
            self.occupied.entry(group).or_default().insert(train.id);
        }
        true
    }

    fn aspects(&self, closed: impl Fn(usize) -> bool) -> Vec<Aspect> {
        let initial: Vec<_> = self
            .sections
            .adjacent
            .iter()
            .enumerate()
            .map(|(index, &[before, after])| {
                if before == after {
                    Aspect::Invalid
                } else if closed(index) {
                    Aspect::Red
                } else {
                    Aspect::Green
                }
            })
            .collect();
        let mut result = initial.clone();
        // Chain signals follow downstream aspects while their own section is open.
        for _ in 0..self.cuts.len() {
            let previous = result.clone();
            for (index, next) in self.chained.iter().enumerate() {
                let Some(next) = next else { continue };
                if initial[index] != Aspect::Green {
                    continue;
                }
                let red = next
                    .iter()
                    .any(|&i| matches!(previous[i], Aspect::Red | Aspect::Yellow));
                let open = next.iter().any(|&i| previous[i] != Aspect::Red);
                result[index] = if !red {
                    Aspect::Green
                } else if open {
                    Aspect::Yellow
                } else {
                    Aspect::Red
                };
            }
            if result == previous {
                break;
            }
        }
        result
    }
}

/// Actual boxes on each side of a logical signal boundary. A schedule can
/// navigate only toward a side with a box; a powered box on that side adds
/// a finite penalty instead of closing the route.
#[derive(Default)]
pub(super) struct NavigationBoundaries<'a>(
    HashMap<(&'a TrackNodeLocation, &'a TrackNodeLocation), Vec<SignalSide>>,
);

struct SignalSide {
    distance: f64,
    present: bool,
    powered: bool,
    occupied: bool,
}

impl<'a> NavigationBoundaries<'a> {
    pub(super) fn insert(&mut self, edge: &'a TrackEdge, at: f64, powered: bool, occupied: bool) {
        for (nodes, distance, present) in [
            ((&edge.from, &edge.to), at, true),
            ((&edge.to, &edge.from), edge.length() - at, false),
        ] {
            let sides = self.0.entry(nodes).or_default();
            let powered = present && powered;
            let occupied = present && occupied;
            if let Some(side) = sides
                .iter_mut()
                .find(|s| (s.distance - distance).abs() < 1.0e-6)
            {
                side.present |= present;
                side.powered |= powered;
                side.occupied |= occupied;
            } else {
                sides.push(SignalSide {
                    distance,
                    present,
                    powered,
                    occupied,
                });
            }
        }
    }

    pub(super) fn cost(
        &self,
        edge: &TrackEdge,
        start: f64,
        end: f64,
        occupied_cost: &mut u16,
    ) -> f64 {
        let mut cost = 0.0;
        // A forbidden section is never explored and cannot consume the
        // remaining congestion price for other edges in the search.
        let mut remaining = *occupied_cost;
        for side in self.0.get(&(&edge.from, &edge.to)).into_iter().flatten() {
            if (start..=end).contains(&side.distance) {
                if !side.present {
                    return f64::INFINITY;
                }
                if side.powered {
                    cost += 400.0;
                } else if side.occupied {
                    cost += f64::from(remaining);
                    remaining /= 2;
                }
            }
        }
        *occupied_cost = remaining;
        cost
    }
}

pub(super) struct SignalPlan<'a> {
    graphs: Vec<GraphSignals<'a>>,
    crossing: Links,
    navigation: OnceCell<NavigationBoundaries<'a>>,
}

#[derive(Default)]
pub(super) struct ScheduledApproach<'a> {
    pub block: Option<f64>,
    pub forced_boundary: Option<&'a Selection>,
    pub waiting_cross: bool,
    pub reserve: Vec<Selection>,
}

impl<'a> SignalPlan<'a> {
    fn new(
        world: World<'_>,
        content: Content,
        data: &Signals,
        network: &'a RailwayData,
        trains: &[Train],
    ) -> Self {
        let Some(dimension) = world.dimension_id() else {
            return Self {
                graphs: Vec::new(),
                crossing: Links::default(),
                navigation: OnceCell::new(),
            };
        };
        let mut groups = HashMap::<_, Vec<_>>::new();
        for (i, signal) in data
            .signals
            .iter()
            .enumerate()
            .filter(|(_, signal)| signal.target.dimension == dimension)
        {
            let Some((edge, distance)) = signal.locate(world, content, network) else {
                continue;
            };
            if let Some(graph) = network
                .graphs
                .iter()
                .find(|saved| saved.graph.nodes.contains_key(&edge.from))
            {
                groups
                    .entry(graph.uuid)
                    .or_default()
                    .push((i, Cut { edge, distance }));
            }
        }

        if groups.is_empty() {
            return Self {
                graphs: Vec::new(),
                crossing: Links::default(),
                navigation: OnceCell::new(),
            };
        }

        let crossings: Vec<_> = network
            .crossings()
            .iter()
            .filter(|crossing| crossing.ends[0].from.dimension == dimension)
            .collect();
        let crossing_graphs: HashSet<_> = crossings
            .iter()
            .flat_map(|crossing| crossing.ends.iter().map(|end| end.graph))
            .collect();
        let mut graphs = Vec::new();
        let mut active = HashMap::new();
        for (graph_index, graph) in network.graphs.iter().enumerate() {
            let points = match groups.remove(&graph.uuid) {
                Some(points) => points,
                // The release uses a fallback signal group for a graph with
                // no explicit boundary; its physical trains can still foul a crossing.
                None if crossing_graphs.contains(&graph_index) => Vec::new(),
                None => continue,
            };
            let (indices, cuts): (Vec<_>, Vec<_>) = points.into_iter().unzip();
            let forced: HashSet<_> = indices
                .iter()
                .filter_map(|&index| {
                    let signal = &data.signals[index];
                    signal
                        .powered
                        .then_some((signal.target.target, signal.target.front))
                })
                .collect();
            let mut signals = GraphSignals {
                graph: &graph.graph,
                sections: Sections::new(&graph.graph, &cuts),
                occupied: HashMap::new(),
                reserved: HashMap::new(),
                targets: indices
                    .iter()
                    .map(|&i| data.signals[i].target.clone())
                    .collect(),
                powered: indices
                    .iter()
                    .map(|&i| {
                        let target = &data.signals[i].target;
                        forced.contains(&(target.target, target.front))
                    })
                    .collect(),
                chained: indices
                    .iter()
                    .enumerate()
                    .map(|(index, &i)| {
                        data.signals[i]
                            .cross
                            .then(|| sections::chained(&graph.graph, &cuts, index))
                    })
                    .collect(),
                indices,
                cuts,
            };
            for train in trains {
                signals.update_train(train);
                if let Some(schedule) = &train.schedule
                    && schedule.running()
                    && !schedule.reserved_signals.is_empty()
                {
                    signals.replace_reservations(train.id, &schedule.reserved_signals);
                }
            }
            active.insert(graph_index, graphs.len());
            graphs.push(signals);
        }
        let crossing = Links::new(crossings.iter().flat_map(|intersection| {
            let groups = intersection.ends.each_ref().map(|end| -> Vec<Section> {
                let Some(&i) = active.get(&end.graph) else {
                    return Vec::new();
                };
                let signals = &graphs[i];
                let Some(edge) = signals.graph.edge(&end.from, &end.to) else {
                    return Vec::new();
                };
                let mut groups = HashSet::new();
                signals
                    .sections
                    .occupy(edge, end.distance, end.distance, &mut groups);
                groups.into_iter().map(|group| (i, group)).collect()
            });
            let [left, right] = groups;
            left.into_iter()
                .flat_map(move |a| right.clone().into_iter().map(move |b| [a, b]))
        }));
        Self {
            graphs,
            crossing,
            navigation: OnceCell::new(),
        }
    }

    fn section_closed(&self, graph: usize, index: usize, ignore: Option<i32>) -> bool {
        let local = &self.graphs[graph];
        let [before, after] = local.sections.adjacent[index];
        before != after
            && (local.powered[index]
                || local.group_busy(after, ignore)
                || self
                    .crossing
                    .members((graph, after))
                    .iter()
                    .any(|&(g, group)| {
                        (g, group) != (graph, after) && self.graphs[g].group_busy(group, ignore)
                    }))
    }

    fn route_group_occupied(&self, graph: usize, index: usize) -> bool {
        let local = &self.graphs[graph];
        let [before, after] = local.sections.adjacent[index];
        if before == after {
            return false;
        }
        let source = &local.cuts[index];
        local.occupied_unless(after, Some(source))
            || self
                .crossing
                .members((graph, after))
                .iter()
                .any(|&(g, group)| {
                    (g, group) != (graph, after)
                        && self.graphs[g].occupied_unless(group, (g == graph).then_some(source))
                })
    }

    fn aspects(&self, graph: usize, ignore: Option<i32>) -> Vec<Aspect> {
        self.graphs[graph].aspects(|index| self.section_closed(graph, index, ignore))
    }

    pub(super) fn load(
        world: World<'_>,
        content: Content,
        network: &'a RailwayData,
        trains: &[Train],
    ) -> Self {
        let data = read(world).unwrap_or_default();
        Self::new(world, content, &data, network, trains)
    }

    pub(super) fn update_train(&mut self, train: &Train) -> bool {
        let mut changed = false;
        for graph in &mut self.graphs {
            changed |= graph.update_train(train);
        }
        if changed {
            self.navigation.take();
        }
        changed
    }

    pub(super) fn replace_reservations(&mut self, train: i32, targets: &[Selection]) -> bool {
        let mut changed = false;
        for graph in &mut self.graphs {
            changed |= graph.replace_reservations(train, targets);
        }
        if changed {
            self.navigation.take();
        }
        changed
    }

    /// Build lazily for an actual route search, not on ticks spent driving it.
    pub(super) fn navigation_boundaries(&self) -> &NavigationBoundaries<'a> {
        self.navigation.get_or_init(|| {
            let mut bounds = NavigationBoundaries::default();
            for (graph_id, graph) in self.graphs.iter().enumerate() {
                for (index, (cut, &powered)) in graph.cuts.iter().zip(&graph.powered).enumerate() {
                    bounds.insert(
                        cut.edge,
                        cut.distance,
                        powered,
                        self.route_group_occupied(graph_id, index),
                    );
                }
            }
            bounds
        })
    }

    /// A real wheel has entered the claimed section. Physical occupation
    /// now owns it; drop the redundant advance claim, as the release does.
    pub(super) fn retain_ahead_claims(&self, train: i32, targets: &mut Vec<Selection>) {
        targets.retain(|target| {
            self.graphs.iter().any(|graph| {
                graph.section_after(target).is_some_and(|group| {
                    graph
                        .occupied
                        .get(&group)
                        .is_none_or(|ids| !ids.contains(&train))
                })
            })
        });
    }

    pub(super) fn blocking(
        &self,
        graph: &TrackGraph,
        train: i32,
        forward: bool,
    ) -> Vec<(&'a TrackEdge, f64)> {
        let Some(i) = self
            .graphs
            .iter()
            .position(|signals| std::ptr::eq(signals.graph, graph))
        else {
            return Vec::new();
        };
        let signals = &self.graphs[i];
        signals
            .cuts
            .iter()
            .zip(self.aspects(i, Some(train)))
            .filter_map(|(cut, aspect)| {
                if aspect != Aspect::Red {
                    return None;
                }
                if forward {
                    Some((cut.edge, cut.distance))
                } else {
                    Some((
                        signals.graph.edge(&cut.edge.to, &cut.edge.from)?,
                        cut.edge.length() - cut.distance,
                    ))
                }
            })
            .collect()
    }

    /// A chain's displayed aspect summarizes every exit (yellow can mean at
    /// least one is open). A scheduled train already knows which exit it will
    /// take, so it must check that route before entering the junction.
    pub(super) fn scheduled_approach(
        &self,
        graph: &TrackGraph,
        train: i32,
        spans: impl IntoIterator<Item = (&'a TrackEdge, f64, f64)>,
        reserve_distance: f64,
    ) -> ScheduledApproach<'_> {
        let Some(graph_index) = self
            .graphs
            .iter()
            .position(|signals| std::ptr::eq(signals.graph, graph))
        else {
            return ScheduledApproach::default();
        };
        let signals = &self.graphs[graph_index];
        let mut result = ScheduledApproach::default();
        let mut chain_entry = None;
        let mut pending = Vec::new();
        let mut ordered = Vec::new();
        let mut travelled = 0.0;
        for (edge, start, end) in spans {
            ordered.clear();
            ordered.extend(signals.cuts.iter().enumerate().filter(|(_, cut)| {
                std::ptr::eq(edge, cut.edge) && (start..=end).contains(&cut.distance)
            }));
            ordered.sort_unstable_by(|a, b| a.1.distance.total_cmp(&b.1.distance));
            for &(index, cut) in &ordered {
                let distance = travelled + cut.distance - start;
                let [before, after] = signals.sections.adjacent[index];
                if before == after {
                    continue;
                }
                if self.section_closed(graph_index, index, Some(train)) {
                    result.block = chain_entry.or(Some(distance));
                    result.waiting_cross =
                        chain_entry.is_some() || signals.chained[index].is_some();
                    result.forced_boundary =
                        signals.powered[index].then_some(&signals.targets[index]);
                    return result;
                }
                if signals.chained[index].is_some() {
                    chain_entry.get_or_insert(distance);
                    if result.reserve.is_empty()
                        && chain_entry.is_some_and(|entry| entry <= reserve_distance)
                    {
                        pending.push(signals.targets[index].clone());
                    }
                } else {
                    if !pending.is_empty() {
                        pending.push(signals.targets[index].clone());
                        result.reserve = std::mem::take(&mut pending);
                    }
                    // The first ordinary signal is the chosen exit. A later
                    // red beyond this open exit must not hold the junction.
                    chain_entry = None;
                }
            }
            travelled += end - start;
        }
        if result.reserve.is_empty() {
            result.reserve = pending;
        }
        result
    }

    #[cfg(test)]
    fn first_scheduled_block(
        &self,
        graph: &TrackGraph,
        train: i32,
        spans: impl IntoIterator<Item = (&'a TrackEdge, f64, f64)>,
    ) -> Option<f64> {
        self.scheduled_approach(graph, train, spans, -1.0).block
    }
}

fn aspects(world: World<'_>, content: Content, data: &Signals) -> Option<Vec<Aspect>> {
    let network = railway::read(&world).ok()?;
    let trains = station::read(world)?.trains;
    let mut result = vec![Aspect::Invalid; data.signals.len()];
    let plan = SignalPlan::new(world, content, data, &network, &trains);
    for (i, graph) in plan.graphs.iter().enumerate() {
        for (&index, aspect) in graph.indices.iter().zip(plan.aspects(i, None)) {
            result[index] = aspect;
        }
    }
    Some(result)
}

#[derive(Default)]
pub(crate) struct SignalUpdates {
    loaded: HashMap<Pos, Indicator>,
    low_at: HashMap<Pos, u64>,
    dirty: bool,
}

impl SignalUpdates {
    pub(crate) fn aspect_at(&self, position: Pos) -> Aspect {
        self.loaded
            .get(&position)
            .and_then(|indicator| indicator.shown)
            .unwrap_or(Aspect::Invalid)
    }

    pub(crate) fn trains_changed(&mut self) {
        self.dirty |= !self.loaded.is_empty();
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        events: &[ContentEvent],
        rails_changed: bool,
    ) {
        let mut removed = Vec::new();
        self.dirty |= rails_changed && !self.loaded.is_empty();
        for event in events {
            let position = event.position;
            match event.reason {
                content::UNLOADED => self.clear_light(world, position),
                content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
                    if has_state(content, event.state) =>
                {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        self.loaded.entry(position)
                    {
                        entry.insert(Indicator::default());
                        self.dirty = true;
                    }
                }
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED
                    if has_state(content, event.previous) =>
                {
                    self.clear_light(world, position);
                    if state_at(world, position).is_some_and(|state| !has_state(content, state)) {
                        removed.push(coords(position));
                    }
                    self.dirty = true;
                }
                content::NEIGHBOR_CHANGED if self.loaded.contains_key(&position) => {
                    self.dirty = true
                }
                _ => {}
            }
        }
        if !self.dirty && !self.low_at.values().any(|&at| at <= time) {
            return;
        }
        let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
            return;
        };
        let count = data.signals.len();
        data.signals.retain(|signal| {
            signal.target.dimension != dimension || !removed.contains(&signal.position)
        });
        let topology_changed = count != data.signals.len();
        let mut persist = topology_changed;
        for signal in data
            .signals
            .iter_mut()
            .filter(|signal| signal.target.dimension == dimension)
        {
            let position = pos(signal.position);
            if !self.loaded.contains_key(&position) {
                continue;
            }
            let powered = world.has_neighbor_signal(position);
            if powered || !signal.powered {
                self.low_at.remove(&position);
            } else if time
                < *self
                    .low_at
                    .entry(position)
                    .or_insert(time.saturating_add(4))
            {
                continue;
            } else {
                self.low_at.remove(&position);
            }
            if signal.powered != powered {
                signal.powered = powered;
                persist = true;
            }
            let index = usize::from(signal.cross) * 2 + usize::from(powered);
            if let Some(state) = states(content)[index]
                && state_at(world, position) != Some(state)
            {
                world.write(&[BlockUpdate {
                    position,
                    state,
                    flags: content::UPDATE_CLIENTS,
                }]);
            }
        }
        self.dirty = false;
        if persist {
            self.dirty = !write(world, &data);
            if topology_changed && !self.dirty {
                super::switches::signal_topology_changed();
            }
        }
        let Some(aspects) = aspects(world, content, &data) else {
            return;
        };
        for (signal, aspect) in data.signals.iter().zip(aspects) {
            let position = pos(signal.position);
            if signal.target.dimension == dimension
                && let Some(indicator) = self.loaded.get_mut(&position)
            {
                indicator.show(world, position, aspect);
            }
        }
        // A placed signal without a saved target starts in SignalState.INVALID.
        for (&position, indicator) in &mut self.loaded {
            if indicator.shown.is_none() {
                indicator.show(world, position, Aspect::Invalid);
            }
        }
    }

    fn clear_light(&mut self, world: World<'_>, position: Pos) {
        if let Some(mut light) = self.loaded.remove(&position) {
            self.low_at.remove(&position);
            light.clear(world);
        }
    }
}

pub(crate) fn describe(world: World<'_>, content: Content, position: Pos) -> Option<String> {
    let dimension = world.dimension_id()?;
    if !has_state(content, state_at(world, position)?) {
        return None;
    }
    let data = read(world)?;
    let index = data
        .signals
        .iter()
        .position(|s| s.position == coords(position) && s.target.dimension == dimension)?;
    let aspect = aspects(world, content, &data)?[index];
    let signal = &data.signals[index];
    let kind = if signal.cross { "Cross" } else { "Entry" };
    let [x, y, z] = signal.target.target;
    Some(format!(
        "Train Signal targets {x} {y} {z} {kind} {aspect:?} Powered={}",
        signal.powered
    ))
}

#[cfg(test)]
mod tests {
    use super::{super::graph::TrackNodeLocation, *};

    #[test]
    fn yellow_chain_holds_only_the_train_whose_exit_is_occupied() {
        let nodes = [
            (0.0, 0.0),
            (10.0, 0.0),
            (20.0, -4.0),
            (20.0, 4.0),
            (30.0, 4.0),
        ]
        .map(|(x, z)| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 0.0, z }, 0)
        });
        let mut graph = TrackGraph::default();
        for node in &nodes {
            graph.create_node_if_absent(
                node.clone(),
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            );
        }
        let pairs = [(0, 1), (1, 2), (1, 3), (3, 4)];
        for (from, to) in pairs {
            assert!(graph.connect_nodes_with_curve(&nodes[from], &nodes[to], "create:track", None));
        }
        let [approach, closed, open, later] =
            pairs.map(|(from, to)| graph.edge(&nodes[from], &nodes[to]).unwrap());
        let cuts: Vec<_> = [approach, closed, open, later]
            .into_iter()
            .map(|edge| Cut {
                edge,
                distance: 2.0,
            })
            .collect();
        let sections = Sections::new(&graph, &cuts);
        let occupied = HashMap::from([(sections.adjacent[1][1], HashSet::from([17]))]);
        let targets = [approach, closed, open, later].map(|edge| Selection {
            dimension: "minecraft:overworld".into(),
            target: {
                let Vec3 { x, y, z } = edge.to.world();
                [x, y, z].map(|axis| axis as i32)
            },
            front: false,
            curve: None,
        });
        let mut plan = SignalPlan {
            graphs: vec![GraphSignals {
                graph: &graph,
                cuts,
                indices: vec![0, 1, 2, 3],
                sections,
                occupied,
                reserved: HashMap::new(),
                targets: targets.to_vec(),
                powered: vec![false, false, false, true],
                chained: vec![Some(vec![1, 2]), None, None, None],
            }],
            crossing: Links::default(),
            navigation: OnceCell::new(),
        };
        let full = |edge: &TrackEdge| (0.0, edge.length());
        let (start, end) = full(approach);
        assert_eq!(plan.aspects(0, None)[0], Aspect::Yellow);
        let blocked = [(approach, start, end), (closed, 0.0, closed.length())];
        assert_eq!(plan.first_scheduled_block(&graph, 13, blocked), Some(2.0));
        assert_eq!(plan.first_scheduled_block(&graph, 17, blocked), None);
        assert_eq!(
            plan.first_scheduled_block(
                &graph,
                13,
                [
                    (approach, start, end),
                    (open, 0.0, open.length()),
                    (later, 0.0, later.length())
                ],
            ),
            Some(approach.length() + open.length() + 2.0),
        );
        assert_eq!(
            plan.first_scheduled_block(&graph, 13, [(approach, 0.0, 1.0)]),
            None,
        );
        let open_route = [(approach, start, end), (open, 0.0, open.length())];
        let mut held = plan.scheduled_approach(&graph, 13, open_route, 3.0).reserve;
        assert_eq!(held, [targets[0].clone(), targets[2].clone()]);
        assert!(plan.replace_reservations(13, &held));
        assert!(!plan.route_group_occupied(0, 2)); // Reserved by this exact cut.
        assert!(plan.route_group_occupied(0, 1)); // The physical train is not exempt.
        assert_eq!(
            plan.first_scheduled_block(&graph, 19, open_route),
            Some(2.0)
        );
        assert_eq!(plan.first_scheduled_block(&graph, 13, open_route), None);
        assert_eq!(plan.aspects(0, None)[2], Aspect::Red);
        assert_eq!(plan.aspects(0, Some(13))[2], Aspect::Green);
        let entry_group = plan.graphs[0].sections.adjacent[0][1];
        plan.graphs[0]
            .occupied
            .entry(entry_group)
            .or_default()
            .insert(13);
        plan.retain_ahead_claims(13, &mut held);
        assert_eq!(held, [targets[2].clone()]);
        assert!(plan.replace_reservations(13, &held));
        assert_eq!(plan.aspects(0, None)[2], Aspect::Red);
        plan.graphs[0].occupied.remove(&entry_group);
        assert!(plan.replace_reservations(13, &[]));
        assert_eq!(plan.first_scheduled_block(&graph, 19, open_route), None);
    }
}
