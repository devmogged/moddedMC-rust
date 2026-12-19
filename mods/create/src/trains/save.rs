//! TrackGraph/DimensionPalette NBT layout from Create 6.0.10.
//! Graph edges support straight or Bezier rail paths. Signal/point data is
//! not implemented and must be rejected rather than silently erased.

use super::{
    curve::CurveRecord,
    graph::{TrackGraph, TrackNodeLocation},
    math::Vec3,
};
use fastnbt::{IntArray, Value};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const OVERWORLD: &str = "minecraft:overworld";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct DimensionPalette {
    dimensions: Vec<String>,
}

impl DimensionPalette {
    pub fn encode(&mut self, dimension: &str) -> i32 {
        if let Some(index) = self.dimensions.iter().position(|key| key == dimension) {
            return index as i32;
        }
        let index = self.dimensions.len();
        self.dimensions.push(dimension.to_owned());
        index as i32
    }

    pub fn decode(&self, index: i32) -> &str {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.dimensions.get(index))
            .map_or(OVERWORLD, String::as_str)
    }
}

#[derive(Serialize, Deserialize)]
struct SavedDimension {
    #[serde(rename = "Id")]
    id: String,
}

#[derive(Serialize, Deserialize)]
struct SavedBlockPos {
    #[serde(rename = "X")]
    x: i32,
    #[serde(rename = "Y")]
    y: i32,
    #[serde(rename = "Z")]
    z: i32,
}

#[derive(Serialize, Deserialize)]
struct SavedLocation {
    #[serde(rename = "Pos")]
    pos: SavedBlockPos,
    #[serde(rename = "D", default)]
    dimension: i32,
    #[serde(rename = "YO", default, skip_serializing_if = "is_zero")]
    y_offset: i32,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[derive(Serialize, Deserialize)]
struct SavedNode {
    #[serde(rename = "Location")]
    location: SavedLocation,
    #[serde(rename = "Normal")]
    normal: Vec<f64>,
    #[serde(rename = "Connections", default, skip_serializing_if = "Vec::is_empty")]
    connections: Vec<SavedConnection>,
}

#[derive(Serialize, Deserialize)]
struct SavedConnection {
    #[serde(rename = "To")]
    to: i32,
    #[serde(rename = "EdgeData")]
    edge: SavedEdge,
}

#[derive(Serialize, Deserialize)]
struct SavedEdge {
    #[serde(rename = "Material")]
    material: String,
    #[serde(rename = "Signals", default)]
    signals: HashMap<String, Value>,
    // BezierConnection.write(BlockPos.ZERO) adds Positions/Starts/Axes/Normals.
    // Unknown fields are rejected by CurveRecord; nothing silently discarded.
    #[serde(flatten)]
    extra: HashMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct SavedGraph {
    #[serde(rename = "Id")]
    id: IntArray,
    #[serde(rename = "Color")]
    color: i32,
    #[serde(rename = "Nodes")]
    nodes: Vec<SavedNode>,
    #[serde(rename = "Points", default)]
    points: HashMap<String, Value>,
}

/// Saves one graph's real NBT compound, not an invented JSON representation.
/// The returned bytes are suitable as the named-root NBT payload of an entry
/// in RailwaySavedData.RailGraphs when WS-0 exposes persistent saved data.
pub(super) fn encode_track_graph(
    graph: &TrackGraph,
    id: [i32; 4],
    color: i32,
    palette: &mut DimensionPalette,
) -> Result<Vec<u8>, String> {
    let mut order: Vec<_> = graph.nodes.keys().cloned().collect();
    order.sort_by(|a, b| {
        (&a.dimension, a.x, a.y, a.z, a.y_offset_pixels).cmp(&(
            &b.dimension,
            b.x,
            b.y,
            b.z,
            b.y_offset_pixels,
        ))
    });
    let indices: HashMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(index, key)| (key.clone(), index as i32))
        .collect();
    let mut nodes = Vec::with_capacity(order.len());
    for key in &order {
        let Some(node) = graph.nodes.get(key) else {
            return Err("missing graph node".into());
        };
        let mut connections = Vec::new();
        if let Some(edges) = graph.connections.get(key) {
            for (other, edge) in edges {
                let Some(to) = indices.get(other) else {
                    return Err("dangling graph edge".into());
                };
                connections.push(SavedConnection {
                    to: *to,
                    edge: SavedEdge {
                        material: edge.material.clone(),
                        signals: HashMap::new(),
                        extra: match &edge.turn {
                            Some(turn) => {
                                let mut fields = turn.record.to_nbt_fields()?;
                                // TrackEdge.write overwrites the turn's Material tag.
                                fields.remove("Material");
                                fields
                            }
                            None => HashMap::new(),
                        },
                    },
                });
            }
        }
        connections.sort_by_key(|connection| connection.to);
        nodes.push(SavedNode {
            location: SavedLocation {
                pos: SavedBlockPos {
                    x: key.x,
                    y: key.y,
                    z: key.z,
                },
                dimension: palette.encode(&key.dimension),
                y_offset: key.y_offset_pixels,
            },
            normal: vec![node.normal.x, node.normal.y, node.normal.z],
            connections,
        });
    }
    fastnbt::to_bytes(&SavedGraph {
        id: IntArray::new(id.to_vec()),
        color,
        nodes,
        points: HashMap::new(),
    })
    .map_err(|err| err.to_string())
}

/// Reject unsupported signals, points, and inconsistent reverse curves.
/// Do not truncate Create data to a straight track when the curve is invalid.
pub(super) fn decode_track_graph(
    bytes: &[u8],
    palette: &DimensionPalette,
) -> Result<(TrackGraph, [i32; 4], i32), String> {
    let saved: SavedGraph = fastnbt::from_bytes(bytes).map_err(|err| err.to_string())?;
    let id = match &*saved.id {
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return Err("invalid graph UUID int array".into()),
    };
    if !saved.points.is_empty() {
        return Err("graph point storage requires M2".into());
    }

    let mut graph = TrackGraph::default();
    let mut locations = Vec::with_capacity(saved.nodes.len());
    for node in &saved.nodes {
        let normal = match node.normal.as_slice() {
            [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Vec3 {
                x: *x,
                y: *y,
                z: *z,
            },
            _ => return Err("invalid node normal".into()),
        };
        let location = TrackNodeLocation {
            dimension: palette.decode(node.location.dimension).to_owned(),
            x: node.location.pos.x,
            y: node.location.pos.y,
            z: node.location.pos.z,
            y_offset_pixels: node.location.y_offset,
        };
        if !graph.create_node_if_absent(location.clone(), normal) {
            return Err("duplicate graph node".into());
        }
        locations.push(location);
    }

    let mut directed = HashMap::new();
    for (from, node) in saved.nodes.iter().enumerate() {
        for link in &node.connections {
            let to = usize::try_from(link.to).map_err(|_| "negative edge index")?;
            if to >= locations.len() || from == to {
                return Err("invalid edge index".into());
            }
            if !link.edge.signals.is_empty() {
                return Err("signal edge requires M2".into());
            }
            let curve = if link.edge.extra.is_empty() {
                None
            } else {
                // TrackEdge.read passes the same compound to BezierConnection.read.
                let mut fields = link.edge.extra.clone();
                fields.insert("Material".into(), Value::String(link.edge.material.clone()));
                Some(CurveRecord::from_nbt_fields(&fields)?)
            };
            if directed
                .insert((from, to), (link.edge.material.as_str(), curve))
                .is_some()
            {
                return Err("duplicate directed edge".into());
            }
        }
    }

    let mut connected = HashSet::new();
    for (&(from, to), (material, curve)) in &directed {
        let Some((reverse_material, reverse_curve)) = directed.get(&(to, from)) else {
            return Err("missing reverse edge".into());
        };
        if material != reverse_material
            || curve.as_ref().map(CurveRecord::secondary) != *reverse_curve
        {
            return Err("mismatched reverse edge or curve".into());
        }
        if connected.insert((from.min(to), from.max(to)))
            && !graph.connect_nodes_with_curve(
                &locations[from],
                &locations[to],
                material,
                curve.clone(),
            )
        {
            return Err("failed to connect graph edge".into());
        }
    }
    Ok((graph, id, saved.color))
}

/// Complete save-global Create RailwaySavedData root. Signal groups, stations and
/// trains are not implemented in M1, so nonempty values are rejected on load.
#[derive(Debug, Default)]
pub(super) struct RailwayData {
    pub graphs: Vec<RailwayGraph>,
    crossings: std::sync::OnceLock<Vec<super::signal_intersections::Crossing>>,
}

#[derive(Debug)]
pub(super) struct RailwayGraph {
    pub uuid: [i32; 4],
    pub color: i32,
    pub graph: TrackGraph,
}

#[derive(Serialize, Deserialize)]
struct RailwayNbt {
    #[serde(rename = "RailGraphs", default)]
    rail_graphs: Vec<HashMap<String, Value>>,
    #[serde(rename = "SignalBlocks", default)]
    signal_blocks: Vec<HashMap<String, Value>>,
    #[serde(rename = "Trains", default)]
    trains: Vec<HashMap<String, Value>>,
    #[serde(rename = "DimensionPalette", default)]
    dimensions: Vec<SavedDimension>,
}

impl RailwayData {
    /// RailwaySavedData.save: write RailGraphs, SignalBlocks, Trains and
    /// DimensionPalette. Graph serialization itself reuses TrackGraph.write.
    pub fn to_nbt(&self) -> Result<Vec<u8>, String> {
        let mut palette = DimensionPalette::default();
        let mut graphs = Vec::with_capacity(self.graphs.len());
        let mut seen = HashSet::new();
        for network in &self.graphs {
            if !seen.insert(network.uuid) {
                return Err("duplicate railway graph UUID".into());
            }
            let bytes =
                encode_track_graph(&network.graph, network.uuid, network.color, &mut palette)?;
            graphs.push(fastnbt::from_bytes(&bytes).map_err(|err| err.to_string())?);
        }
        fastnbt::to_bytes(&RailwayNbt {
            rail_graphs: graphs,
            signal_blocks: Vec::new(),
            trains: Vec::new(),
            dimensions: palette
                .dimensions
                .into_iter()
                .map(|id| SavedDimension { id })
                .collect(),
        })
        .map_err(|err| err.to_string())
    }

    /// RailwaySavedData.load: decode dimension palette before graphs; reject
    /// future milestone data rather than silently discarding it on next save.
    pub fn from_nbt(bytes: &[u8]) -> Result<Self, String> {
        let data: RailwayNbt = fastnbt::from_bytes(bytes).map_err(|err| err.to_string())?;
        if !data.signal_blocks.is_empty() {
            return Err("signal groups require M2".into());
        }
        if !data.trains.is_empty() {
            return Err("trains require M3".into());
        }
        let palette = DimensionPalette {
            dimensions: data.dimensions.into_iter().map(|row| row.id).collect(),
        };
        let mut seen = HashSet::new();
        let mut graphs = Vec::with_capacity(data.rail_graphs.len());
        for raw in data.rail_graphs {
            let bytes = fastnbt::to_bytes(&raw).map_err(|err| err.to_string())?;
            let (graph, uuid, color) = decode_track_graph(&bytes, &palette)?;
            if !seen.insert(uuid) {
                return Err("duplicate railway graph UUID".into());
            }
            graphs.push(RailwayGraph { uuid, color, graph });
        }
        Ok(Self {
            graphs,
            ..Self::default()
        })
    }

    pub(super) fn crossings(&self) -> &[super::signal_intersections::Crossing] {
        self.crossings
            .get_or_init(|| super::signal_intersections::discover(&self.graphs))
    }

    pub fn total_nodes(&self) -> usize {
        self.graphs.iter().map(|g| g.graph.nodes.len()).sum()
    }

    pub fn total_directed_edges(&self) -> usize {
        self.graphs
            .iter()
            .flat_map(|g| g.graph.connections.values())
            .map(HashMap::len)
            .sum()
    }
}
