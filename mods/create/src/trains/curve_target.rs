//! Create's BezierTrackPointLocation and TrackBlockOutline segment picking.

use moddedmc_api::{
    Pos,
    content::{CollisionBox, World},
    entities::Entity,
};
use serde::{Deserialize, Serialize};

use super::{
    graph::{TrackEdge, TrackTurn},
    math::Vec3,
    railway,
    save::RailwayData,
    targeting::Selection,
};
use crate::collider::Collider;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub(super) struct CurvePoint {
    pub end: [i32; 3],
    pub segment: u16,
}

impl CurvePoint {
    /// StationMarker uses the actual connection's Bezier parameter, not the
    /// train's integrated walking distance or the outline's segment LUT.
    pub(super) fn map_position(self, world: World<'_>, start: Pos) -> Option<Pos> {
        let curve = super::curve::read(world, start)?
            .into_iter()
            .find(|curve| curve.block_positions[1] == self.end)?;
        let geometry = curve.geometry()?;
        let segment = usize::from(self.segment) + 1;
        if segment > geometry.segment_count() {
            return None;
        }
        let at = geometry.position(segment as f64 / geometry.segment_count() as f64);
        Some(Pos {
            x: at.x.floor() as i32,
            y: at.y.floor() as i32,
            z: at.z.floor() as i32,
        })
    }

    pub(super) fn locate<'a>(
        self,
        data: &'a RailwayData,
        target: &Selection,
    ) -> Option<(&'a TrackEdge, f64)> {
        let [from, to] = if target.front {
            [self.end, target.target]
        } else {
            [target.target, self.end]
        };
        let edge = data
            .graphs
            .iter()
            .flat_map(|saved| saved.graph.connections.values())
            .flat_map(|edges| edges.values())
            .find(|edge| {
                edge.from.dimension == target.dimension
                    && edge
                        .turn
                        .as_ref()
                        .is_some_and(|turn| turn.record.block_positions == [from, to])
            })?;
        let turn = edge.turn.as_ref()?;
        let segment = usize::from(self.segment);
        if segment + 1 >= turn.geometry.segment_count() {
            return None;
        }
        let distance = f64::from(self.segment + 1) / 2.0;
        Some((
            edge,
            if target.front {
                edge.length() - distance
            } else {
                distance
            },
        ))
    }
}

fn array(vector: Vec3) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3 { x, y, z }
}

fn turn_bounds(turn: &TrackTurn) -> Collider {
    let [start, end] = turn.record.starts;
    let [at_start, at_end] = turn.record.axes;
    let amount = turn.geometry.handle_length();
    let corners = [
        array(start),
        array(end),
        array(start.plus(at_start.normalized().scale(amount))),
        array(end.plus(at_end.normalized().scale(amount))),
    ];
    Collider::from_shape(CollisionBox {
        min: std::array::from_fn(|axis| {
            corners
                .iter()
                .map(|point| point[axis])
                .fold(f64::INFINITY, f64::min)
                - 1.5
        }),
        max: std::array::from_fn(|axis| {
            corners
                .iter()
                .map(|point| point[axis])
                .fold(f64::NEG_INFINITY, f64::max)
                + 1.5
        }),
    })
}

fn select_segment(turn: &TrackTurn, start: Vec3, end: Vec3) -> Option<(u16, f64, Vec3)> {
    turn_bounds(turn).clip(array(start), array(end))?;
    let geometry = &turn.geometry;
    // TrackVoxelShapes.orthogonal, centred at the curve segment.
    let shape = Collider::from_shape(CollisionBox {
        min: [-1.375, -0.125, -0.5],
        max: [1.375, 0.125, 0.5],
    });
    (0..geometry.segment_count().saturating_sub(1))
        .filter_map(|index| {
            let first = geometry.position(geometry.segment_t(index)?);
            let last = geometry.position(geometry.segment_t(index + 2)?);
            let forward = last.minus(first).normalized();
            let middle = first.plus(last).scale(0.5);
            if forward.dot(forward) == 0.0 {
                return None;
            }
            let yaw = forward.x.atan2(forward.z);
            let pitch = -forward.y.atan2(forward.x.hypot(forward.z));
            let (sy, cy) = (-yaw).sin_cos();
            let (sx, cx) = (-pitch).sin_cos();
            let local = |position: Vec3| {
                let [x, y, z] = array(position.minus(middle));
                let inclined_z = y * sx + z * cx;
                [
                    x * cy + inclined_z * sy,
                    y * cx - z * sx,
                    inclined_z * cy - x * sy,
                ]
            };
            let hit = shape.clip(local(start), local(end))?;
            let offset = vector(local(start.plus(end.minus(start).scale(hit))));
            let centre = offset.minus(Vec3 {
                x: 0.0,
                y: 0.25,
                z: 0.0,
            });
            Some((index as u16, hit, forward, centre.dot(centre)))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .map(|(index, distance, forward, _)| (index, distance, forward))
}

pub(super) fn pick(world: World<'_>, player: Entity<'_>, creative: bool) -> Option<Selection> {
    let network = railway::read(&world).ok()?;
    pick_in(&network, world, player, creative)
}

pub(super) fn pick_in(
    network: &RailwayData,
    world: World<'_>,
    player: Entity<'_>,
    creative: bool,
) -> Option<Selection> {
    if !player.may_build() {
        return None;
    }
    let view = player.view()?;
    let origin = vector(view.position).plus(Vec3 {
        x: 0.0,
        y: player.eye_height()?,
        z: 0.0,
    });
    let (sy, cy) = f64::from(view.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(view.pitch).to_radians().sin_cos();
    let look = Vec3 {
        x: -sy * cp,
        y: -sp,
        z: cy * cp,
    };
    let range = player
        .attribute_value("minecraft:block_interaction_range")
        .filter(|range| range.is_finite() && *range > 0.0)
        .unwrap_or(if creative { 5.0 } else { 4.5 });
    let end = origin.plus(look.scale(range));
    let dimension = world.dimension_id()?;
    network
        .graphs
        .iter()
        .flat_map(|saved| saved.graph.connections.values())
        .flat_map(|edges| edges.values())
        .filter(|edge| edge.from.dimension == dimension)
        .filter_map(|edge| {
            let turn = edge.turn.as_ref().filter(|turn| turn.record.primary)?;
            let (segment, distance, tangent) = select_segment(turn, origin, end)?;
            let [from, to] = turn.record.block_positions;
            let hit = origin.plus(end.minus(origin).scale(distance));
            let (block, entity) = world.raycast(array(origin), array(hit), Some(player.id()))?;
            (block.is_none() && entity.is_none()).then_some((distance, from, to, segment, tangent))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, from, to, segment, tangent)| Selection {
            dimension: dimension.to_owned(),
            target: from,
            front: look.dot(tangent) < 0.0,
            curve: Some(CurvePoint { end: to, segment }),
        })
}
