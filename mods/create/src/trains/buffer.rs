use std::{
    collections::{BTreeSet, HashSet},
    sync::{LazyLock, OnceLock, RwLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World},
    saved_data::{Key, SavedData},
};

use serde::{Deserialize, Serialize};

use super::{
    graph::{TrackEdge, TrackGraph},
    math::Vec3,
    runtime,
    save::RailwayData,
    targeting::{Selection, coords, locate, state_at},
};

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

static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Buffer {
    position: [i32; 3],
    target: Selection,
    axis: [i8; 3],
}

#[derive(Default, Deserialize, Serialize)]
struct Buffers {
    #[serde(rename = "Buffers")]
    buffers: Vec<Buffer>,
}

pub(super) fn register(
    saved: SavedData,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let key = saved.register(registry, "create_train_buffers")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)
}

fn read(world: World<'_>) -> Option<Buffers> {
    let &(saved, key) = SAVE.get()?;
    match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Buffers::default()),
    }
}

fn buffer_state(content: Content, state: u32) -> Option<String> {
    let selector = content.describe_state(state)?;
    let block = selector.split('[').next()?;
    BLOCKS.read().ok()?.contains(block).then_some(selector)
}

fn bound(
    world: World<'_>,
    content: Content,
    position: Pos,
    dimension: &str,
    selector: &str,
) -> Option<Buffer> {
    let above = selector
        .strip_suffix(']')
        .and_then(|text| text.split_once('['))
        .is_some_and(|(_, properties)| properties.split(',').any(|p| p == "upside_down=true"));
    let track = Pos {
        y: position.y.checked_add(if above { 1 } else { -1 })?,
        ..position
    };
    let (shape, _) = runtime::track_state(content, state_at(world, track)?)?;
    let [axis] = shape.axes() else { return None };
    if axis.y != 0.0 {
        return None;
    }
    Some(Buffer {
        position: coords(position),
        target: Selection {
            dimension: dimension.to_owned(),
            target: coords(track),
            front: false,
            curve: None,
        },
        axis: [axis.x as i8, axis.y as i8, axis.z as i8],
    })
}

pub(super) fn observe(world: World<'_>, content: Content, events: &[ContentEvent]) {
    let positions: BTreeSet<_> = events
        .iter()
        .filter(|event| {
            matches!(
                event.reason,
                content::LOADED
                    | content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
                    | content::NEIGHBOR_CHANGED
            ) && (buffer_state(content, event.previous).is_some()
                || buffer_state(content, event.state).is_some())
        })
        .map(|event| coords(event.position))
        .collect();
    if positions.is_empty() {
        return;
    }
    let (Some(dimension), Some(mut data), Some(&(saved, key))) =
        (world.dimension_id(), read(world), SAVE.get())
    else {
        return;
    };
    let mut changed = false;
    for coordinate in positions {
        let position = super::targeting::pos(coordinate);
        let Some(state) = state_at(world, position) else {
            continue;
        };
        let next = buffer_state(content, state)
            .and_then(|selector| bound(world, content, position, dimension, &selector));
        let previous = data.buffers.iter().position(|buffer| {
            buffer.position == coordinate && buffer.target.dimension == dimension
        });
        if previous.and_then(|index| data.buffers.get(index)) == next.as_ref() {
            continue;
        }
        if let Some(index) = previous {
            data.buffers.swap_remove(index);
        }
        data.buffers.extend(next);
        changed = true;
    }
    if changed && let Ok(bytes) = fastnbt::to_bytes(&data) {
        let _ = saved.write(&world, key, &bytes);
    }
}

pub(super) fn points<'a>(
    world: World<'_>,
    network: &'a RailwayData,
    graph: &'a TrackGraph,
) -> Vec<((), &'a TrackEdge, f64)> {
    let (Some(dimension), Some(data)) = (world.dimension_id(), read(world)) else {
        return Vec::new();
    };
    data.buffers
        .into_iter()
        .filter(|buffer| buffer.target.dimension == dimension)
        .flat_map(|mut buffer| {
            let [x, y, z] = buffer.axis.map(f64::from);
            let axis = Vec3 { x, y, z };
            [false, true].into_iter().filter_map(move |front| {
                buffer.target.front = front;
                let (edge, offset) = locate(network, &buffer.target, axis)?;
                std::ptr::eq(graph.edge(&edge.from, &edge.to)?, edge).then_some(((), edge, offset))
            })
        })
        .collect()
}
