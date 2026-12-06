use std::{
    collections::HashSet,
    sync::{LazyLock, RwLock},
};

use moddedmc_api::{
    Pos,
    content::{Content, World},
};

use super::{graph::TrackEdge, math::Vec3, runtime, targeting::state_at};

static BLOCKS: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(|| RwLock::new(HashSet::new()));

pub(super) fn add(id: &str) -> bool {
    BLOCKS
        .write()
        .is_ok_and(|mut blocks| blocks.insert(id.into()))
}

/// Return the absolute edge offset of the first buffer crossed by the leading wheel.
pub(super) fn limit(
    world: World<'_>,
    content: Content,
    edge: &TrackEdge,
    from: f64,
    to: f64,
) -> Option<f64> {
    if edge.turn.is_some() || edge.length() <= 0.0 || from == to {
        return None;
    }
    let blocks = BLOCKS.read().ok()?;
    if blocks.is_empty() {
        return None;
    }
    let start = edge.from.world();
    let axis = edge.direction(true);
    if axis.y.abs() > 1.0e-6 {
        return None;
    }
    let direction = (to - from).signum();
    let steps = ((to - from).abs() * 2.0).ceil() as usize;
    (0..=steps)
        .filter_map(|index| {
            let offset = from + direction * (index as f64 * 0.5).min((to - from).abs());
            let point = start.plus(axis.scale(offset));
            let rail = Pos {
                x: point.x.floor() as i32,
                y: point.y.round() as i32,
                z: point.z.floor() as i32,
            };
            let center = Vec3 {
                x: f64::from(rail.x) + 0.5,
                y: f64::from(rail.y),
                z: f64::from(rail.z) + 0.5,
            };
            let stop = center.minus(start).dot(axis);
            if center.distance(edge.position(stop / edge.length())) > 1.0e-5
                || (stop - from) * direction <= 1.0e-6
                || (stop - to) * direction > 1.0e-6
                || runtime::track_state(content, state_at(world, rail)?).is_none()
            {
                return None;
            }
            [-1, 1]
                .into_iter()
                .any(|height| {
                    state_at(world, crate::offset(rail, [0, height, 0]))
                        .and_then(|state| content.describe_state(state))
                        .and_then(|state| Some(blocks.contains(state.split('[').next()?)))
                        .unwrap_or(false)
                })
                .then_some(stop)
        })
        .min_by(|a, b| ((a - from) * direction).total_cmp(&((b - from) * direction)))
}
