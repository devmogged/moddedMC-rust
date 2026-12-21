//! Create 6.0.10 PumpBlockEntity.distributePressureTo, through its DFS.
use std::collections::{HashMap, HashSet, VecDeque};

use moddedmc_api::Pos;

use crate::kinetics::{FACES, offset};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressureFace {
    pub pos: Pos,
    pub face: u8,
    pub inbound: bool,
    pub pressure: f32,
}

/// World questions from PumpBlockEntity.hasReachedValidEndpoint and FluidPropagator.
/// It is the caller's responsibility to distinguish handlers, open ends and pumps
/// from traversable pipes, and to skip unavailable chunks without loading them.
pub trait PumpTopology {
    fn is_loaded(&self, pos: Pos) -> bool;
    fn pipe_faces(&self, pos: Pos) -> Option<[bool; 6]>;
    fn has_valid_endpoint(&self, pipe: Pos, face: u8, pull: bool) -> bool;
}

#[derive(Default)]
struct Node {
    distance: u32,
    faces: HashMap<u8, bool>,
}

fn adjacent(pos: Pos, face: u8) -> Pos {
    offset(pos, FACES[usize::from(face)])
}

/// Mark the same endpoint-reaching faces as the release DFS without using
/// the native call stack for a server-configured length. Cycles are finite
/// states (position plus inbound face), not recursive branches.
fn find_endpoints(
    graph: &HashMap<Pos, Node>,
    targets: &HashSet<(Pos, u8)>,
    root: (Pos, u8),
    pull: bool,
) -> HashMap<u32, HashSet<(Pos, u8)>> {
    type Face = (Pos, u8);
    // (original state, outgoing face back at the original node)
    let mut predecessors: HashMap<Face, Vec<(Face, Face)>> = HashMap::new();
    let mut visited = HashSet::from([root]);
    let mut frontier = vec![root];
    let mut successful = HashSet::new();
    let mut unwind = Vec::new();
    let mut valid: HashMap<u32, HashSet<Face>> = HashMap::new();

    while let Some(current @ (pos, entering_face)) = frontier.pop() {
        let Some(node) = graph.get(&pos) else {
            continue;
        };
        for next_face in 0..6 {
            if next_face == entering_face {
                continue;
            }
            let Some(&inbound) = node.faces.get(&next_face) else {
                continue;
            };
            let local = (pos, next_face);
            if targets.contains(&local) {
                valid.entry(node.distance).or_default().insert(local);
                if successful.insert(current) {
                    unwind.push(current);
                }
            } else if inbound == pull {
                let next = (adjacent(pos, next_face), next_face ^ 1);
                if graph.contains_key(&next.0) {
                    predecessors.entry(next).or_default().push((current, local));
                    if visited.insert(next) {
                        frontier.push(next);
                    }
                }
            }
        }
    }

    while let Some(current) = unwind.pop() {
        valid
            .entry(graph[&current.0].distance)
            .or_default()
            .insert(current);
        for (parent, face) in predecessors.remove(&current).into_iter().flatten() {
            valid
                .entry(graph[&parent.0].distance)
                .or_default()
                .insert(face);
            if successful.insert(parent) {
                unwind.push(parent);
            }
        }
    }
    valid
}

/// BFS collects candidate faces, then reachability discards paths that
/// cannot reach an endpoint. Each distance layer splits pump pressure across
/// its successful branches, excluding one face for its incoming connection.
pub fn distribute_pressure(
    topology: &impl PumpTopology,
    pump: Pos,
    side: u8,
    pull: bool,
    speed: f32,
    max_distance: u32,
) -> Vec<PressureFace> {
    if speed == 0.0 || usize::from(side) >= FACES.len() {
        return Vec::new();
    }
    let start_neighbor = adjacent(pump, side);
    let mut graph: HashMap<Pos, Node> = HashMap::new();
    let mut targets = HashSet::new();

    if !topology.has_valid_endpoint(pump, side, pull) {
        graph.entry(pump).or_default().faces.insert(side, pull);
        let first = graph.entry(start_neighbor).or_default();
        first.distance = 1;
        first.faces.insert(side ^ 1, !pull);

        let mut frontier = VecDeque::from([(1u32, start_neighbor)]);
        let mut visited = HashSet::new();
        while let Some((distance, pos)) = frontier.pop_front() {
            if !topology.is_loaded(pos) || !visited.insert(pos) {
                continue;
            }
            let Some(connections) = topology.pipe_faces(pos) else {
                continue;
            };
            for face in 0..6u8 {
                if !connections[usize::from(face)] {
                    continue;
                }
                let connected = adjacent(pos, face);
                if !topology.is_loaded(connected) || (pos == start_neighbor && face == (side ^ 1)) {
                    continue;
                }
                if topology.has_valid_endpoint(pos, face, pull) {
                    graph.entry(pos).or_default().faces.insert(face, pull);
                    targets.insert((pos, face));
                    continue;
                }
                if topology.pipe_faces(connected).is_none() || visited.contains(&connected) {
                    continue;
                }
                graph.entry(pos).or_default().faces.insert(face, pull);
                if distance + 1 >= max_distance {
                    targets.insert((pos, face));
                    continue;
                }
                let next = graph.entry(connected).or_default();
                next.distance = distance + 1;
                next.faces.insert(face ^ 1, !pull);
                frontier.push_back((distance + 1, connected));
            }
        }
    }

    let valid_faces = find_endpoints(&graph, &targets, (pump, side ^ 1), pull);
    let mut result = Vec::new();
    for faces in valid_faces.values() {
        let branches = faces.len().saturating_sub(1).max(1) as f32;
        for &(pos, face) in faces {
            if pos == pump {
                continue;
            }
            let Some(inbound) = graph.get(&pos).and_then(|node| node.faces.get(&face)) else {
                continue;
            };
            result.push(PressureFace {
                pos,
                face,
                inbound: *inbound,
                pressure: speed.abs() / branches,
            });
        }
    }
    result.sort_by_key(|p| (p.pos.x, p.pos.y, p.pos.z, p.face));
    result
}

#[cfg(test)]
mod configured_range_tests {
    use super::*;

    struct PipeLine(i32);

    impl PumpTopology for PipeLine {
        fn is_loaded(&self, pos: Pos) -> bool {
            pos.y == 0 && pos.z == 0 && (0..=self.0 + 1).contains(&pos.x)
        }

        fn pipe_faces(&self, pos: Pos) -> Option<[bool; 6]> {
            (self.is_loaded(pos) && (1..=self.0).contains(&pos.x))
                .then_some([false, false, false, false, true, true])
        }

        fn has_valid_endpoint(&self, pos: Pos, face: u8, _pull: bool) -> bool {
            pos.x == self.0 && face == 5
        }
    }

    #[test]
    fn pressure_reach_can_be_shortened_or_extended_on_the_same_topology() {
        let pump = Pos { x: 0, y: 0, z: 0 };
        let line = PipeLine(10_000);
        let short = distribute_pressure(&line, pump, 5, false, 64.0, 4);
        assert_eq!(short.last().unwrap().pos.x, 3);
        assert_eq!(short.len(), 6);
        let long = distribute_pressure(&line, pump, 5, false, 64.0, 12_000);
        assert_eq!(long.last().unwrap().pos.x, 10_000);
        assert_eq!(long.len(), 20_000);
        assert!(long.iter().all(|face| face.pressure == 64.0));
    }
}
