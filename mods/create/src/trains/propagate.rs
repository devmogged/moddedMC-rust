//! TrackPropagator.onRailAdded graph discovery, stages 2 and 3.
//! The read-only TrackWorld seam is backed by ITrackBlock.walkConnectedTracks
//! when content world events are wired in. No server globals in this module.
use super::graph::{DiscoveredLocation, TrackGraph, TrackNodeLocation, is_valid_graph_node};
use std::collections::{HashSet, VecDeque};

pub(super) const FRONTIER_LIMIT: usize = 1_000;

/// Same location key semantics as TrackNodeLocation/DiscoveredLocation.equals.
pub(super) trait TrackWorld {
    fn walk_connected(&self, from: &TrackNodeLocation) -> Vec<DiscoveredLocation>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PropagationError {
    NoStartNode,
    FrontierLimit,
    InvalidConnection,
}

#[derive(Clone)]
struct FrontierEntry {
    parent: TrackNodeLocation,
    prev: Option<TrackNodeLocation>,
    current: DiscoveredLocation,
}

fn filtered_ends(world: &impl TrackWorld, entry: &FrontierEntry) -> Vec<DiscoveredLocation> {
    let mut ends = world.walk_connected(&entry.current.location);
    if let Some(prev) = &entry.prev {
        // Java removes entry.prevNode via TrackNodeLocation.equals, not
        // a vector-angle or material comparison.
        ends.retain(|end| &end.location != prev);
    }
    ends
}

/// Phase 2 of TrackPropagator.onRailAdded. It starts from the track's two
/// initial ends (the first rail item/block that changed), rather than guessing
/// a graph root from a chunk origin. It searches for a forced/terminal/bend node.
fn find_start(
    world: &impl TrackWorld,
    initial: &[DiscoveredLocation],
) -> Result<DiscoveredLocation, PropagationError> {
    let mut frontier = VecDeque::new();
    let mut visited = HashSet::new();
    for node in initial {
        frontier.push_back(FrontierEntry {
            parent: node.location.clone(),
            prev: None,
            current: node.clone(),
        });
    }

    let mut explored = 0;
    while let Some(entry) = frontier.pop_front() {
        if explored == FRONTIER_LIMIT {
            return Err(PropagationError::FrontierLimit);
        }
        explored += 1;
        let ends = filtered_ends(world, &entry);
        let first = entry.prev.is_none();
        if is_valid_graph_node(&entry.current, &ends, first) {
            return Ok(entry.current);
        }
        for next in ends {
            if visited.insert(next.location.clone()) {
                frontier.push_back(FrontierEntry {
                    parent: next.location.clone(),
                    prev: Some(entry.current.location.clone()),
                    current: next,
                });
            }
        }
    }
    Err(PropagationError::NoStartNode)
}

/// Stage 3: walk until each valid node and connect it to the parent graph
/// node. A newly reached *existing* graph node terminates that branch;
/// revisiting a non-node is bounded by the Java 1000-entry emergency cap.
///
/// The Java implementation silently breaks at this limit; returning Err is a
/// safer fail-closed behavior, so callers never serialize a truncated graph.
pub(super) fn discover_graph(
    world: &impl TrackWorld,
    initial: &[DiscoveredLocation],
) -> Result<TrackGraph, PropagationError> {
    let start = find_start(world, initial)?;
    let mut graph = TrackGraph::default();
    graph.create_node_if_absent(start.location.clone(), start.normal);

    let mut frontier = VecDeque::from([FrontierEntry {
        parent: start.location.clone(),
        prev: None,
        current: start.clone(),
    }]);
    let mut explored = 0;

    while let Some(entry) = frontier.pop_front() {
        if explored == FRONTIER_LIMIT {
            return Err(PropagationError::FrontierLimit);
        }
        explored += 1;
        let ends = filtered_ends(world, &entry);
        let first = entry.prev.is_none();
        let mut parent = entry.parent.clone();

        if entry.current.location != start.location
            && is_valid_graph_node(&entry.current, &ends, first)
        {
            let is_new =
                graph.create_node_if_absent(entry.current.location.clone(), entry.current.normal);
            // Create's TrackGraph.connectNodes returns false for an already
            // connected edge; this is not an error for a loop traversal.
            let exists = graph
                .connections
                .get(&parent)
                .is_some_and(|edges| edges.contains_key(&entry.current.location));
            if !exists
                && !graph.connect_nodes_with_curve(
                    &parent,
                    &entry.current.location,
                    &entry.current.material_a,
                    entry.current.turn.clone(),
                )
            {
                return Err(PropagationError::InvalidConnection);
            }
            parent = entry.current.location.clone();
            if !is_new {
                continue;
            }
        }

        for next in ends {
            frontier.push_back(FrontierEntry {
                parent: parent.clone(),
                prev: Some(entry.current.location.clone()),
                current: next,
            });
        }
    }
    Ok(graph)
}
