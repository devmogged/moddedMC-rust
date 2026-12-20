//! Railways handcars drop instead of derailing when their wheels meet another train.

use moddedmc_api::{
    InterfaceUnavailable,
    block_output::{self, ArchiveEdit},
    content::World,
    effects::{self, WorldExplosion},
};
use std::sync::OnceLock;

use super::{carriage::Train, graph::TrackGraph, math::Vec3, save::RailwayData, station};

const VERTICAL_CLEARANCE: f64 = 3.0;
const COLLINEAR_TOLERANCE: f64 = 0.125;
static EXPLOSION: OnceLock<WorldExplosion> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = EXPLOSION.set(effects::require_world_explosion()?);
    Ok(())
}

/// Create's train collision explodes only above 0.2 blocks/tick of combined
/// speed, regardless of which train is moving or the direction of travel.
pub(super) fn explosion_power(a: f64, b: f64) -> Option<f32> {
    let combined = a.abs() + b.abs();
    (combined > f64::from(0.2_f32)).then_some((3.0 * combined).min(5.0) as f32)
}

pub(super) fn explode(world: World<'_>, point: Vec3, power: f32) {
    if let Some(explosion) = EXPLOSION.get() {
        explosion.explode_keep(world, [point.x, point.y, point.z], power);
    }
}

pub(super) fn collisions(
    world: World<'_>,
    network: &RailwayData,
    trains: &[Train],
    moved: &[i32],
    speed: impl Fn(i32) -> f64,
    mut crash: impl FnMut(&[i32], Vec3, Option<f32>),
) -> Vec<i32> {
    let mut removed = Vec::new();
    if moved.is_empty()
        || !trains
            .iter()
            .any(|train| train.portable_definition().is_some())
    {
        return removed;
    }
    for moving in trains.iter().filter(|train| moved.contains(&train.id)) {
        if removed.contains(&moving.id) {
            continue;
        }
        let Some(graph) = moving.graph(network) else {
            continue;
        };
        let moving_spans = spans(moving, graph);
        let Some((other, point)) = trains.iter().find_map(|other| {
            if other.id == moving.id
                || removed.contains(&other.id)
                || (moving.portable_definition().is_none() && other.portable_definition().is_none())
                || !other
                    .graph(network)
                    .is_some_and(|other| std::ptr::eq(graph, other))
            {
                return None;
            }
            let other_spans = spans(other, graph);
            moving_spans
                .iter()
                .find_map(|&moving| {
                    other_spans
                        .iter()
                        .find_map(|&stationary| intersect(moving, stationary))
                })
                .map(|point| (other, point))
        }) else {
            continue;
        };
        if let Some(carts) = drop_handcars(world, moving, other, point) {
            // The archive transaction queues drops for the next server tick.
            // Run the crash now, before those items appear in the explosion.
            crash(
                &carts,
                point,
                explosion_power(speed(moving.id), speed(other.id)),
            );
            removed.extend(carts);
        }
    }
    removed
}

/// Unlike handcars, both ordinary trains retain their blocks and paid
/// inventories. Report each pair once before either graph is detached.
pub(super) fn ordinary_collisions(
    world: World<'_>,
    network: &RailwayData,
    trains: &[Train],
    moved: &[i32],
) -> Vec<([i32; 2], Vec3)> {
    let mut collisions = Vec::new();
    let mut hit = std::collections::HashSet::new();
    for moving in trains.iter().filter(|train| moved.contains(&train.id)) {
        if hit.contains(&moving.id) || moving.portable_definition().is_some() {
            continue;
        }
        let Some(graph) = moving.graph(network) else {
            continue;
        };
        let active = spans(moving, graph);
        let counterpart = trains.iter().find_map(|other| {
            if other.id == moving.id
                || hit.contains(&other.id)
                || other.station.dimension != moving.station.dimension
                || other.portable_definition().is_some()
            {
                return None;
            }
            // The released ordinary collision walk compares trains on the
            // same graph. In particular, unrelated crossings never share
            // derailment authority just because their flat spans intersect.
            let other_graph = other.graph(network)?;
            if !std::ptr::eq(graph, other_graph) {
                return None;
            }
            let other_spans = spans(other, other_graph);
            let point = active.iter().find_map(|&a| {
                other_spans.iter().find_map(|&b| {
                    let point = intersect(a, b)?;
                    // Use a physical contact in the resident world, not an
                    // overlap against a virtual/unloaded carriage.
                    super::targeting::state_at(
                        world,
                        super::targeting::pos(
                            [point.x, point.y, point.z].map(|p| p.floor() as i32),
                        ),
                    )?;
                    Some(point)
                })
            })?;
            Some((other.id, point))
        });
        if let Some((id, point)) = counterpart {
            hit.extend([moving.id, id]);
            collisions.push(([moving.id, id], point));
        }
    }
    collisions
}

pub(super) fn spans(train: &Train, graph: &TrackGraph) -> Vec<[Vec3; 2]> {
    let mut span = Vec::new();
    let mut previous = None;
    for carriage in &train.carriages {
        let Some(segment) = (|| {
            Some([
                carriage.wheels.first()?[0].location(graph)?,
                carriage.wheels.last()?[1].location(graph)?,
            ])
        })() else {
            previous = None;
            continue;
        };
        if let Some(trailing) = previous {
            span.push([trailing, segment[0]]);
        }
        span.push(segment);
        previous = Some(segment[1]);
    }
    span
}

pub(super) fn intersect([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> Option<Vec3> {
    if (a.y - c.y).abs() > VERTICAL_CLEARANCE && (b.y - d.y).abs() > VERTICAL_CLEARANCE {
        return None;
    }
    let r = b.minus(a);
    let s = d.minus(c);
    let q = c.minus(a);
    let determinant = r.cross(s).y;
    let (t, u) = if determinant.abs() > 1.0e-8 {
        (q.cross(s).y / determinant, q.cross(r).y / determinant)
    } else {
        // When the X/Z lines are parallel, Train.findCollidingTrain calls
        // VecHelper.intersectSphere with the full wheel vector, not its shadow
        // on the rail bed. A grade joining two levels makes them one graph,
        // but does not make the parked bogey on the bridge touch the one below.
        let cross = q.cross(s);
        let other_length_sq = s.dot(s);
        let horizontal = Vec3 { y: 0.0, ..r };
        let length = horizontal.dot(horizontal);
        if length <= 1.0e-8
            || other_length_sq <= 1.0e-8
            || cross.dot(cross) > COLLINEAR_TOLERANCE.powi(2) * other_length_sq
        {
            return None;
        }
        let first = q.dot(horizontal) / length;
        let last = d.minus(a).dot(horizontal) / length;
        if first.max(last) < 0.0 || first.min(last) > 1.0 {
            return None;
        }
        (first.min(last).max(0.0), 0.0)
    };
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| a.plus(r.scale(t)))
}

fn drop_handcars(world: World<'_>, a: &Train, b: &Train, position: Vec3) -> Option<Vec<i32>> {
    let mut removed = Vec::new();
    let mut stacks = Vec::new();
    for train in [a, b] {
        if let Some(portable) = train.portable_definition() {
            removed.push(train.id);
            stacks.push(
                fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": &portable.item,
                    "count": 1i32,
                    "components": {},
                }))
                .ok()?,
            );
        }
    }
    let mut data = station::read(world)?;
    if !removed
        .iter()
        .all(|id| data.trains.iter().any(|train| train.id == *id))
    {
        return None;
    }
    let (saved, key) = station::schedule_save()?;
    let before = saved.read(&world, key)?;
    data.trains.retain(|train| !removed.contains(&train.id));
    let after = fastnbt::to_bytes(&data).ok()?;
    let archive = ArchiveEdit {
        key,
        expected: Some(&before),
        replacement: &after,
    };
    let stacks = stacks.iter().map(Vec::as_slice).collect::<Vec<_>>();
    if saved.commit(&world, key, &before) != Some(true) {
        return None;
    }
    block_output::require_archive_drops()
        .ok()?
        .spawn(
            world,
            [position.x, position.y, position.z],
            &stacks,
            archive,
            None,
        )
        .then_some(removed)
}

#[cfg(test)]
mod tests {
    use super::{Vec3, intersect};

    fn span(y: f64, z: f64, rise: f64, start: f64) -> [Vec3; 2] {
        [
            Vec3 { x: start, y, z },
            Vec3 {
                x: start + 2.0,
                y: y + rise,
                z,
            },
        ]
    }

    #[test]
    fn parallel_wheels_need_actual_three_dimensional_contact() {
        let lower = span(0.0, 0.0, 0.0, 0.0);
        assert!(intersect(lower, span(3.0, 0.0, 0.0, 1.0)).is_none());
        assert!(intersect(lower, span(0.1, 0.1, 0.0, 1.0)).is_none());
        assert!(intersect(lower, span(0.0, 0.125, 0.0, 1.0)).is_some());
        assert!(intersect(lower, span(0.0, 0.0, 0.0, 3.0)).is_none());
        // Same climbing centerline, not merely equal endpoint heights.
        let slope = span(0.0, 0.0, 2.0, 0.0);
        assert!(intersect(slope, span(1.0, 0.0, 2.0, 1.0)).is_some());
        assert!(intersect(slope, span(1.25, 0.0, 2.0, 1.0)).is_none());
    }
}
