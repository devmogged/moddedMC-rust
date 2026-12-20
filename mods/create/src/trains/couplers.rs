use std::{
    collections::{BTreeSet, HashMap},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::{self, ArchiveEdit},
    content::{self, Content, ContentEvent, World},
    interaction::{UseOnBlock, UseResult},
    saved_data::{Key, SavedData},
    services::{self, create_tracks::CouplerStatus, create_value_settings as settings},
};
use serde::{Deserialize, Serialize};

use super::{
    carriage::Train,
    graph::{TrackEdge, TrackGraph},
    math::Vec3,
    railway, runtime,
    save::RailwayData,
    station::{self, Stations},
    targeting::{self, Selection, TargetUse, coords, pos, state_at},
};

const MIN_SPACING: i32 = 3;
const MAX_SPACING: i32 = 15;
const DEFAULT_SPACING: i32 = 5;
const WHEEL_ALIGNMENT: f64 = 0.8;

static SPEC: OnceLock<(String, bool)> = OnceLock::new();
static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();

pub(super) fn declare(id: &str, strict: bool) -> bool {
    if SPEC.get().is_some()
        || crate::value_settings::add_provider(
            id,
            "ScrollValue",
            "Edge spacing",
            true,
            read_spacing,
            write_spacing,
        )
        .is_err()
    {
        return false;
    }
    SPEC.set((id.to_owned(), strict)).is_ok()
}

pub(super) fn register(
    saved: SavedData,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let key = saved.register(registry, "create_track_couplers")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Deserialize, Serialize)]
struct Coupler {
    position: [i32; 3],
    target: Selection,
    spacing: i32,
}

#[derive(Default, Deserialize, Serialize)]
struct Couplers {
    #[serde(rename = "Couplers")]
    entries: Vec<Coupler>,
}

fn read(world: World<'_>) -> Option<Couplers> {
    let &(saved, key) = SAVE.get()?;
    match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Couplers::default()),
    }
}

fn write(world: World<'_>, data: &Couplers) -> bool {
    let (Some(&(saved, key)), Ok(bytes)) = (SAVE.get(), fastnbt::to_bytes(data)) else {
        return false;
    };
    saved.write(&world, key, &bytes)
}

fn find(world: World<'_>, data: &Couplers, position: Pos) -> Option<usize> {
    let dimension = world.dimension_id()?;
    data.entries
        .iter()
        .position(|entry| entry.position == coords(position) && entry.target.dimension == dimension)
}

pub(super) fn claimed(world: World<'_>, target: &Selection) -> bool {
    target.curve.is_none()
        && SPEC.get().is_some()
        && read(world).is_none_or(|data| {
            data.entries.iter().any(|entry| {
                entry.target.dimension == target.dimension && entry.target.target == target.target
            })
        })
}

fn available(world: World<'_>, content: Content, target: &Selection) -> bool {
    target.curve.is_none()
        && !claimed(world, target)
        && !super::station::claimed(world, target)
        && !super::observer::claimed(world, content, target)
        && !super::switches::claimed(world, target)
}

pub(super) fn use_item(context: &mut UseOnBlock<'_>, content: Content) -> Option<UseResult> {
    let (id, _) = SPEC.get().filter(|(id, _)| id == context.item)?;
    let world = context.world;
    Some(
        match targeting::use_target(context, content, |world, target| {
            available(world, content, target)
        }) {
            TargetUse::Handled(result) => result,
            TargetUse::Place(target, clicked) => crate::with_world(world, |_| {
                if !available(world, content, &target) {
                    return UseResult::Fail;
                }
                let (Some(mut data), Some(placement)) = (
                    read(world),
                    targeting::placement(context, content, &target, clicked),
                ) else {
                    return UseResult::Fail;
                };
                let Some(state) = content.state(&format!("{id}[mode=both,powered=false]")) else {
                    return UseResult::Fail;
                };
                if let Some(index) = find(world, &data, placement.0) {
                    data.entries.swap_remove(index);
                }
                data.entries.push(Coupler {
                    position: coords(placement.0),
                    target: target.clone(),
                    spacing: DEFAULT_SPACING,
                });
                targeting::place_block(context, &target, placement, state, || write(world, &data))
            }),
        },
    )
}

struct TrackPoint<'a> {
    edge: &'a TrackEdge,
    position: Vec3,
}

fn points<'a>(
    world: World<'_>,
    content: Content,
    network: &'a RailwayData,
    coupler: &Coupler,
) -> Option<(&'a TrackGraph, [TrackPoint<'a>; 2])> {
    let first = pos(coupler.target.target);
    let (shape, _) = runtime::track_state(content, state_at(world, first)?)?;
    let [axis] = shape.axes() else { return None };
    let direction = if coupler.target.front { 1.0 } else { -1.0 };
    let delta = axis.scale(f64::from(coupler.spacing) * direction);
    let second = Pos {
        x: first.x.checked_add(delta.x.floor() as i32)?,
        y: first.y.checked_add(delta.y.floor() as i32)?,
        z: first.z.checked_add(delta.z.floor() as i32)?,
    };
    if runtime::track_state(content, state_at(world, second)?)?.0 != shape {
        return None;
    }
    let mut secondary = coupler.target.clone();
    secondary.target = coords(second);
    secondary.front = !secondary.front;
    let (first_edge, offset) = targeting::locate(network, &coupler.target, *axis)?;
    let (second_edge, secondary_offset) = targeting::locate(network, &secondary, *axis)?;
    let graph = &network
        .graphs
        .iter()
        .find(|saved| {
            saved
                .graph
                .edge(&first_edge.from, &first_edge.to)
                .is_some_and(|edge| std::ptr::eq(edge, first_edge))
                && saved
                    .graph
                    .edge(&second_edge.from, &second_edge.to)
                    .is_some_and(|edge| std::ptr::eq(edge, second_edge))
        })?
        .graph;
    if SPEC.get()?.1 && !share_node(first_edge, second_edge) {
        return None;
    }
    Some((
        graph,
        [
            TrackPoint {
                edge: first_edge,
                position: first_edge.position(offset / first_edge.length()),
            },
            TrackPoint {
                edge: second_edge,
                position: second_edge.position(secondary_offset / second_edge.length()),
            },
        ],
    ))
}

fn share_node(first: &TrackEdge, second: &TrackEdge) -> bool {
    first.from == second.from
        || first.from == second.to
        || first.to == second.from
        || first.to == second.to
}

#[derive(Clone, Copy)]
struct Alignment {
    train: usize,
    carriage: usize,
    leading: bool,
}

fn aligned(data: &Stations, graph: &TrackGraph, point: &TrackPoint<'_>) -> Vec<Alignment> {
    let mut result = Vec::new();
    for (train_index, train) in data.trains.iter().enumerate() {
        if train.portable_definition().is_some()
            || !train
                .end_wheel(true)
                .is_some_and(|wheel| wheel.valid_on(graph))
        {
            continue;
        }
        for (carriage_index, carriage) in train.carriages.iter().enumerate() {
            for (leading, wheels) in [
                (true, carriage.wheels.first()),
                (false, carriage.wheels.last()),
            ] {
                let Some([a, b]) = wheels else { continue };
                let (Some(a_pos), Some(b_pos)) = (a.location(graph), b.location(graph)) else {
                    continue;
                };
                if [a, b].iter().any(|wheel| {
                    wheel
                        .edge(graph)
                        .is_some_and(|edge| share_node(edge, point.edge))
                }) && a_pos.plus(b_pos).scale(0.5).distance(point.position) < WHEEL_ALIGNMENT
                {
                    result.push(Alignment {
                        train: train_index,
                        carriage: carriage_index,
                        leading,
                    });
                }
            }
        }
    }
    result
}

#[derive(Clone, Copy)]
enum Operation {
    Split { train: usize, split: usize },
    Join { front: usize, rear: usize },
}

fn operation(
    data: &Stations,
    graph: &TrackGraph,
    leading: Alignment,
    trailing: Alignment,
) -> Option<Operation> {
    if leading.train == trailing.train {
        return (trailing.carriage + 1 == leading.carriage).then_some(Operation::Split {
            train: leading.train,
            split: leading.carriage,
        });
    }
    let front = &data.trains[trailing.train];
    let rear = &data.trains[leading.train];
    if leading.carriage != 0 || trailing.carriage + 1 != front.carriages.len() {
        return None;
    }
    let a = front.carriages.last()?;
    let b = rear.carriages.first()?;
    let outer = a.wheels.first()?[0]
        .location(graph)?
        .distance(b.wheels.last()?[1].location(graph)?);
    let inner = a.wheels.last()?[1]
        .location(graph)?
        .distance(b.wheels.first()?[0].location(graph)?);
    (outer >= inner).then_some(Operation::Join {
        front: trailing.train,
        rear: leading.train,
    })
}

struct OperationInfo {
    output: u8,
    operation: Option<Operation>,
    trains: [Option<usize>; 2],
    mode_blocked: bool,
}

fn operation_info(
    data: &Stations,
    graph: &TrackGraph,
    points: &[TrackPoint<'_>; 2],
    mode: &str,
) -> OperationInfo {
    let [first, second] = points.each_ref().map(|point| aligned(data, graph, point));
    let mut info = OperationInfo {
        output: u8::from(!first.is_empty()) | (u8::from(!second.is_empty()) << 1),
        operation: None,
        trains: [first.first(), second.first()].map(|entry| entry.map(|entry| entry.train)),
        mode_blocked: false,
    };
    let mut found = None;
    for (leading, trailing) in [(&first, &second), (&second, &first)] {
        for &lead in leading.iter().filter(|alignment| alignment.leading) {
            for &tail in trailing.iter().filter(|alignment| !alignment.leading) {
                if let Some(op) = operation(data, graph, lead, tail) {
                    if found.is_some() {
                        return info;
                    }
                    found = Some(op);
                }
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (operation_bits, allowed) = match found {
        Some(Operation::Split { .. }) => (4, mode == "both" || mode == "decoupling"),
        Some(Operation::Join { .. }) => (8, mode == "both" || mode == "coupling"),
        None => (0, false),
    };
    if allowed {
        info.output |= operation_bits;
        info.operation = found;
    }
    info.mode_blocked = found.is_some() && !allowed;
    info
}

fn state_of(content: Content, state: u32) -> Option<(String, bool)> {
    let selector = content.describe_state(state)?;
    let (id, props) = selector.strip_suffix(']')?.split_once('[')?;
    if id != SPEC.get()?.0 {
        return None;
    }
    let mode = props
        .split(',')
        .find_map(|part| part.strip_prefix("mode="))?;
    Some((
        mode.to_owned(),
        props.split(',').any(|part| part == "powered=true"),
    ))
}

pub(super) fn output(world: World<'_>, content: Content, position: Pos) -> Option<u8> {
    inspect(world, content, position, |_, _| {}).map(|status| status.output)
}

pub(super) fn inspect(
    world: World<'_>,
    content: Content,
    position: Pos,
    mut train_at: impl FnMut(u64, &str),
) -> Option<CouplerStatus> {
    let couplers = read(world)?;
    let entry = &couplers.entries[find(world, &couplers, position)?];
    let (mode, _) = state_of(content, state_at(world, position)?)?;
    let network = railway::read(&world).ok()?;
    let (graph, points) = points(world, content, &network, entry)?;
    let stations = station::read(world)?;
    let info = operation_info(&stations, graph, &points, &mode);
    for (index, train) in info.trains.into_iter().enumerate() {
        if let Some(train) = train {
            train_at(
                index as u64,
                &super::train_names::display_name(&stations.trains[train].name),
            );
        }
    }
    Some(CouplerStatus {
        output: info.output,
        valid_targets: true,
        mode_blocked: info.mode_blocked,
    })
}

pub(super) fn poll(
    world: World<'_>,
    content: Content,
    outputs: &mut HashMap<[i32; 3], u8>,
) -> Vec<Pos> {
    let mut changed = Vec::new();
    if SPEC.get().is_none() {
        return changed;
    }
    let (Some(dimension), Some(couplers)) = (world.dimension_id(), read(world)) else {
        return changed;
    };
    if couplers.entries.is_empty() {
        outputs.clear();
        return changed;
    }
    let (Ok(network), Some(stations)) = (railway::read(&world), station::read(world)) else {
        return changed;
    };
    let mut next = HashMap::new();
    for entry in couplers
        .entries
        .iter()
        .filter(|entry| entry.target.dimension == dimension)
    {
        let position = pos(entry.position);
        let Some((mode, _)) = state_at(world, position).and_then(|state| state_of(content, state))
        else {
            continue;
        };
        let strength = points(world, content, &network, entry).map_or(0, |(graph, points)| {
            operation_info(&stations, graph, &points, &mode).output
        });
        if outputs.get(&entry.position).copied().unwrap_or(0) != strength {
            changed.push(position);
        }
        next.insert(entry.position, strength);
    }
    *outputs = next;
    changed
}

fn wrench_reading(world: World<'_>, ctx: &settings::Context) -> Option<settings::Reading> {
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
        return None;
    }
    if ctx.purpose == settings::EDIT {
        let center = match ctx.face {
            0 => [0.5, 0.0, 0.5],
            1 => [0.5, 1.0, 0.5],
            2 => [0.5, 0.5, 0.0],
            3 => [0.5, 0.5, 1.0],
            4 => [0.0, 0.5, 0.5],
            5 => [1.0, 0.5, 0.5],
            _ => return None,
        };
        const HIT_RADIUS: f32 = 0.25;
        if center
            .into_iter()
            .zip(ctx.hit)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>()
            >= HIT_RADIUS.powi(2)
        {
            return None;
        }
    }
    let data = read(world)?;
    let value = data.entries[find(world, &data, ctx.position)?].spacing;
    Some(settings::Reading {
        row: 0,
        value,
        min: MIN_SPACING,
        max: MAX_SPACING,
        step: 1,
        rows: 1,
    })
}

unsafe extern "C" fn read_spacing(
    ctx: *const settings::Context,
    out: *mut settings::Reading,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: both pointers are borrowed by the settings provider.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the settings context owns the world borrow for this call.
        let Some(value) = (unsafe {
            services::with_borrowed_world(ctx.world, |world| wrench_reading(world, ctx))
        })
        .flatten() else {
            return false;
        };
        *out = value;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn write_spacing(
    ctx: *const settings::Context,
    expected: *const settings::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: both pointers are borrowed by the settings provider.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if row != 0 || !(MIN_SPACING..=MAX_SPACING).contains(&value) {
            return false;
        }
        // SAFETY: the settings context owns the world borrow for this call.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                crate::with_world(world, |_| {
                    if wrench_reading(world, ctx) != Some(*expected) {
                        return false;
                    }
                    let Some(mut data) = read(world) else {
                        return false;
                    };
                    let Some(index) = find(world, &data, ctx.position) else {
                        return false;
                    };
                    data.entries[index].spacing = value;
                    write(world, &data) && world.update_comparator_output(ctx.position)
                })
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

enum DriverUpdate {
    Split { front: i32, back: i32, split: usize },
    Join { front: i32, back: i32, split: usize },
}

fn apply(
    world: World<'_>,
    position: Pos,
    mut data: Stations,
    operation: Operation,
) -> Option<DriverUpdate> {
    let is_loaded = |train: &Train| {
        !train.derailed
            && train
                .carriages
                .iter()
                .all(|carriage| state_at(world, carriage.transform().0.anchor).is_some())
    };
    let mut displaced = None;
    let update = match operation {
        Operation::Split { train, split } => {
            let front = &mut data.trains[train];
            if !is_loaded(front) {
                return None;
            }
            let front_id = front.id;
            // The runtime transfers the real cab with its owning carriage. Never
            // restore a second copy of that cab's momentum on the other half.
            front.manual_speed = 0.0;
            let carriages = front.carriages.split_off(split);
            let rear_wheels: usize = carriages.iter().map(|c| c.wheels.len() * 2).sum();
            let mut rear_gaps = Vec::new();
            if super::relocation::valid_gaps(&front.wheel_gaps, front.wheel_count() + rear_wheels) {
                let front_gaps = front.wheel_gaps.split_off(rear_wheels);
                rear_gaps = std::mem::replace(&mut front.wheel_gaps, front_gaps);
                rear_gaps.pop();
            } else {
                front.wheel_gaps.clear();
            }
            if let Some(schedule) = &mut front.schedule {
                schedule.clear_reservations();
            }
            let schedule = super::schedule::Schedule::transfer_to_rear(&mut front.schedule, split);
            let operator = if schedule.is_some() {
                front.operator.take()
            } else {
                None
            };
            let name = super::train_names::display_name(&front.name);
            let name = if name.starts_with("Split off from: ") {
                name
            } else {
                format!("Split off from: {name}")
            };
            let rear = Train {
                station: front.station.clone(),
                id: 0,
                owner: front.owner,
                operator,
                name: serde_json::json!({"text": name}).to_string(),
                driver_status: Default::default(),
                stopped_at: None,
                derailed: false,
                fuel_ticks: 0,
                manual_speed: 0.0,
                throttle: 1.0,
                carriages,
                wheel_gaps: rear_gaps,
                schedule,
            };
            data.append_train(rear)?;
            DriverUpdate::Split {
                front: front_id,
                back: data.trains.last()?.id,
                split,
            }
        }
        Operation::Join { front, rear } => {
            if !is_loaded(&data.trains[front]) || !is_loaded(&data.trains[rear]) {
                return None;
            }
            let front_id = data.trains[front].id;
            let mut rear = data.trains.remove(rear);
            let front = data.trains.iter_mut().find(|train| train.id == front_id)?;
            let split = front.carriages.len();
            for schedule in [&mut front.schedule, &mut rear.schedule]
                .into_iter()
                .flatten()
            {
                schedule.clear_reservations();
            }
            let network = super::railway::read(&world).ok()?;
            front.remember_wheel_gaps(&network);
            rear.remember_wheel_gaps(&network);
            let gap = front.graph(&network).and_then(|graph| {
                super::relocation::gap(graph, rear.end_wheel(true)?, front.end_wheel(false)?)
            });
            if let Some(gap) = gap
                && super::relocation::valid_gaps(&front.wheel_gaps, front.wheel_count())
                && super::relocation::valid_gaps(&rear.wheel_gaps, rear.wheel_count())
            {
                rear.wheel_gaps.push(gap);
                rear.wheel_gaps.append(&mut front.wheel_gaps);
                front.wheel_gaps = std::mem::take(&mut rear.wheel_gaps);
            } else {
                front.wheel_gaps.clear();
            }
            front.carriages.append(&mut rear.carriages);
            if let Some(mut schedule) = rear.schedule.take() {
                if front
                    .schedule
                    .as_ref()
                    .is_none_or(|schedule| !schedule.active())
                {
                    front.operator = rear.operator;
                    schedule.prepend_carriages(split)?;
                    if let Some(old) = front.schedule.replace(schedule) {
                        displaced = Some(old.item_stack()?);
                    }
                } else {
                    displaced = Some(schedule.item_stack()?);
                }
            }
            DriverUpdate::Join {
                front: front.id,
                back: rear.id,
                split,
            }
        }
    };
    if let Some(stack) = displaced {
        let (saved, key) = station::schedule_save()?;
        let before = saved.read(&world, key)?;
        let after = fastnbt::to_bytes(&data).ok()?;
        let archive = ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &after,
        };
        let here = coords(position).map(|coord| f64::from(coord) + 0.5);
        if saved.commit(&world, key, &before) != Some(true)
            || !block_output::require_archive_drops().ok()?.spawn(
                world,
                [here[0], here[1] + 1.0, here[2]],
                &[&stack],
                archive,
                None,
            )
        {
            return None;
        }
    } else if !station::write(world, &data) {
        return None;
    }
    Some(update)
}

pub(super) fn observe(
    world: World<'_>,
    content: Content,
    events: &[ContentEvent],
    runtime: &mut super::driving::TrainRuntime,
) {
    let Some((id, _)) = SPEC.get() else { return };
    let positions: BTreeSet<_> = events
        .iter()
        .filter(|event| {
            matches!(
                event.reason,
                content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
                    | content::NEIGHBOR_CHANGED
                    | content::LOADED
            ) && (state_of(content, event.state).is_some()
                || state_of(content, event.previous).is_some())
        })
        .map(|event| coords(event.position))
        .collect();
    if positions.is_empty() {
        return;
    }
    let Some(mut data) = read(world) else { return };
    let mut removed = false;
    for coordinate in positions {
        let position = pos(coordinate);
        let (Some(index), Some(state)) = (find(world, &data, position), state_at(world, position))
        else {
            continue;
        };
        let Some((mode, powered)) = state_of(content, state) else {
            data.entries.swap_remove(index);
            removed = true;
            continue;
        };
        let now = world.has_neighbor_signal(position);
        if now == powered {
            continue;
        }
        let Some(next) = content.state(&format!("{id}[mode={mode},powered={now}]")) else {
            continue;
        };
        if !world.compare_state(position, state, next) {
            continue;
        }
        if now {
            let update = (|| {
                let network = railway::read(&world).ok()?;
                let (graph, points) = points(world, content, &network, &data.entries[index])?;
                let stations = station::read(world)?;
                let operation = operation_info(&stations, graph, &points, &mode).operation?;
                apply(world, position, stations, operation)
            })();
            if let Some(update) = update {
                match update {
                    DriverUpdate::Split { front, back, split } => {
                        runtime.coupler_split(world, front, back, split)
                    }
                    DriverUpdate::Join { front, back, split } => {
                        runtime.coupler_join(world, front, back, split)
                    }
                }
            }
        }
        world.update_comparator_output(position);
    }
    if removed {
        write(world, &data);
    }
}
