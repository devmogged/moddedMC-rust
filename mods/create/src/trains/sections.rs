//! SignalPropagator's connected sections separated by signal boundaries.
use super::graph::{TrackEdge, TrackGraph, TrackNodeLocation};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) struct Cut<'a> {
    pub edge: &'a TrackEdge,
    pub distance: f64,
}

type DirectedEdge<'a> = (&'a TrackNodeLocation, &'a TrackNodeLocation);

struct Boundary {
    distance: f64,
    sides: [usize; 2],
}

pub(super) struct Sections<'a> {
    nodes: HashMap<&'a TrackNodeLocation, usize>,
    boundaries: HashMap<DirectedEdge<'a>, Vec<Boundary>>,
    pub adjacent: Vec<[usize; 2]>,
}

impl<'a> Sections<'a> {
    pub(super) fn new(graph: &'a TrackGraph, cuts: &[Cut<'a>]) -> Self {
        let nodes: HashMap<_, _> = graph
            .nodes
            .keys()
            .enumerate()
            .map(|(id, node)| (node, id))
            .collect();
        let mut boundaries: HashMap<DirectedEdge<'_>, Vec<Boundary>> = HashMap::new();
        for (i, cut) in cuts.iter().enumerate() {
            let edge = cut.edge;
            let ids = [nodes.len() + i * 2, nodes.len() + i * 2 + 1];
            let (ends, distance, sides) = if nodes[&edge.from] < nodes[&edge.to] {
                ((&edge.from, &edge.to), cut.distance, ids)
            } else {
                (
                    (&edge.to, &edge.from),
                    edge.length() - cut.distance,
                    [ids[1], ids[0]],
                )
            };
            boundaries
                .entry(ends)
                .or_default()
                .push(Boundary { distance, sides });
        }

        let mut group = Groups {
            parents: (0..nodes.len() + cuts.len() * 2).collect(),
        };
        for edge in graph.connections.values().flat_map(HashMap::values) {
            let (from, to) = (nodes[&edge.from], nodes[&edge.to]);
            if from > to {
                continue;
            }
            let mut next = from;
            if let Some(boundaries) = boundaries.get_mut(&(&edge.from, &edge.to)) {
                boundaries.sort_by(|a, b| a.distance.total_cmp(&b.distance));
                let mut prior: Option<&Boundary> = None;
                for boundary in boundaries {
                    let [before, after] = boundary.sides;
                    if let Some(prior) = prior
                        && (prior.distance - boundary.distance).abs() < 1.0e-6
                    {
                        // Several signal boxes can share both sides of one boundary.
                        group.join(before, prior.sides[0]);
                        group.join(after, prior.sides[1]);
                    } else {
                        group.join(next, before);
                        next = after;
                    }
                    prior = Some(boundary);
                }
            }
            group.join(next, to);
        }
        let adjacent = (0..cuts.len())
            .map(|i| {
                let id = nodes.len() + i * 2;
                [group.root(id), group.root(id + 1)]
            })
            .collect();
        let nodes = nodes
            .into_iter()
            .map(|(node, id)| (node, group.root(id)))
            .collect();
        for cut in boundaries.values_mut().flatten() {
            cut.sides = cut.sides.map(|id| group.root(id));
        }
        Self {
            nodes,
            boundaries,
            adjacent,
        }
    }

    pub(super) fn occupy(&self, edge: &TrackEdge, from: f64, to: f64, groups: &mut HashSet<usize>) {
        let (cuts, start, end) = if let Some(cuts) = self.boundaries.get(&(&edge.from, &edge.to)) {
            (cuts, from.min(to), from.max(to))
        } else if let Some(cuts) = self.boundaries.get(&(&edge.to, &edge.from)) {
            (
                cuts,
                edge.length() - from.max(to),
                edge.length() - from.min(to),
            )
        } else {
            if let Some(group) = self.nodes.get(&edge.from) {
                groups.insert(*group);
            }
            return;
        };
        for cut in cuts {
            if cut.distance < start {
                continue;
            }
            groups.insert(cut.sides[0]);
            if end < cut.distance {
                return;
            }
        }
        if let Some(last) = cuts.last() {
            groups.insert(last.sides[1]);
        }
    }
}

/// Walk from the outgoing side until the first signal on each navigable route.
pub(super) fn chained(graph: &TrackGraph, cuts: &[Cut<'_>], start: usize) -> Vec<usize> {
    let start = &cuts[start];
    let mut downstream = Vec::new();
    let mut visited = HashSet::new();
    let mut frontier = VecDeque::from([(start.edge, start.distance)]);
    while let Some((edge, minimum)) = frontier.pop_front() {
        if !visited.insert((&edge.from, &edge.to)) {
            continue;
        }
        visited.insert((&edge.to, &edge.from));
        let mut nearest = f64::INFINITY;
        let mut same_direction = Vec::new();
        for (index, cut) in cuts.iter().enumerate() {
            let forwards = edge.from == cut.edge.from && edge.to == cut.edge.to;
            let distance = if forwards {
                cut.distance
            } else if edge.from == cut.edge.to && edge.to == cut.edge.from {
                edge.length() - cut.distance
            } else {
                continue;
            };
            if distance <= minimum + 1.0e-6 || distance > nearest + 1.0e-6 {
                continue;
            }
            if distance < nearest - 1.0e-6 {
                nearest = distance;
                same_direction.clear();
            }
            if forwards {
                same_direction.push(index);
            }
        }
        if nearest.is_finite() {
            downstream.extend(same_direction);
        } else if let Some(next) = graph.connections.get(&edge.to) {
            frontier.extend(
                next.values()
                    .filter(|next| edge.can_travel_to(next))
                    .map(|next| (next, 0.0)),
            );
        }
    }
    downstream
}

struct Groups {
    parents: Vec<usize>,
}

impl Groups {
    fn root(&mut self, mut node: usize) -> usize {
        while node != self.parents[node] {
            self.parents[node] = self.parents[self.parents[node]];
            node = self.parents[node];
        }
        node
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.parents[b] = a;
    }
}
