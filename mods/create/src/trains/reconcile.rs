//! Bounded graph replacement and splitting for one rail placement or removal.

use super::{
    graph::{TrackEdge, TrackGraph},
    math::Vec3,
    railway::new_uuid,
    save::{RailwayData, RailwayGraph},
    world_graph::{GraphReadError, RailCell, RailWorld},
};
use moddedmc_api::Pos;
use std::collections::{HashSet, VecDeque};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReconcileError {
    MissingRail,
    Unloaded,
    Unsupported,
    Traversal,
    IdExhausted,
}

fn block_touches_edge(pos: Pos, edge: &TrackEdge, dim: &str) -> bool {
    if edge.from.dimension != dim || edge.to.dimension != dim {
        return false;
    }
    if let Some(turn) = &edge.turn {
        return turn.record.block_positions.contains(&[pos.x, pos.y, pos.z]);
    }
    let a = edge.from.world();
    let b = edge.to.world();
    let delta = b.minus(a);
    let length_squared = delta.dot(delta);
    if length_squared <= 1.0e-8 {
        return false;
    }
    for level in [0.0, 0.5] {
        let center = Vec3 {
            x: f64::from(pos.x) + 0.5,
            y: f64::from(pos.y) + level,
            z: f64::from(pos.z) + 0.5,
        };
        let projection = center.minus(a).dot(delta) / length_squared;
        if !(-0.0625..=1.0625).contains(&projection) {
            continue;
        }
        let closest = a.plus(delta.scale(projection.clamp(0.0, 1.0)));
        if closest.distance(center) < 0.74 {
            return true;
        }
    }
    false
}

pub(super) fn graph_touches_change(graph: &TrackGraph, dimension: &str, pos: Pos) -> bool {
    graph
        .connections
        .values()
        .flat_map(|out| out.values())
        .any(|edge| block_touches_edge(pos, edge, dimension))
        || graph.nodes.keys().any(|loc| {
            if loc.dimension != dimension {
                return false;
            }
            let [x, y, z] = [loc.world().x, loc.world().y, loc.world().z];
            (x - (f64::from(pos.x) + 0.5)).abs() <= 0.74
                && (y - f64::from(pos.y)).abs() <= 0.74
                && (z - (f64::from(pos.z) + 0.5)).abs() <= 0.74
        })
}

fn intersects(a: &TrackGraph, b: &TrackGraph) -> bool {
    a.nodes.keys().any(|loc| b.nodes.contains_key(loc))
}

fn discovery_error(error: GraphReadError) -> ReconcileError {
    match error {
        GraphReadError::MissingRail => ReconcileError::MissingRail,
        GraphReadError::UnknownWorldData => ReconcileError::Unloaded,
        GraphReadError::UnsupportedTurnOrPortal => ReconcileError::Unsupported,
        GraphReadError::Propagation(_) => ReconcileError::Traversal,
    }
}

/// A straight edge can span several rails without a saved node at each one.
/// Probe the rail centers so a fragment between two cuts is discoverable.
fn rail_positions(
    graph: &TrackGraph,
    dimension: &str,
    mut visit: impl FnMut(Pos),
) -> Result<(), ReconcileError> {
    for edge in graph.connections.values().flat_map(|edges| edges.values()) {
        if edge.from >= edge.to
            || (edge.from.dimension != dimension && edge.to.dimension != dimension)
        {
            continue;
        }
        if edge.from.dimension != edge.to.dimension {
            return Err(ReconcileError::Unsupported);
        }
        if let Some(turn) = &edge.turn {
            for [x, y, z] in turn.record.block_positions {
                visit(Pos { x, y, z });
            }
            continue;
        }
        let steps = edge
            .from
            .x
            .abs_diff(edge.to.x)
            .max(edge.from.z.abs_diff(edge.to.z))
            .div_ceil(2)
            .max(1);
        if steps as usize > super::propagate::FRONTIER_LIMIT {
            return Err(ReconcileError::Traversal);
        }
        let from = edge.from.world();
        let delta = edge.to.world().minus(from);
        for step in 0..steps {
            let p = from.plus(delta.scale((f64::from(step) + 0.5) / f64::from(steps)));
            visit(Pos {
                x: p.x.floor() as i32,
                y: p.y.floor() as i32,
                z: p.z.floor() as i32,
            });
        }
    }
    Ok(())
}

pub(super) fn rebuild<F>(
    data: &mut RailwayData,
    world: &RailWorld<'_, F>,
    seed: Pos,
) -> Result<(), ReconcileError>
where
    F: Fn(Pos) -> RailCell,
{
    let mut rebuilt = world.graphs_at(seed).map_err(discovery_error)?;
    let mut touched = touched_graphs(data, world.dimension, seed, &rebuilt);
    discover_saved_components(data, world, &mut touched, &mut rebuilt)?;
    replace_graphs(data, rebuilt, &touched)
}

fn touched_graphs(
    data: &RailwayData,
    dimension: &str,
    changed: Pos,
    rebuilt: &[TrackGraph],
) -> HashSet<usize> {
    data.graphs
        .iter()
        .enumerate()
        .filter(|(_, old)| {
            graph_touches_change(&old.graph, dimension, changed)
                || rebuilt.iter().any(|new| intersects(&old.graph, new))
        })
        .map(|(index, _)| index)
        .collect()
}

fn discover_saved_components<F>(
    data: &RailwayData,
    world: &RailWorld<'_, F>,
    touched: &mut HashSet<usize>,
    rebuilt: &mut Vec<TrackGraph>,
) -> Result<(), ReconcileError>
where
    F: Fn(Pos) -> RailCell,
{
    // Simultaneous cuts can leave live track between the changed blocks that
    // neither one-hop neighborhood nor an old graph node reaches.
    let mut pending = VecDeque::new();
    for &index in touched.iter() {
        rail_positions(&data.graphs[index].graph, world.dimension, |pos| {
            pending.push_back(pos);
        })?;
    }
    let mut seen_positions = HashSet::new();
    for graph in rebuilt.iter() {
        rail_positions(graph, world.dimension, |pos| {
            seen_positions.insert(pos);
        })?;
    }
    while let Some(pos) = pending.pop_front() {
        if !seen_positions.insert(pos) {
            continue;
        }
        let graphs = match world.graphs_at(pos) {
            Ok(graphs) => graphs,
            Err(GraphReadError::MissingRail) => continue,
            Err(error) => return Err(discovery_error(error)),
        };
        for graph in graphs {
            if rebuilt.iter().any(|other| intersects(other, &graph)) {
                continue;
            }
            rail_positions(&graph, world.dimension, |pos| {
                seen_positions.insert(pos);
            })?;
            for (index, saved) in data.graphs.iter().enumerate() {
                if intersects(&saved.graph, &graph) && touched.insert(index) {
                    rail_positions(&saved.graph, world.dimension, |pos| pending.push_back(pos))?;
                }
            }
            rebuilt.push(graph);
        }
    }
    Ok(())
}

/// One geometry-only reconciliation. Build and validate all replacement
/// components *before* touching the saved snapshot: unknown chunks, portals,
/// malformed saved curves and traversal failures preserve the old graphs.
pub(super) fn reconcile<F>(
    data: &mut RailwayData,
    world: &RailWorld<'_, F>,
    changed: Pos,
) -> Result<(), ReconcileError>
where
    F: Fn(Pos) -> RailCell,
{
    // A state-change event may need both sides of a removed rail. Inspect
    // the changed block and all immediate cardinal/diagonal/sloped neighbors.
    let mut candidate_positions = Vec::new();
    for dy in -1i32..=1 {
        for dz in -1i32..=1 {
            for dx in -1i32..=1 {
                let (Some(x), Some(y), Some(z)) = (
                    changed.x.checked_add(dx),
                    changed.y.checked_add(dy),
                    changed.z.checked_add(dz),
                ) else {
                    return Err(ReconcileError::Unloaded);
                };
                let pos = Pos { x, y, z };
                match world.cell(pos) {
                    RailCell::Rail(..) => {
                        candidate_positions.push(pos);
                    }
                    RailCell::Other => {}
                    RailCell::Unloaded => return Err(ReconcileError::Unloaded),
                    RailCell::Unsupported => return Err(ReconcileError::Unsupported),
                }
            }
        }
    }

    let mut rebuilt = Vec::<TrackGraph>::new();
    for pos in candidate_positions {
        let graphs = match world.graphs_at(pos) {
            Ok(graphs) => graphs,
            Err(GraphReadError::MissingRail) => continue,
            Err(error) => return Err(discovery_error(error)),
        };
        for graph in graphs {
            if !rebuilt.iter().any(|other| intersects(other, &graph)) {
                rebuilt.push(graph);
            }
        }
    }

    let mut touched_old = touched_graphs(data, world.dimension, changed, &rebuilt);

    let changed_is_rail = matches!(world.cell(changed), RailCell::Rail(..));
    rebuilt.retain(|graph| {
        (changed_is_rail && graph_touches_change(graph, world.dimension, changed))
            || touched_old
                .iter()
                .any(|&index| intersects(&data.graphs[index].graph, graph))
    });

    discover_saved_components(data, world, &mut touched_old, &mut rebuilt)?;
    replace_graphs(data, rebuilt, &touched_old)
}

fn replace_graphs(
    data: &mut RailwayData,
    rebuilt: Vec<TrackGraph>,
    touched_old: &HashSet<usize>,
) -> Result<(), ReconcileError> {
    if rebuilt.is_empty() && touched_old.is_empty() {
        return Ok(());
    }
    let old_ids: HashSet<[i32; 4]> = data.graphs.iter().map(|g| g.uuid).collect();
    let mut used_ids = HashSet::new();
    let mut replacements = Vec::with_capacity(rebuilt.len());
    for graph in rebuilt {
        let reuse = touched_old
            .iter()
            .copied()
            .filter(|&index| {
                let old = &data.graphs[index];
                !used_ids.contains(&old.uuid) && intersects(&old.graph, &graph)
            })
            .min();
        let (uuid, color) = if let Some(index) = reuse {
            (data.graphs[index].uuid, data.graphs[index].color)
        } else {
            let mut generated = None;
            for _ in 0..16 {
                let id = new_uuid(&graph.nodes.keys().collect::<Vec<_>>(), data)
                    .map_err(|_| ReconcileError::IdExhausted)?;
                if !old_ids.contains(&id) && !used_ids.contains(&id) {
                    generated = Some(id);
                    break;
                }
            }
            (generated.ok_or(ReconcileError::IdExhausted)?, 0x9c9c9c)
        };
        used_ids.insert(uuid);
        replacements.push(RailwayGraph { uuid, color, graph });
    }

    // All failure checks passed: replace affected networks and retain every
    // independent graph (including those in other dimensions) unchanged.
    let mut replacement_index = 0;
    let mut original = std::mem::take(&mut data.graphs);
    original.retain(|_| {
        let should_keep = !touched_old.contains(&replacement_index);
        replacement_index += 1;
        should_keep
    });
    original.extend(replacements);
    data.graphs = original;
    Ok(())
}
