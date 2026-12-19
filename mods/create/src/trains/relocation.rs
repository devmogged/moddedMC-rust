//! TrainRelocator's rear-to-front wheel probe. Planning never changes the
//! existing train, even when the destination has insufficient track.
use std::{collections::HashSet, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, World},
    entities::Entity,
    interaction::PreUseRay,
    private_mesh::{self, Mesh, PrivateMeshes, Quad},
};

use super::{
    carriage::{Carriage, Train},
    curve_target, driving,
    graph::{TrackEdge, TrackGraph},
    handcar_collision,
    math::Vec3,
    runtime,
    save::RailwayData,
    station::Stations,
    targeting::{self, Selection},
    travelling_point::{TravellingPoint, select_edge},
};

const EPSILON: f64 = 1.0e-6;
const MAX_GAP: f64 = 4096.0;
static RAILWAYS: OnceLock<bool> = OnceLock::new();
static MESHES: OnceLock<PrivateMeshes> = OnceLock::new();
const PREVIEW_KEYS: [&str; 5] = [
    "create:relocation/green_0",
    "create:relocation/green_1",
    "create:relocation/green_2",
    "create:relocation/green_3",
    "create:relocation/blocked",
];
const PREVIEW_TEXTURE: &str = "create:textures/misc/relocation_line.png";
const GREEN: u32 = 0xff95cd41;
const BLOCKED: u32 = 0xffea5c2b;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = MESHES.set(private_mesh::require()?);
    Ok(())
}

/// Only Steam 'n' Rails enables automatic nearby-station parking.
pub(super) fn configure_railways(unlimited_creative: bool) -> bool {
    RAILWAYS.set(unlimited_creative).is_ok()
}

pub(super) fn railways_rules() -> Option<bool> {
    RAILWAYS.get().copied()
}

#[derive(Clone, Copy)]
pub(super) struct Session {
    pub uuid: [u8; 16],
    pub train: i32,
    pub carriage: usize,
    pub origin: [i32; 3],
    pub center: [f64; 3],
    pub preview_mask: u8,
}

pub(crate) fn pre_use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.main_hand {
        return false;
    }
    let held = fastnbt::from_bytes::<fastnbt::Value>(ctx.stack_nbt).ok();
    let wrench = held.as_ref().and_then(crate::processing_recipes::item_id) == Some(crate::WRENCH);
    let Some(&content) = crate::CONTENT.get() else {
        return false;
    };
    crate::with_world(ctx.world, |kinetics| {
        kinetics.train_runtime.relocation_use(ctx, content, wrench)
    })
}

fn hit(carriage: &Carriage, ctx: &PreUseRay<'_>) -> Option<f64> {
    let (transform, translation) = carriage.transform();
    let frame = crate::collider::Frame::rotating(transform.anchor, transform.axis, transform.angle)
        .with_offset(translation.map(f64::from));
    let eye = frame.to_local(ctx.eye);
    let end = frame.to_local(ctx.end);
    carriage
        .blocks
        .colliders()
        .filter_map(|shape| shape.clip(eye, end))
        .min_by(f64::total_cmp)
}

pub(super) fn select(trains: &[Train], ctx: &PreUseRay<'_>, uuid: [u8; 16]) -> Option<Session> {
    let (train, index, carriage, distance) = trains
        .iter()
        .filter(|train| train.portable_definition().is_none())
        .flat_map(|train| {
            train
                .carriages
                .iter()
                .enumerate()
                .filter_map(move |(index, carriage)| {
                    Some((train.id, index, carriage, hit(carriage, ctx)?))
                })
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))?;
    let origin =
        std::array::from_fn(|i| (ctx.eye[i] + (ctx.end[i] - ctx.eye[i]) * distance).floor() as i32);
    targeting::state_at(ctx.world, targeting::pos(origin))?;
    Some(Session {
        uuid,
        train,
        carriage: index,
        origin,
        center: carriage.center(),
        preview_mask: 0,
    })
}

/// Resolve the actual server-side reach-clipped click, including curved track.
pub(super) fn destination<'a>(
    network: &'a RailwayData,
    world: World<'_>,
    player: Entity<'_>,
    block: Option<Pos>,
    look: Vec3,
    content: Content,
    creative: bool,
) -> Option<(&'a TrackGraph, TravellingPoint)> {
    let dimension = world.dimension_id()?;
    let (edge, position) =
        if let Some(target) = curve_target::pick_in(network, world, player, creative) {
            target.curve?.locate(network, &target)?
        } else {
            let pos = block?;
            let (shape, _) = runtime::track_state(content, targeting::state_at(world, pos)?)?;
            let axis = *shape.axes().iter().max_by(|a, b| {
                look.dot(a.normalized())
                    .abs()
                    .total_cmp(&look.dot(b.normalized()).abs())
            })?;
            let target = Selection {
                dimension: dimension.to_owned(),
                target: targeting::coords(pos),
                front: look.dot(axis) < 0.0,
                curve: None,
            };
            targeting::locate(network, &target, axis)?
        };
    let point = TravellingPoint::new(edge, position);
    let graph = network
        .graphs
        .iter()
        .find_map(|saved| point.edge(&saved.graph).map(|_| &saved.graph))?;
    Some((graph, point))
}

fn clear_destination(
    world: World<'_>,
    network: &RailwayData,
    graph: &TrackGraph,
    train: i32,
    others: &[Train],
    wheels: &[TravellingPoint],
) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Some(segments) = segments(graph, wheels) else {
        return false;
    };
    first_collision(dimension, network, train, others, &segments).is_none()
}

/// The first obstructed wheel interval, in rear-to-front order. Both the
/// authoritative click and the viewer-only hover use the same predicate.
fn first_collision(
    dimension: &str,
    network: &RailwayData,
    train: i32,
    others: &[Train],
    segments: &[[Vec3; 2]],
) -> Option<usize> {
    let mut first = None;
    for other in others
        .iter()
        .filter(|other| other.id != train && other.station.dimension == dimension)
    {
        let Some(other_graph) = other.graph(network) else {
            // A derailed train still has its last physical position.
            if let Some(index) = segments.iter().position(|[a, b]| {
                other.carriages.iter().any(|carriage| {
                    let [x, y, z] = carriage.center();
                    let point = Vec3 { x, y: y - 1.5, z };
                    let delta = b.minus(*a);
                    let length = delta.dot(delta);
                    let t = if length > 0.0 {
                        point.minus(*a).dot(delta) / length
                    } else {
                        0.0
                    };
                    point.distance(a.plus(delta.scale(t.clamp(0.0, 1.0)))) < 1.5
                })
            }) {
                first = Some(first.map_or(index, |old: usize| old.min(index)));
            }
            continue;
        };
        let spans = handcar_collision::spans(other, other_graph);
        if let Some(index) = segments.iter().position(|span| {
            spans
                .iter()
                .any(|other_span| handcar_collision::intersect(*span, *other_span).is_some())
        }) {
            first = Some(first.map_or(index, |old: usize| old.min(index)));
        }
        if first == Some(0) {
            break;
        }
    }
    first
}

/// The release draws through the last successfully visited wheel, including
/// the partial failing interval at the end of an insufficient route.
pub(super) fn preview_path(
    world: World<'_>,
    content: Content,
    network: &RailwayData,
    trains: &[Train],
    train: &Train,
    graph: &TrackGraph,
    rear: TravellingPoint,
) -> Option<(Vec<[Vec3; 2]>, bool)> {
    if !valid_gaps(&train.wheel_gaps, train.wheel_count()) {
        return None;
    }
    let gauges = train.pathfinding_gauges();
    let (wheels, complete) = probe_partial(graph, rear, &train.wheel_gaps, |edge| {
        runtime::permits_pathfinding(content, &edge.material, gauges)
    })?;
    let intervals = segments(graph, &wheels)?;
    let blocked = if complete {
        first_collision(world.dimension_id()?, network, train.id, trains, &intervals)
    } else {
        intervals.len().checked_sub(1)
    };
    // Java TravellingPoint.getPosition adds the local track normal, and
    // TrainRelocator subtracts 0.925 from the resulting world Y.
    let positions = wheels
        .iter()
        .map(|wheel| {
            let edge = wheel.edge(graph)?;
            let t = wheel.offset() / edge.length();
            let normal = graph
                .nodes
                .get(&edge.from)?
                .normal
                .scale(1.0 - t)
                .plus(graph.nodes.get(&edge.to)?.normal.scale(t))
                .normalized();
            let mut point = wheel.location(graph)?.plus(normal);
            point.y -= 0.925;
            Some(point)
        })
        .collect::<Option<Vec<_>>>()?;
    let path = positions
        .windows(2)
        .take(blocked.map_or(intervals.len(), |index| index + 1))
        .map(|pair| [pair[0], pair[1]])
        .collect();
    Some((path, complete && blocked.is_none()))
}

fn array(point: Vec3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

/// Four sides of the release's square line, with alternating wheel and
/// carriage interval widths. Coordinates are local to the clicked wheel.
fn line_quads([a, b]: [Vec3; 2], origin: Vec3, index: usize) -> Option<[Quad; 4]> {
    let a = a.minus(origin);
    let b = b.minus(origin);
    if [a, b]
        .iter()
        .flat_map(|&point| array(point))
        .any(|v| !v.is_finite() || v.abs() > 255.0)
    {
        return None;
    }
    let axis = b.minus(a).normalized();
    if axis.dot(axis) < 0.5 {
        return None;
    }
    let up = Vec3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    let reference = if axis.dot(up).abs() > 0.99 {
        Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        }
    } else {
        up
    };
    let radius = if index.is_multiple_of(2) {
        1.0 / 8.0
    } else {
        1.0 / 12.0
    };
    let side = axis.cross(reference).normalized().scale(radius);
    let top = side.cross(axis).normalized().scale(radius);
    let corners = [
        side.plus(top),
        side.minus(top),
        side.plus(top).scale(-1.0),
        top.minus(side),
    ];
    let vertex = |point: Vec3, offset: Vec3, u: f32, v: f32| {
        let [x, y, z] = array(point.plus(offset)).map(|p| p as f32);
        [x, y, z, u, v]
    };
    Some(std::array::from_fn(|i| {
        let first = corners[i];
        let second = corners[(i + 1) % 4];
        Quad {
            vertices: [
                vertex(a, first, 0.0, 0.0),
                vertex(a, second, 1.0, 0.0),
                vertex(b, second, 1.0, 1.0),
                vertex(b, first, 0.0, 1.0),
            ],
        }
    }))
}

pub(super) fn clear_preview(world: World<'_>, actor: i32, mask: u8) {
    if let Some(meshes) = MESHES.get() {
        for (index, key) in PREVIEW_KEYS.iter().enumerate() {
            if mask & (1 << index) != 0 {
                meshes.clear(world, actor, key);
            }
        }
    }
}

fn publish_preview(
    world: World<'_>,
    actor: i32,
    previous: u8,
    path: &[[Vec3; 2]],
    valid: bool,
) -> u8 {
    let (Some(meshes), Some(first)) = (MESHES.get(), path.first()) else {
        clear_preview(world, actor, previous);
        return 0;
    };
    let origin = first[0];
    let mut groups: [Vec<Quad>; 5] = std::array::from_fn(|_| Vec::new());
    let mut green = 0;
    for (index, &segment) in path.iter().enumerate() {
        let Some(quads) = line_quads(segment, origin, index) else {
            continue;
        };
        if !valid && index + 1 == path.len() {
            groups[4].extend(quads);
        } else if green < 4 {
            groups[green].extend(quads);
            if groups[green].len() == 128 {
                green += 1;
            }
        }
    }
    let mut mask = 0;
    for (index, (key, quads)) in PREVIEW_KEYS.iter().zip(&groups).enumerate() {
        if !quads.is_empty()
            && meshes.show(
                world,
                actor,
                key,
                &Mesh {
                    texture: PREVIEW_TEXTURE,
                    origin: array(origin),
                    color: if index == 4 { BLOCKED } else { GREEN },
                    ttl: 12,
                    first_person_only: false,
                    quads,
                },
            )
        {
            mask |= 1 << index;
        }
    }
    clear_preview(world, actor, previous & !mask);
    mask
}

/// Only active relocation sessions get a hover ray. Use the already-loaded
/// network instead of reading saved railway data every tick. Clicking
/// still plans again from authoritative state; a green lease grants no rights.
pub(super) fn refresh_preview(
    world: World<'_>,
    content: Content,
    network: &RailwayData,
    trains: &[Train],
    player: Entity<'_>,
    session: &mut Session,
) {
    let next = (|| {
        let creative = driving::game_mode(player)? == 1;
        if player.vehicle().is_some() {
            return None;
        }
        let view = player.view()?;
        let mut eye = view.position;
        eye[1] += player.eye_height()?;
        let reach = player
            .attribute_value("minecraft:block_interaction_range")
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(if creative { 5.0 } else { 4.5 });
        if !within_origin_range(
            eye,
            session.origin,
            reach,
            creative,
            railways_rules().unwrap_or(false),
        ) {
            driving::message(player, "Too far away to relocate the train");
            return None;
        }
        let (sy, cy) = f64::from(view.yaw).to_radians().sin_cos();
        let (sp, cp) = f64::from(view.pitch).to_radians().sin_cos();
        let look = Vec3 {
            x: -sy * cp,
            y: -sp,
            z: cy * cp,
        };
        let direction = array(look);
        let end = std::array::from_fn(|i| eye[i] + direction[i] * reach);
        let block = world
            .outline(eye, end)
            .filter(|hit| hit.hit)
            .map(|hit| hit.block);
        let (graph, rear) = destination(network, world, player, block, look, content, creative)?;
        let train = trains.iter().find(|train| train.id == session.train)?;
        let (path, valid) = preview_path(world, content, network, trains, train, graph, rear)?;
        driving::message(
            player,
            if valid {
                "Click to relocate the train"
            } else {
                "Invalid relocation target"
            },
        );
        Some(publish_preview(
            world,
            player.id(),
            session.preview_mask,
            &path,
            valid,
        ))
    })();
    session.preview_mask = next.unwrap_or_else(|| {
        clear_preview(world, player.id(), session.preview_mask);
        0
    });
}

pub(super) fn relocate(
    world: World<'_>,
    content: Content,
    network: &RailwayData,
    data: &mut Stations,
    id: i32,
    graph: &TrackGraph,
    rear: TravellingPoint,
) -> Option<()> {
    let index = data.trains.iter().position(|train| train.id == id)?;
    let train = &mut data.trains[index];
    train.remember_wheel_gaps(network);
    if !valid_gaps(&train.wheel_gaps, train.wheel_count()) {
        return None;
    }
    let gauges = train.pathfinding_gauges();
    let allows = |edge: &TrackEdge| runtime::permits_pathfinding(content, &edge.material, gauges);
    let mut wheels = probe(graph, rear.clone(), &train.wheel_gaps, allows)?;
    if !clear_destination(world, network, graph, id, &data.trains, &wheels) {
        return None;
    }
    let train = &data.trains[index];
    let mut dock = None;
    if railways_rules().is_some() && train.portable_definition().is_none() {
        let stations = data.controller_positions(world.dimension_id()?);
        let candidates: Vec<_> = stations
            .keys()
            .filter(|selection| {
                !data.trains.iter().any(|other| {
                    other.id != id
                        && (other.dock() == Some(*selection)
                            || other
                                .schedule
                                .as_ref()
                                .and_then(|schedule| schedule.destination())
                                == Some(*selection))
                })
            })
            .filter_map(|selection| {
                let (edge, offset) = targeting::directed_edge(network, world, content, selection)?;
                Some((selection, edge, offset))
            })
            .collect();
        let mut front = wheels.last()?.clone();
        let back = front.travel(graph, -0.05, |edge, forward| {
            select_edge(graph, edge, forward, 0.0, None)
        });
        if let Some(back) = back
            && let Some((selection, distance)) =
                driving::scan_ahead(graph, &front, true, 0.0, 1.25 - back, &candidates)
        {
            let shift = distance + back;
            let mut parked_rear = rear;
            let moved = parked_rear.travel(graph, shift, |edge, forward| {
                select_edge(graph, edge, forward, 0.0, None).filter(|edge| allows(edge))
            });
            if moved.is_some_and(|distance| (distance - shift).abs() < EPSILON)
                && let Some(parked) = probe(graph, parked_rear, &train.wheel_gaps, allows)
                && clear_destination(world, network, graph, id, &data.trains, &parked)
            {
                wheels = parked;
                dock = Some(selection.clone());
            }
        }
    }
    let train = &mut data.trains[index];
    train.install_relocation(world, graph, wheels)?;
    train.derailed = false;
    train.stopped_at = dock;
    if let Some(schedule) = &mut train.schedule {
        schedule.interrupt_navigation();
    }
    Some(())
}

/// A directed distance between consecutive wheels on the original track.
/// Follow the actual forward wheel when a graph contains a junction.
pub(super) fn gap(
    graph: &TrackGraph,
    rear: &TravellingPoint,
    front: &TravellingPoint,
) -> Option<f64> {
    let mut edge = rear.edge(graph)?;
    let target = front.edge(graph)?;
    let mut start = rear.offset();
    let mut distance = 0.0;
    let mut visited = HashSet::new();
    loop {
        if std::ptr::eq(edge, target) && front.offset() >= start {
            let result = distance + front.offset() - start;
            return valid_gap(result).then_some(result);
        }
        distance += edge.length() - start;
        if distance > MAX_GAP || !visited.insert((&edge.from, &edge.to)) {
            return None;
        }
        edge = select_edge(graph, edge, true, 0.0, Some(target))?;
        start = 0.0;
    }
}

fn valid_gap(distance: f64) -> bool {
    (0.0..=MAX_GAP).contains(&distance)
}

pub(super) fn valid_gaps(gaps: &[f64], wheel_count: usize) -> bool {
    wheel_count >= 2 && gaps.len() == wheel_count - 1 && gaps.iter().copied().all(valid_gap)
}

/// The clicked graph location is the very last wheel, not the centre of
/// the first carriage. All subsequent wheels use their saved spacing.
pub(super) fn probe(
    graph: &TrackGraph,
    rear: TravellingPoint,
    gaps: &[f64],
    allows: impl Fn(&TrackEdge) -> bool,
) -> Option<Vec<TravellingPoint>> {
    let (wheels, complete) = probe_partial(graph, rear, gaps, allows)?;
    complete.then_some(wheels)
}

fn probe_partial(
    graph: &TrackGraph,
    rear: TravellingPoint,
    gaps: &[f64],
    allows: impl Fn(&TrackEdge) -> bool,
) -> Option<(Vec<TravellingPoint>, bool)> {
    if !rear.valid_on(graph) || !allows(rear.edge(graph)?) {
        return None;
    }
    let mut point = rear;
    let mut result = Vec::with_capacity(gaps.len() + 1);
    result.push(point.clone());
    for &distance in gaps {
        if !valid_gap(distance) {
            return None;
        }
        let travelled = point.travel(graph, distance, |edge, forward| {
            select_edge(graph, edge, forward, 0.0, None).filter(|next| allows(next))
        })?;
        result.push(point.clone());
        if (travelled - distance).abs() > EPSILON {
            return Some((result, false));
        }
    }
    Some((result, true))
}

pub(super) fn segments(graph: &TrackGraph, wheels: &[TravellingPoint]) -> Option<Vec<[Vec3; 2]>> {
    let positions = wheels
        .iter()
        .map(|wheel| wheel.location(graph))
        .collect::<Option<Vec<_>>>()?;
    Some(
        positions
            .windows(2)
            .map(|pair| [pair[0], pair[1]])
            .collect(),
    )
}

/// The pinned Create client allows the native block reach plus 24 blocks
/// from the selected carriage. Railways can waive only that origin leash.
pub(super) fn within_origin_range(
    eye: [f64; 3],
    origin: [i32; 3],
    reach: f64,
    creative: bool,
    unlimited_creative: bool,
) -> bool {
    if !reach.is_finite() || reach < 0.0 || eye.iter().any(|v| !v.is_finite()) {
        return false;
    }
    if creative && unlimited_creative {
        return true;
    }
    let distance_squared: f64 = eye
        .iter()
        .zip(origin)
        .map(|(p, block)| (p - (f64::from(block) + 0.5)).powi(2))
        .sum();
    distance_squared < (reach + 24.0).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trains::graph::TrackNodeLocation;

    fn line() -> (TrackGraph, [TrackNodeLocation; 3]) {
        let nodes = [0.0, 5.0, 12.0].map(|x| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 64.0, z: 0.5 }, 0)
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
        for pair in nodes.windows(2) {
            graph.connect_nodes_with_curve(&pair[0], &pair[1], "create:andesite", None);
        }
        (graph, nodes)
    }

    #[test]
    fn probes_from_rear_across_graph_nodes_without_changing_source() {
        let (graph, nodes) = line();
        let rear = TravellingPoint::new(graph.edge(&nodes[0], &nodes[1]).unwrap(), 2.0);
        let plan = probe(&graph, rear.clone(), &[2.0, 3.0, 2.0], |_| true).unwrap();
        assert_eq!(
            plan.iter()
                .map(|p| p.location(&graph).unwrap().x)
                .collect::<Vec<_>>(),
            [2.0, 4.0, 7.0, 9.0]
        );
        assert_eq!(gap(&graph, &plan[1], &plan[2]), Some(3.0));
        assert_eq!(rear.offset(), 2.0);
        assert_eq!(segments(&graph, &plan).unwrap().len(), 3);
    }

    #[test]
    fn rejects_short_and_disallowed_routes_without_returning_partial_wheels() {
        let (graph, nodes) = line();
        let rear = TravellingPoint::new(graph.edge(&nodes[0], &nodes[1]).unwrap(), 4.0);
        assert!(probe(&graph, rear.clone(), &[2.0, 7.0], |_| true).is_none());
        assert!(probe(&graph, rear.clone(), &[2.0], |edge| edge.from == nodes[0]).is_none());
        assert!(probe(&graph, rear.clone(), &[f64::NAN], |_| true).is_none());
        assert_eq!(rear.offset(), 4.0);
        let (partial, complete) = probe_partial(&graph, rear, &[2.0, 7.0], |_| true).unwrap();
        assert!(!complete);
        assert_eq!(partial.len(), 3);
        for (point, expected) in partial.iter().zip([4.0, 6.0, 12.0]) {
            assert!((point.location(&graph).unwrap().x - expected).abs() < EPSILON);
        }
    }

    #[test]
    fn preview_line_has_release_widths_and_bounded_coordinates() {
        let origin = Vec3 {
            x: 20.0,
            y: 64.0,
            z: 3.0,
        };
        let end = origin.plus(Vec3 {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        });
        for (index, expected) in [(0, 0.25), (1, 1.0 / 6.0)] {
            let faces = line_quads([origin, end], origin, index).unwrap();
            let top = faces[3].vertices[0][1];
            let bottom = faces[1].vertices[0][1];
            assert!((top - bottom - expected).abs() < 1.0e-6);
            assert!(
                faces
                    .iter()
                    .flat_map(|face| face.vertices)
                    .flatten()
                    .all(f32::is_finite)
            );
        }
        assert!(line_quads([origin, origin], origin, 0).is_none());
        let remote = origin.plus(Vec3 {
            x: 256.0,
            y: 0.0,
            z: 0.0,
        });
        assert!(line_quads([origin, remote], origin, 0).is_none());
    }

    #[test]
    fn creative_config_waives_only_the_creative_leash() {
        let origin = [0, 64, 0];
        let near = [28.0, 64.5, 0.5];
        let far = [100.0, 64.5, 0.5];
        assert!(within_origin_range(near, origin, 4.5, false, false));
        assert!(!within_origin_range(far, origin, 4.5, false, true));
        assert!(!within_origin_range(far, origin, 5.0, true, false));
        assert!(within_origin_range(far, origin, 5.0, true, true));
        assert!(!within_origin_range(
            [f64::NAN, 0.0, 0.0],
            origin,
            5.0,
            true,
            true
        ));
        assert!(!valid_gaps(&[1.0], 4));
        assert!(valid_gaps(&[1.0, 2.0, 1.0], 4));
    }
}
