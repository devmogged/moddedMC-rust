//! Railways handcars drop instead of derailing when their wheels meet another train.

use moddedmc_api::{
    block_output::{self, ArchiveEdit},
    content::World,
};

use super::{carriage::Train, graph::TrackGraph, math::Vec3, save::RailwayData, station};

const VERTICAL_CLEARANCE: f64 = 3.0;
const COLLINEAR_TOLERANCE: f64 = 0.125;

pub(super) fn collisions(
    world: World<'_>,
    network: &RailwayData,
    trains: &[Train],
    moved: &[i32],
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
            removed.extend(carts);
        }
    }
    removed
}

fn spans(train: &Train, graph: &TrackGraph) -> Vec<[Vec3; 2]> {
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

fn intersect([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> Option<Vec3> {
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
        let horizontal = Vec3 { y: 0.0, ..r };
        let length = horizontal.dot(horizontal);
        if length <= 1.0e-8 || q.cross(horizontal).y.abs() > COLLINEAR_TOLERANCE * length.sqrt() {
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
