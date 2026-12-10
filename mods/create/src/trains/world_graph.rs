//! ITrackBlock.walkConnectedTracks and TrackBlock.getConnected from Create 6.0.10.
//! RailCell distinguishes an ordinary block from unloaded world data.
use super::{
    curve::CurveRecord,
    graph::{DiscoveredLocation, TrackGraph, TrackNodeLocation},
    math::Vec3,
    propagate::{self, PropagationError, TrackWorld},
    runtime::ANDESITE,
    track::TrackShape,
};
use moddedmc_api::Pos;
use std::cell::Cell;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum RailCell {
    Rail(TrackShape, &'static str, Vec<CurveRecord>),
    Other,
    Unloaded,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GraphReadError {
    MissingRail,
    UnknownWorldData,
    UnsupportedTurnOrPortal,
    Propagation(PropagationError),
}

pub(super) struct RailWorld<'a, F> {
    pub dimension: &'a str,
    read: F,
    unknown: Cell<bool>,
    unsupported: Cell<bool>,
}

impl<'a, F> RailWorld<'a, F>
where
    F: Fn(Pos) -> RailCell,
{
    pub fn new(dimension: &'a str, read: F) -> Self {
        Self {
            dimension,
            read,
            unknown: Cell::new(false),
            unsupported: Cell::new(false),
        }
    }

    fn connected_from_block(
        &self,
        pos: Pos,
        shape: TrackShape,
        material: &str,
        curves: Vec<CurveRecord>,
        from: Option<&TrackNodeLocation>,
    ) -> Vec<DiscoveredLocation> {
        // Portals and turn-bearing endpoints need BE and dimension resolution.
        if matches!(
            shape,
            TrackShape::None
                | TrackShape::TeleportNorth
                | TrackShape::TeleportSouth
                | TrackShape::TeleportEast
                | TrackShape::TeleportWest
        ) {
            self.unsupported.set(true);
            return Vec::new();
        }
        let axes = shape.axes();
        let mut result = Vec::with_capacity(axes.len() * 2);
        let center = Vec3 {
            x: f64::from(pos.x) + 0.5,
            y: f64::from(pos.y) + if axes[0].y != 0.0 { 0.5 } else { 0.0 },
            z: f64::from(pos.z) + 0.5,
        };
        for &axis in axes {
            let first =
                TrackNodeLocation::from_world(self.dimension, center.plus(axis.scale(0.5)), 0);
            let second =
                TrackNodeLocation::from_world(self.dimension, center.minus(axis.scale(0.5)), 0);
            let make = |location, sample: Vec3| DiscoveredLocation {
                location,
                direction: Some(axis.normalized()),
                normal: shape.normal(),
                material_a: material.to_owned(),
                material_b: self.material_at(sample).to_owned(),
                forced: false,
                turn: None,
            };
            let positive = center.plus(axis);
            let negative = center.minus(axis);
            match from {
                None => {
                    result.push(make(first, positive));
                    result.push(make(second, negative));
                }
                Some(node) if node == &first && node == &second => {}
                Some(node) if node == &first => result.push(make(second, negative)),
                Some(node) if node == &second => result.push(make(first, positive)),
                Some(_) => {}
            }
        }
        for curve in curves {
            let [a, b] = curve
                .starts
                .map(|start| TrackNodeLocation::from_world(self.dimension, start, 0));
            if from.is_none() || from == Some(&a) {
                result.push(DiscoveredLocation {
                    location: b,
                    direction: None,
                    normal: curve.normals[1],
                    material_a: curve.material.clone(),
                    material_b: curve.material.clone(),
                    forced: true,
                    turn: Some(curve.clone()),
                });
            }
            if from.is_none() {
                result.push(DiscoveredLocation {
                    location: a,
                    direction: None,
                    normal: curve.normals[0],
                    material_a: curve.material.clone(),
                    material_b: curve.material.clone(),
                    forced: true,
                    turn: Some(curve.secondary()),
                });
            }
        }
        result
    }

    // ITrackBlock samples across each boundary before deciding where an edge ends.
    fn material_at(&self, point: Vec3) -> &'static str {
        let pos = Pos {
            x: point.x.floor() as i32,
            y: point.y.floor() as i32,
            z: point.z.floor() as i32,
        };
        match self.cell(pos) {
            RailCell::Rail(_, material, _) => material,
            _ => ANDESITE,
        }
    }

    pub fn cell(&self, pos: Pos) -> RailCell {
        (self.read)(pos)
    }

    pub fn initial_ends(&self, pos: Pos) -> Result<Vec<DiscoveredLocation>, GraphReadError> {
        match (self.read)(pos) {
            RailCell::Rail(shape, material, curves) => {
                let ends = self.connected_from_block(pos, shape, material, curves, None);
                if self.unsupported.get() {
                    Err(GraphReadError::UnsupportedTurnOrPortal)
                } else {
                    Ok(ends)
                }
            }
            RailCell::Other => Err(GraphReadError::MissingRail),
            RailCell::Unloaded => Err(GraphReadError::UnknownWorldData),
            RailCell::Unsupported => Err(GraphReadError::UnsupportedTurnOrPortal),
        }
    }

    /// A crossing carries independent branches that can share one rail block.
    pub fn graphs_at(&self, pos: Pos) -> Result<Vec<TrackGraph>, GraphReadError> {
        self.unknown.set(false);
        self.unsupported.set(false);
        let ends = self.initial_ends(pos)?;
        let straight = ends
            .iter()
            .take_while(|end| end.direction.is_some())
            .count();
        if straight <= 2 {
            return Ok(vec![self.discover(&ends)?]);
        }
        // connected_from_block emits two straight endpoints per axis, then curve endpoints.
        ends[..straight]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|ends| self.discover(ends))
            .collect()
    }

    fn discover(&self, ends: &[DiscoveredLocation]) -> Result<TrackGraph, GraphReadError> {
        if ends.is_empty() {
            return Err(GraphReadError::MissingRail);
        }
        let graph = propagate::discover_graph(self, ends).map_err(GraphReadError::Propagation)?;
        if self.unknown.get() {
            return Err(GraphReadError::UnknownWorldData);
        }
        if self.unsupported.get() {
            return Err(GraphReadError::UnsupportedTurnOrPortal);
        }
        Ok(graph)
    }
}

impl<F> TrackWorld for RailWorld<'_, F>
where
    F: Fn(Pos) -> RailCell,
{
    fn walk_connected(&self, from: &TrackNodeLocation) -> Vec<DiscoveredLocation> {
        if from.dimension != self.dimension {
            return Vec::new();
        }
        let mut result = Vec::new();
        for [x, y, z] in from.adjacent_blocks() {
            let pos = Pos { x, y, z };
            match (self.read)(pos) {
                RailCell::Rail(shape, material, curves) => result
                    .extend(self.connected_from_block(pos, shape, material, curves, Some(from))),
                RailCell::Unloaded => self.unknown.set(true),
                RailCell::Unsupported => self.unsupported.set(true),
                RailCell::Other => {}
            }
        }
        result
    }
}
