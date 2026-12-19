//! Released TrackEdge.getIntersection and the connected SignalEdgeGroup
//! conflict sets for straight and curved rails. This never joins routes.
use std::collections::{HashMap, HashSet};

use super::{
    graph::{TrackEdge, TrackNodeLocation},
    math::Vec3,
    save::RailwayGraph,
};

#[derive(Debug)]
pub(super) struct Crossing {
    pub ends: [EdgePoint; 2],
}

#[derive(Debug)]
pub(super) struct EdgePoint {
    pub graph: usize,
    pub from: TrackNodeLocation,
    pub to: TrackNodeLocation,
    pub distance: f64,
}

fn tile(coordinate: f64) -> i32 {
    (coordinate.floor() as i32).div_euclid(16)
}

fn crossed_tiles(a: Vec3, b: Vec3) -> impl Iterator<Item = (i32, i32)> {
    let dx = b.x - a.x;
    (tile(a.x.min(b.x))..=tile(a.x.max(b.x))).flat_map(move |x| {
        let at = |edge: f64| ((edge - a.x) / dx).clamp(0.0, 1.0);
        let [u, v] = if dx == 0.0 {
            [0.0, 1.0]
        } else {
            [at(f64::from(x) * 16.0), at((f64::from(x) + 1.0) * 16.0)]
        };
        let z = |t: f64| a.z + (b.z - a.z) * t;
        (tile(z(u).min(z(v)))..=tile(z(u).max(z(v)))).map(move |z| (x, z))
    })
}

fn height_pixels(node: &TrackNodeLocation) -> i64 {
    i64::from(node.y) * 8 + i64::from(node.y_offset_pixels)
}

/// One physical line used in the released intersection probe. A curve uses
/// half-block increments of normalized edge distance starting at its node.
#[derive(Clone, Copy)]
struct Piece {
    edge: usize,
    start: Vec3,
    end: Vec3,
    offset: f64,
}

impl Piece {
    fn distance(self, fraction: f64) -> f64 {
        self.offset + self.start.distance(self.end) * fraction
    }
}

/// Save-global immutable topology: the live railway reuses these exact
/// intersection distances until its graph revision changes. Sections still
/// resolve against whatever physical signal cuts are currently installed.
pub(super) fn discover(graphs: &[RailwayGraph]) -> Vec<Crossing> {
    let edges: Vec<_> = graphs
        .iter()
        .enumerate()
        .flat_map(|(graph, saved)| {
            saved
                .graph
                .connections
                .values()
                .flat_map(HashMap::values)
                .filter(|edge| {
                    edge.from < edge.to
                        && edge.from.dimension == edge.to.dimension
                        && height_pixels(&edge.from) == height_pixels(&edge.to)
                })
                .map(move |edge| (graph, edge))
        })
        .collect();
    let mut pieces = Vec::new();
    let mut tiles = HashMap::<_, Vec<usize>>::new();
    for (edge_index, &(_, edge)) in edges.iter().enumerate() {
        let dimension = edge.from.dimension.as_str();
        let height = height_pixels(&edge.from);
        let mut push = |start, end, offset| {
            let index = pieces.len();
            pieces.push(Piece {
                edge: edge_index,
                start,
                end,
                offset,
            });
            for (x, z) in crossed_tiles(start, end) {
                tiles
                    .entry((dimension, height, x, z))
                    .or_default()
                    .push(index);
            }
        };
        let mut previous = edge.from.world();
        if let Some(turn) = &edge.turn {
            let length = edge.length();
            for segment in 0..turn.geometry.segment_count() {
                let offset = segment as f64 * 0.5;
                let end = edge.position((offset + 0.5) / length);
                push(previous, end, offset);
                previous = end;
            }
        } else {
            push(previous, edge.to.world(), 0.0);
        }
    }

    let mut crossings = Vec::new();
    let mut seen = HashSet::new();
    for ids in tiles.values() {
        for (i, &left) in ids.iter().enumerate() {
            let first = pieces[left];
            let (lg, a) = edges[first.edge];
            for &right in &ids[i + 1..] {
                let second = pieces[right];
                if first.edge == second.edge {
                    continue;
                }
                let (rg, b) = edges[second.edge];
                if lg == rg
                    && [&a.from, &a.to]
                        .iter()
                        .any(|&node| node == &b.from || node == &b.to)
                {
                    // Incident edges already share ordinary graph/section topology.
                    continue;
                }
                let Some([at, bt]) = intersection(first, second) else {
                    continue;
                };
                // A curve can intersect the same peer more than once. Only
                // deduplicate repeated comparisons of one pair of pieces.
                if seen.insert((left, right)) {
                    let point = |graph, edge: &TrackEdge, distance| EdgePoint {
                        graph,
                        from: edge.from.clone(),
                        to: edge.to.clone(),
                        distance,
                    };
                    crossings.push(Crossing {
                        ends: [
                            point(lg, a, first.distance(at)),
                            point(rg, b, second.distance(bt)),
                        ],
                    });
                }
            }
        }
    }
    crossings
}

/// Fractions along two bounded segments in X/Z, not their infinite lines.
/// The release checks equal node heights before projecting sampled chords.
fn intersection(left: Piece, right: Piece) -> Option<[f64; 2]> {
    let a_dir = left.end.minus(left.start);
    let b_dir = right.end.minus(right.start);
    let between = right.start.minus(left.start);
    let cross = |v: Vec3, w: Vec3| v.x * w.z - v.z * w.x;
    let divisor = cross(a_dir, b_dir);
    if divisor.abs() < 1.0e-9 {
        return None;
    }
    let first = cross(between, b_dir) / divisor;
    let second = cross(between, a_dir) / divisor;
    let contained = |v| (-1.0e-9..=1.0 + 1.0e-9).contains(&v);
    (contained(first) && contained(second))
        .then_some([first.clamp(0.0, 1.0), second.clamp(0.0, 1.0)])
}

// The pair is (index in this dimension's active SignalPlan, section id).
pub(super) type Section = (usize, usize);

#[derive(Default)]
pub(super) struct Links {
    membership: HashMap<Section, usize>,
    connected: Vec<Vec<Section>>,
}

impl Links {
    pub(super) fn new(pairs: impl IntoIterator<Item = [Section; 2]>) -> Self {
        let mut adjacent = HashMap::<Section, Vec<_>>::new();
        for [a, b] in pairs {
            if a != b {
                adjacent.entry(a).or_default().push(b);
                adjacent.entry(b).or_default().push(a);
            }
        }
        let mut result = Self::default();
        for &start in adjacent.keys() {
            if result.membership.contains_key(&start) {
                continue;
            }
            let group = result.connected.len();
            let mut stack = vec![start];
            let mut members = Vec::new();
            result.membership.insert(start, group);
            while let Some(key) = stack.pop() {
                members.push(key);
                for &peer in &adjacent[&key] {
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        result.membership.entry(peer)
                    {
                        slot.insert(group);
                        stack.push(peer);
                    }
                }
            }
            result.connected.push(members);
        }
        result
    }

    pub(super) fn members(&self, key: Section) -> &[(usize, usize)] {
        self.membership
            .get(&key)
            .map_or(&[], |&group| self.connected[group].as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trains::{curve::CurveRecord, graph::TrackGraph};

    fn track(origin: Vec3, end: Vec3, dimension: &str, id: i32) -> RailwayGraph {
        edge_graph(origin, end, dimension, id, None)
    }

    fn edge_graph(
        origin: Vec3,
        end: Vec3,
        dimension: &str,
        id: i32,
        curve: Option<CurveRecord>,
    ) -> RailwayGraph {
        let mut graph = TrackGraph::default();
        let first = TrackNodeLocation::from_world(dimension, origin, 0);
        let last = TrackNodeLocation::from_world(dimension, end, 0);
        let up = Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        };
        graph.create_node_if_absent(first.clone(), up);
        graph.create_node_if_absent(last.clone(), up);
        assert!(graph.connect_nodes_with_curve(&first, &last, "create:andesite", curve));
        RailwayGraph {
            uuid: [id, 0, 0, 0],
            color: 0,
            graph,
        }
    }

    #[test]
    fn flat_crossings_keep_true_distances_and_do_not_link_bridges_or_dimensions() {
        let point = |x, y, z| Vec3 { x, y, z };
        let overworld = "minecraft:overworld";
        let routes = [
            track(point(-22.0, 64.0, 0.5), point(6.0, 64.0, 0.5), overworld, 1),
            track(
                point(-16.0, 64.0, -4.0),
                point(-16.0, 64.0, 5.0),
                overworld,
                2,
            ),
            track(
                point(-16.0, 67.0, -4.0),
                point(-16.0, 67.0, 5.0),
                overworld,
                3,
            ),
            track(
                point(-16.0, 64.0, -4.0),
                point(-16.0, 64.0, 5.0),
                "minecraft:the_nether",
                4,
            ),
            track(
                point(11.0, 64.0, -4.0),
                point(11.0, 64.0, 5.0),
                overworld,
                5,
            ),
        ];
        let crossings = discover(&routes);
        assert_eq!(crossings.len(), 1);
        let [a, b] = &crossings[0].ends;
        assert_eq!((a.graph, a.distance, b.graph, b.distance), (0, 6.0, 1, 4.5));
    }

    #[test]
    fn released_curve_pieces_cross_an_independent_straight_or_curve() {
        let point = |x, y, z| Vec3 { x, y, z };
        let a = point(0.0, 64.0, 0.0);
        let b = point(8.0, 64.0, 8.0);
        let c = point(0.0, 64.0, 8.0);
        let d = point(8.0, 64.0, 0.0);
        let east = point(1.0, 0.0, 0.0);
        let up = point(0.0, 1.0, 0.0);
        let world = "minecraft:overworld";
        let turn = |start, end, departure, id| {
            edge_graph(
                start,
                end,
                world,
                id,
                Some(CurveRecord {
                    block_positions: [[0, 64, 0], [8, 64, 8]],
                    starts: [start, end],
                    axes: [east, point(0.0, 0.0, departure)],
                    normals: [up; 2],
                    material: "create:andesite".to_owned(),
                    primary: true,
                    girder: false,
                    smoothing: None,
                }),
            )
        };
        let linear = discover(&[
            turn(a, b, -1.0, 1),
            track(point(-2.0, 64.0, 4.5), point(10.0, 64.0, 4.5), world, 2),
            track(point(-2.0, 65.0, 4.5), point(10.0, 65.0, 4.5), world, 3),
        ]);
        assert_eq!(linear.len(), 1);
        let [arc, straight] = &linear[0].ends;
        assert_eq!((arc.graph, straight.graph), (0, 1));
        assert!((3.0..11.0).contains(&arc.distance));
        assert!((7.0..10.0).contains(&straight.distance));
        let curved = discover(&[turn(a, b, -1.0, 1), turn(c, d, 1.0, 2)]);
        assert_eq!(curved.len(), 1);
        let [first, second] = &curved[0].ends;
        assert_eq!((first.graph, second.graph), (0, 1));
        assert!((first.distance - second.distance).abs() < 1.0e-9);
        assert!((3.0..11.0).contains(&first.distance));
    }

    #[test]
    fn released_conflicts_are_transitive_but_do_not_split_track_sections() {
        let links = Links::new([[(0, 0), (1, 13)], [(1, 13), (2, 5)]]);
        assert_eq!(links.members((0, 0)).len(), 3);
        assert!(links.members((2, 5)).contains(&(0, 0)));
        assert!(links.members((1, 14)).is_empty());
    }
}
