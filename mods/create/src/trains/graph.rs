//! Graph-node geometry and connectivity from Create 6.0.10's TrackNodeLocation,
//! TrackPropagator and TrackGraph. World discovery and NBT integration follow.

use super::{bezier::BezierGeometry, curve::CurveRecord, math::Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// TrackGraph.nodeNetIdGenerator is shared across every graph in the process.

/// Create packs horizontal positions in half-blocks and vertical positions in
/// whole blocks; a second field carries the vertical smoothing in pixels.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub(super) struct TrackNodeLocation {
    pub dimension: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub y_offset_pixels: i32,
}

impl TrackNodeLocation {
    pub fn from_world(dimension: &str, pos: Vec3, y_offset_pixels: i32) -> Self {
        // Math.round in Java breaks negative ties towards positive infinity.
        Self {
            dimension: dimension.to_owned(),
            x: (pos.x * 2.0 + 0.5).floor() as i32,
            y: (pos.y.floor() as i32).saturating_mul(2),
            z: (pos.z * 2.0 + 0.5).floor() as i32,
            y_offset_pixels,
        }
    }

    pub fn world(&self) -> Vec3 {
        Vec3 {
            x: f64::from(self.x) / 2.0,
            y: f64::from(self.y) / 2.0 + f64::from(self.y_offset_pixels) / 16.0,
            z: f64::from(self.z) / 2.0,
        }
    }

    /// Block positions probed by TrackNodeLocation.allAdjacent.
    pub fn adjacent_blocks(&self) -> HashSet<[i32; 3]> {
        let mut result = HashSet::new();
        let center = self.world();
        let center_y = center.y - f64::from(self.y_offset_pixels) / 16.0;
        for x in [-0.125, 0.125] {
            for y in [-0.125, 0.125] {
                for z in [-0.125, 0.125] {
                    result.insert([
                        (center.x + x).floor() as i32,
                        (center_y + y).floor() as i32,
                        (center.z + z).floor() as i32,
                    ]);
                }
            }
        }
        result
    }
}

/// Metadata produced by ITrackBlock.getConnected, before the graph is reduced.
#[derive(Clone, Debug)]
pub(super) struct DiscoveredLocation {
    pub location: TrackNodeLocation,
    pub direction: Option<Vec3>,
    pub normal: Vec3,
    pub material_a: String,
    pub material_b: String,
    pub forced: bool,
    /// TrackNodeLocation.DiscoveredLocation.turn (only when reached via a curve).
    pub turn: Option<CurveRecord>,
}

impl DiscoveredLocation {
    fn deviates_from(&self, direction: Vec3) -> bool {
        self.direction
            .is_some_and(|next| direction.normalized().dot(next.normalized()).abs() < 7.0 / 8.0)
    }
}

/// TrackPropagator.isValidGraphNodeLocation: keep endpoints, junctions, bends,
/// material boundaries and periodic nodes in otherwise long straight tracks.
pub(super) fn is_valid_graph_node(
    current: &DiscoveredLocation,
    next: &[DiscoveredLocation],
    first: bool,
) -> bool {
    if next.len() as isize - isize::from(first) != 1 {
        return true;
    }
    if current.forced
        || current.material_a != current.material_b
        || next.iter().any(|node| node.forced)
        || current
            .direction
            .is_some_and(|direction| next.iter().any(|node| node.deviates_from(direction)))
    {
        return true;
    }

    let pos = current.location.world();
    let centered_x = (pos.x - (pos.x + 0.5).floor()).abs() > 1.0e-5;
    let centered_z = (pos.z - (pos.z + 0.5).floor()).abs() > 1.0e-5;
    if centered_x && !centered_z {
        ((pos.z + 0.5).floor() as i32) % 16 == 0
    } else {
        ((pos.x + 0.5).floor() as i32) % 16 == 0
    }
}

// Pending: M3 train graph uses network node IDs
#[derive(Clone, Debug)]
pub(super) struct TrackNode {
    pub normal: Vec3,
}

/// Cached runtime curve; controls and length are not recalculated per train tick.
// Pending: M3 carriage motion uses cached curve runtime geometry
#[derive(Clone, Debug)]
pub(super) struct TrackTurn {
    pub record: CurveRecord,
    pub geometry: BezierGeometry,
    // Navigation scouts this immutable edge every tick. A gentle straight ramp is
    // curved rail geometry, but does not count as a corner for train speed.
    pub slows_navigation: bool,
}

impl TrackTurn {
    fn new(record: CurveRecord) -> Option<Self> {
        let geometry = record.geometry()?;
        let slows_navigation = needs_turn_speed(record.starts, record.axes, geometry.length());
        Some(Self {
            record,
            geometry,
            slows_navigation,
        })
    }
}

// Navigation.tick's turn scout compares the inward endpoint axes projected into
// the horizontal plane, not the instantaneous pitch or the change in heading.
fn needs_turn_speed(starts: [Vec3; 2], axes: [Vec3; 2], length: f64) -> bool {
    let rise = (starts[1].y - starts[0].y).abs();
    let axes_error = (axes[0].x + axes[1].x).hypot(axes[0].z + axes[1].z);
    !(rise > 1.0 / 16.0 && axes_error < 1.0 / 64.0 && rise / length < f64::from(0.225_f32))
}

#[test]
fn release_grade_exception_has_strict_height_heading_and_gradient_boundaries() {
    let point = |x, y, z| Vec3 { x, y, z };
    let first = point(1.0, 0.0, 0.0);
    let check = |rise, offset, length| {
        needs_turn_speed(
            [point(0.0, 0.0, 0.0), point(20.0, rise, 0.0)],
            [first, point(-1.0, 0.0, offset)],
            length,
        )
    };
    assert!(!check(3.0, 0.0, 20.0));
    assert!(!check(-3.0, 0.0, 20.0));
    assert!(check(0.0, 0.0, 20.0));
    assert!(check(1.0 / 16.0, 0.0, 20.0));
    assert!(check(3.0, 1.0 / 64.0, 20.0));
    assert!(check(f64::from(0.225_f32) * 20.0, 0.0, 20.0));
    assert!(check(6.0, 0.0, 20.0));
}

/// A directed edge, straight or curved, with matching reverse edge.
// Pending: M3 pathfinding consumes directed edge endpoints
#[derive(Clone, Debug)]
pub(super) struct TrackEdge {
    pub from: TrackNodeLocation,
    pub to: TrackNodeLocation,
    pub material: String,
    pub turn: Option<TrackTurn>,
    pub switch_disabled: bool,
    pub switch_request: Option<super::switches::AutomaticRequest>,
}

// Pending: M3 graph traversal consumes directed travel predicates
impl TrackEdge {
    pub(super) fn train_can_enter(&self) -> bool {
        !self.switch_disabled || self.switch_request.is_some()
    }

    pub fn length(&self) -> f64 {
        if self.from.dimension != self.to.dimension {
            0.0
        } else if let Some(turn) = &self.turn {
            turn.geometry.length()
        } else {
            self.from.world().distance(self.to.world())
        }
    }

    pub(super) fn position(&self, t: f64) -> Vec3 {
        if let Some(turn) = &self.turn {
            turn.geometry.position(t)
        } else {
            self.from
                .world()
                .scale(1.0 - t)
                .plus(self.to.world().scale(t))
        }
    }

    pub(super) fn direction(&self, from_first: bool) -> Vec3 {
        let (a, b) = if from_first { (0.25, 0.0) } else { (1.0, 0.75) };
        self.position(a).minus(self.position(b)).normalized()
    }

    pub fn can_travel_to(&self, other: &Self) -> bool {
        if self.from.dimension != self.to.dimension || other.from.dimension != other.to.dimension {
            return true;
        }
        self.direction(false).dot(other.direction(true)) > 7.0 / 8.0
    }
}

/// TrackGraph's location-indexed nodes and two directed edges per connection.
#[derive(Default, Debug)]
pub(super) struct TrackGraph {
    pub nodes: HashMap<TrackNodeLocation, TrackNode>,
    pub connections: HashMap<TrackNodeLocation, HashMap<TrackNodeLocation, TrackEdge>>,
    pub has_automatic_switches: bool,
}

// Pending: rail removal and graph splits are later M1 work
impl TrackGraph {
    pub(super) fn edge(
        &self,
        from: &TrackNodeLocation,
        to: &TrackNodeLocation,
    ) -> Option<&TrackEdge> {
        self.connections.get(from)?.get(to)
    }

    pub(super) fn disable_switch_leg(
        &mut self,
        from: &TrackNodeLocation,
        to: &TrackNodeLocation,
        request: Option<super::switches::AutomaticRequest>,
    ) {
        self.has_automatic_switches |= request.is_some();
        for (from, to) in [(from, to), (to, from)] {
            if let Some(edge) = self
                .connections
                .get_mut(from)
                .and_then(|edges| edges.get_mut(to))
            {
                if !edge.switch_disabled || request.is_none() {
                    edge.switch_request = request;
                }
                edge.switch_disabled = true;
            }
        }
    }

    pub fn create_node_if_absent(&mut self, location: TrackNodeLocation, normal: Vec3) -> bool {
        if self.nodes.contains_key(&location) {
            return false;
        }
        self.nodes.insert(location, TrackNode { normal });
        true
    }

    pub fn connect_nodes_with_curve(
        &mut self,
        a: &TrackNodeLocation,
        b: &TrackNodeLocation,
        material: &str,
        curve: Option<CurveRecord>,
    ) -> bool {
        if a == b || !self.nodes.contains_key(a) || !self.nodes.contains_key(b) {
            return false;
        }
        if self
            .connections
            .get(a)
            .is_some_and(|connections| connections.contains_key(b))
        {
            return false;
        }
        let reverse_turn = match curve.as_ref().map(|turn| TrackTurn::new(turn.secondary())) {
            Some(None) => return false,
            Some(Some(turn)) => Some(turn),
            None => None,
        };
        let forward_turn = match curve.map(TrackTurn::new) {
            Some(None) => return false,
            Some(Some(turn)) => Some(turn),
            None => None,
        };
        let forward = TrackEdge {
            from: a.clone(),
            to: b.clone(),
            material: material.to_owned(),
            turn: forward_turn,
            switch_disabled: false,
            switch_request: None,
        };
        let reverse = TrackEdge {
            from: b.clone(),
            to: a.clone(),
            material: material.to_owned(),
            turn: reverse_turn,
            switch_disabled: false,
            switch_request: None,
        };
        self.connections
            .entry(a.clone())
            .or_default()
            .insert(b.clone(), forward);
        self.connections
            .entry(b.clone())
            .or_default()
            .insert(a.clone(), reverse);
        true
    }
}
