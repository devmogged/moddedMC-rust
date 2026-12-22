//! A wheel's directed position on a Create track graph.

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

use super::{
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    math::Vec3,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct TravellingPoint {
    from: TrackNodeLocation,
    to: TrackNodeLocation,
    position: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    curve: Option<bool>,
}

impl TravellingPoint {
    pub(super) fn new(edge: &TrackEdge, position: f64) -> Self {
        Self {
            from: edge.from.clone(),
            to: edge.to.clone(),
            position,
            curve: Some(edge.turn.is_some()),
        }
    }

    pub(super) fn edge<'a>(&self, graph: &'a TrackGraph) -> Option<&'a TrackEdge> {
        graph.edge(&self.from, &self.to)
    }

    /// Look at this same physical wheel from either direction of travel without
    /// changing its stored edge or copying node names on each train tick.
    pub(super) fn directed<'g>(
        &self,
        graph: &'g TrackGraph,
        backwards: bool,
    ) -> Option<(&'g TrackEdge, f64)> {
        if backwards {
            let edge = graph.edge(&self.to, &self.from)?;
            Some((edge, edge.length() - self.position))
        } else {
            Some((self.edge(graph)?, self.position))
        }
    }

    pub(super) fn offset(&self) -> f64 {
        self.position
    }

    pub(super) fn location(&self, graph: &TrackGraph) -> Option<Vec3> {
        let edge = self.edge(graph)?;
        let length = edge.length();
        (length > 0.0 && (0.0..=length).contains(&self.position))
            .then(|| edge.position(self.position / length))
    }

    pub(super) fn valid_on(&self, graph: &TrackGraph) -> bool {
        self.edge(graph).is_some_and(|edge| {
            edge.length() > 0.0
                && (0.0..=edge.length()).contains(&self.position)
                && self.curve.is_none_or(|curve| curve == edge.turn.is_some())
        })
    }

    /// Upgrade old saved wheels while their original edge is still available.
    pub(super) fn remember_geometry(&mut self, graph: &TrackGraph) -> bool {
        if self.curve.is_some() || !self.valid_on(graph) {
            return false;
        }
        self.curve = self.edge(graph).map(|edge| edge.turn.is_some());
        true
    }

    /// Create reattaches wheels after graph propagation splits or merges straight
    /// edges. Preserve the directed world-space position, not the old edge offset.
    /// A missing curved edge cannot be reconstructed from its endpoints.
    pub(super) fn reattach(&self, graph: &TrackGraph, legacy_straight: bool) -> Option<Self> {
        if self.valid_on(graph) {
            return Some(Self::new(self.edge(graph)?, self.position));
        }
        if self.curve.unwrap_or(!legacy_straight) || self.from.dimension != self.to.dimension {
            return None;
        }
        let from = self.from.world();
        let span = self.to.world().minus(from);
        let length = span.dot(span).sqrt();
        if length <= 0.0 || !(0.0..=length).contains(&self.position) {
            return None;
        }
        let direction = span.scale(1.0 / length);
        let location = from.plus(direction.scale(self.position));
        let mut interior = None;
        let mut endpoint = None;
        const EPSILON: f64 = 1.0e-6;
        for edge in graph.connections.values().flat_map(|edges| edges.values()) {
            if edge.turn.is_some()
                || edge.from.dimension != self.from.dimension
                || edge.to.dimension != self.to.dimension
                || edge.direction(true).dot(direction) < 1.0 - EPSILON
            {
                continue;
            }
            let offset = location.minus(edge.from.world());
            let distance = offset.dot(direction);
            let length = edge.length();
            let error = offset.minus(direction.scale(distance));
            if distance < -EPSILON
                || distance > length + EPSILON
                || error.dot(error) > EPSILON * EPSILON
            {
                continue;
            }
            let distance = distance.clamp(0.0, length);
            // At a shared node prefer the outgoing edge in the wheel's direction.
            let slot = if distance < length - EPSILON {
                &mut interior
            } else {
                &mut endpoint
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(Self::new(edge, distance));
        }
        interior.or(endpoint)
    }

    /// During assembly, both wheel points must stay on the station's straight run.
    pub(super) fn travel_straight(&mut self, graph: &TrackGraph, distance: f64) -> Option<f64> {
        self.travel(graph, distance, |edge, forward| {
            next_edges(graph, edge, forward).find(|edge| edge.turn.is_none())
        })
    }

    pub(super) fn travel<'a>(
        &mut self,
        graph: &'a TrackGraph,
        distance: f64,
        select: impl FnMut(&'a TrackEdge, bool) -> Option<&'a TrackEdge>,
    ) -> Option<f64> {
        self.travel_until(graph, distance, select, |_, _, _| None)
    }

    pub(super) fn travel_until<'a>(
        &mut self,
        graph: &'a TrackGraph,
        distance: f64,
        mut select: impl FnMut(&'a TrackEdge, bool) -> Option<&'a TrackEdge>,
        mut stop: impl FnMut(&TrackEdge, f64, f64) -> Option<f64>,
    ) -> Option<f64> {
        let mut edge = self.edge(graph)?;
        let mut position = self.position;
        if edge.length() == 0.0 || !(0.0..=edge.length()).contains(&position) {
            return None;
        }
        let forward = distance >= 0.0;
        let mut remaining = distance;
        let mut crossings = 0;
        loop {
            let length = edge.length();
            let t = position / length;
            let increment = if let Some(turn) = &edge.turn {
                if remaining.abs() <= 5.0 {
                    turn.geometry.increment_t(t, remaining / length) - t
                } else {
                    remaining / length
                }
            } else {
                remaining / length
            };
            let next = position + increment * length;
            if let Some(limit) = stop(edge, position, next.clamp(0.0, length)) {
                remaining -= limit - position;
                position = limit;
                break;
            }
            if (0.0..=length).contains(&next) {
                position = next;
                remaining = 0.0;
                break;
            }
            let end = if forward { length } else { 0.0 };
            let before = remaining;
            remaining *= ((end - next) / (position - next)).clamp(0.0, 1.0);
            crossings += 1;
            // Configurable speeds may be far beyond one safe simulation step.
            // Fail without publishing a partial wheel update on non-progress or
            // when an extreme speed would walk thousands of tracks in one tick.
            if crossings > 4096 || (end != position && remaining == before) {
                return None;
            }
            let Some(next_edge) = select(edge, forward) else {
                position = end;
                break;
            };
            edge = next_edge;
            position = if forward { 0.0 } else { edge.length() };
        }
        self.from.clone_from(&edge.from);
        self.to.clone_from(&edge.to);
        self.position = position;
        self.curve = Some(edge.turn.is_some());
        Some(distance - remaining)
    }
}

pub(super) fn next_edges<'a>(
    graph: &'a TrackGraph,
    edge: &'a TrackEdge,
    forward: bool,
) -> impl Iterator<Item = &'a TrackEdge> {
    let (junction, behind) = if forward {
        (&edge.to, &edge.from)
    } else {
        (&edge.from, &edge.to)
    };
    graph
        .connections
        .get(junction)
        .into_iter()
        .flatten()
        .filter_map(move |(node, next)| {
            if node == behind {
                return None;
            }
            let (candidate, compatible) = if forward {
                (next, edge.can_travel_to(next))
            } else {
                let previous = graph.edge(node, junction)?;
                (previous, previous.can_travel_to(edge))
            };
            (compatible && candidate.train_can_enter() && candidate.length() > 0.0)
                .then_some(candidate)
        })
}

/// TravellingPoint.follow uses the wheel in front of this one to resolve a junction.
fn distance_to_edge(
    graph: &TrackGraph,
    first: &TrackEdge,
    target: &TrackEdge,
    forward: bool,
) -> usize {
    let mut pending = VecDeque::from([(first, 0)]);
    let mut visited = HashSet::new();
    while let Some((edge, depth)) = pending.pop_front() {
        if std::ptr::eq(edge, target) {
            return depth;
        }
        if visited.len() >= 20 {
            break;
        }
        if visited.insert((&edge.from, &edge.to)) {
            pending.extend(next_edges(graph, edge, forward).map(|next| (next, depth + 1)));
        }
    }
    usize::MAX
}

pub(super) fn select_edge<'a>(
    graph: &'a TrackGraph,
    edge: &'a TrackEdge,
    forward: bool,
    steer: f64,
    follow: Option<&TrackEdge>,
) -> Option<&'a TrackEdge> {
    let mut choices = next_edges(graph, edge, forward).peekable();
    let first = choices.next()?;
    if choices.peek().is_none() {
        return Some(first);
    }
    let junction = if forward { &edge.to } else { &edge.from };
    let up = graph.nodes.get(junction)?.normal;
    let normal = edge.direction(!forward).cross(up);
    std::iter::once(first).chain(choices).min_by(|a, b| {
        let score = |candidate: &TrackEdge| {
            let path = follow.map_or(0, |target| {
                distance_to_edge(graph, candidate, target, forward)
            });
            let dot = normal.dot(candidate.direction(forward));
            (path, (steer - dot).abs())
        };
        let (a_path, a_angle) = score(a);
        let (b_path, b_angle) = score(b);
        a_path
            .cmp(&b_path)
            .then_with(|| a_angle.total_cmp(&b_angle))
            .then_with(|| {
                let node = |edge: &'a TrackEdge| if forward { &edge.to } else { &edge.from };
                let (a, b) = (node(a), node(b));
                (a.x, a.y, a.z, a.y_offset_pixels).cmp(&(b.x, b.y, b.z, b.y_offset_pixels))
            })
    })
}

#[cfg(test)]
mod configured_motion_tests {
    use super::*;

    #[test]
    fn extreme_configured_distance_refuses_before_mutating_a_wheel() {
        let at = |x| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 99.0, z: 0.0 }, 0)
        };
        let [a, b, c] = [at(0.0), at(4.0), at(8.0)];
        let make = |from: &TrackNodeLocation, to: &TrackNodeLocation| TrackEdge {
            from: from.clone(),
            to: to.clone(),
            material: "create:andesite".into(),
            turn: None,
            switch_disabled: false,
            switch_request: None,
        };
        let mut graph = TrackGraph::default();
        graph
            .connections
            .entry(a.clone())
            .or_default()
            .insert(b.clone(), make(&a, &b));
        graph
            .connections
            .entry(b.clone())
            .or_default()
            .insert(c.clone(), make(&b, &c));
        let first = graph.edge(&a, &b).unwrap();
        let mut wheel = TravellingPoint::new(first, 1.0);
        let initial = wheel.clone();
        let next = |edge: &TrackEdge, _| (edge.from == a).then(|| graph.edge(&b, &c).unwrap());
        assert_eq!(wheel.travel(&graph, f64::from(f32::MAX), next), None);
        assert_eq!(wheel, initial);
        assert_eq!(wheel.travel(&graph, 5.0, next), Some(5.0));
        assert_eq!(
            wheel,
            TravellingPoint::new(graph.edge(&b, &c).unwrap(), 2.0)
        );
    }
}
