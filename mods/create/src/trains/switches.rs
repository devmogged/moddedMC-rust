use std::{
    collections::{BTreeSet, HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        LazyLock, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World},
    interaction::{UseOnBlock, UseResult},
    saved_data::{Key, SavedData},
    services::{self, create_tracks::SwitchAction, create_value_settings as settings},
};
use serde::{Deserialize, Serialize};

use super::{
    carriage::Train,
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    math::Vec3,
    railway, runtime,
    save::RailwayData,
    sections::Cut,
    targeting::{self, Selection, TargetUse, coords, pos, state_at},
};

const FACINGS: [&str; 4] = ["south", "west", "north", "east"];
const DOWN: u8 = 0;
const UP: u8 = 1;
const NORTH: u8 = 2;
const SOUTH: u8 = 3;
const WEST: u8 = 4;
const EAST: u8 = 5;

static BLOCKS: LazyLock<RwLock<HashMap<String, (u16, bool)>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();
static SIGNAL_REVISION: AtomicU64 = AtomicU64::new(0);

pub(super) fn signal_topology_changed() {
    SIGNAL_REVISION.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn view_revision() -> u64 {
    railway::revision().wrapping_add(SIGNAL_REVISION.load(Ordering::Relaxed))
}

pub(super) fn declare(id: &str, range: u16) -> bool {
    let Ok(mut blocks) = BLOCKS.write() else {
        return false;
    };
    if !(16..=128).contains(&range) {
        return false;
    }
    let Entry::Vacant(entry) = blocks.entry(id.to_owned()) else {
        return false;
    };
    entry.insert((range, false));
    true
}

pub(super) fn enable_automatic(id: &str) -> bool {
    let Ok(mut blocks) = BLOCKS.write() else {
        return false;
    };
    let Some((_, automatic)) = blocks.get_mut(id) else {
        return false;
    };
    if *automatic
        || crate::value_settings::add_provider(
            id,
            "ScrollValue",
            "Switch mode (0 Manual, 1 Auto)",
            true,
            read_mode,
            write_mode,
        )
        .is_err()
    {
        return false;
    }
    *automatic = true;
    true
}

pub(super) fn register(
    saved: SavedData,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let key = saved.register(registry, "create_track_switches")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub(super) enum Exit {
    #[default]
    Normal,
    ReverseLeft,
    ReverseRight,
}

impl Exit {
    const ALL: [Self; 3] = [Self::Normal, Self::ReverseLeft, Self::ReverseRight];

    fn next(self, action: SwitchAction) -> &'static [Self] {
        use {Exit as E, SwitchAction as A};
        match (self, action) {
            (E::Normal, A::Cycle) => &[E::ReverseRight, E::ReverseLeft],
            (E::Normal, A::Right) => &[E::ReverseRight],
            (E::Normal, A::Left) => &[E::ReverseLeft],
            (E::ReverseRight, A::Cycle) => &[E::ReverseLeft, E::Normal],
            (E::ReverseRight, A::Left) => &[E::Normal, E::ReverseLeft],
            (E::ReverseLeft, A::Cycle | A::Right) => &[E::Normal, E::ReverseRight],
            _ => &[],
        }
    }
}

type Exits = [Option<TrackNodeLocation>; 3];
pub(super) type AutomaticRequest = ([i32; 3], Exit);
pub(super) type SwitchRequests = HashMap<[i32; 3], Exit>;

fn classify_exits(graph: &TrackGraph, approach: &TrackEdge, offset: f64) -> Exits {
    if (offset - (approach.length() - 0.5)).abs() > 0.5 {
        return [None, None, None];
    }
    let origin = approach.to.world();
    let forward = origin.minus(approach.from.world()).normalized();
    let side = |direction: Vec3| forward.x * direction.z - forward.z * direction.x;
    let mut exits = graph
        .connections
        .get(&approach.to)
        .into_iter()
        .flatten()
        .filter(|(node, _)| **node != approach.from && node.dimension == approach.to.dimension)
        .map(|(node, _)| (node, node.world().minus(origin)))
        .filter(|(_, direction)| forward.dot(*direction) > 0.0)
        .collect::<Vec<_>>();
    exits.sort_unstable_by(|(a, left), (b, right)| {
        side(*left).total_cmp(&side(*right)).then_with(|| a.cmp(b))
    });
    let by_exit = match exits.as_slice() {
        [(straight, _)] => [Some(*straight), None, None],
        [(first, a), (second, b)] => {
            const CUTOFF: f64 = 0.2;
            let left = side(a.normalized());
            let right = side(b.normalized());
            if left < 0.0 && right <= CUTOFF {
                [Some(*second), Some(*first), None]
            } else if left >= -CUTOFF && right > 0.0 {
                [Some(*first), None, Some(*second)]
            } else {
                [None, Some(*first), Some(*second)]
            }
        }
        [(left, _), (straight, _), (right, _)] => [Some(*straight), Some(*left), Some(*right)],
        _ => [None, None, None],
    };
    by_exit.map(|exit| exit.cloned())
}

#[derive(Deserialize, Serialize)]
struct Switch {
    block: String,
    position: [i32; 3],
    target: Selection,
    axis: [i8; 3],
    #[serde(rename = "SwitchState")]
    selected: Exit,
    #[serde(rename = "PreviousPowerState")]
    previous_power: u8,
    #[serde(default)]
    auto_mode: bool,
    #[serde(default)]
    locked: bool,
}

impl Switch {
    fn approach<'a>(&self, network: &'a RailwayData) -> Option<(&'a TrackEdge, f64)> {
        let [x, y, z] = self.axis.map(f64::from);
        targeting::locate(network, &self.target, Vec3 { x, y, z })
    }

    fn exits(&self, network: &RailwayData) -> Option<Exits> {
        let (approach, offset) = self.approach(network)?;
        let graph = network.graphs.iter().find(|saved| {
            saved
                .graph
                .edge(&approach.from, &approach.to)
                .is_some_and(|edge| std::ptr::eq(edge, approach))
        })?;
        Some(classify_exits(&graph.graph, approach, offset))
    }

    fn current(&self, exits: &Exits) -> Exit {
        if exits[self.selected as usize].is_some() {
            return self.selected;
        }
        Exit::ALL
            .into_iter()
            .find(|exit| exits[*exit as usize].is_some())
            .unwrap_or_default()
    }

    fn reconcile_exit(&mut self, exits: &Exits) -> bool {
        let selected = self.current(exits);
        if selected == self.selected {
            return false;
        }
        self.selected = selected;
        true
    }

    fn cycle(&mut self, exits: &Exits, action: SwitchAction) {
        let current = self.current(exits);
        self.selected = current
            .next(action)
            .iter()
            .copied()
            .find(|exit| exits[*exit as usize].is_some())
            .unwrap_or(current);
    }

    fn new_signal(&mut self, world: World<'_>, facing: usize, direction: u8) -> bool {
        let mask = 1 << direction;
        let powered = has_signal(world, pos(self.position), facing, direction);
        let rising = powered && self.previous_power & mask == 0;
        self.previous_power &= !mask;
        if powered {
            self.previous_power |= mask;
        }
        rising
    }
}

#[derive(Default, Deserialize, Serialize)]
struct Switches {
    #[serde(rename = "Switches")]
    entries: Vec<Switch>,
}

fn read(world: World<'_>) -> Option<Switches> {
    let &(saved, key) = SAVE.get()?;
    match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Switches::default()),
    }
}

fn write(world: World<'_>, switches: &Switches, route_changed: bool) -> bool {
    let Some(&(saved, key)) = SAVE.get() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(switches) else {
        return false;
    };
    if !saved.write(&world, key, &bytes) {
        return false;
    }
    if route_changed {
        railway::invalidate();
    }
    true
}

pub(super) fn apply(world: World<'_>, network: &mut RailwayData) {
    let (Some(dimension), Some(data)) = (world.dimension_id(), read(world)) else {
        return;
    };
    for switch in data
        .entries
        .iter()
        .filter(|switch| switch.target.dimension == dimension)
    {
        let Some((approach, offset)) = switch.approach(network) else {
            continue;
        };
        let (from, junction) = (approach.from.clone(), approach.to.clone());
        let Some(saved) = network
            .graphs
            .iter_mut()
            .find(|saved| saved.graph.edge(&from, &junction).is_some())
        else {
            continue;
        };
        let Some(approach) = saved.graph.edge(&from, &junction) else {
            continue;
        };
        let exits = classify_exits(&saved.graph, approach, offset);
        let selected = switch.current(&exits) as usize;
        for (index, exit) in exits.iter().enumerate() {
            if index != selected
                && let Some(exit) = exit
            {
                let request = (switch.auto_mode && !switch.locked)
                    .then_some((switch.position, Exit::ALL[index]));
                saved.graph.disable_switch_leg(&junction, exit, request);
            }
        }
    }
}

/// TrackSwitch.updateExits calls ensureValidState when the graph changes. Save
/// that fallback so restoring a removed branch does not silently select it again.
/// Called only after the updated railway graph has been persisted.
pub(super) fn reconcile_exits(world: World<'_>, network: &RailwayData) -> bool {
    let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
        return false;
    };
    let mut changed = Vec::new();
    for switch in data
        .entries
        .iter_mut()
        .filter(|switch| switch.target.dimension == dimension)
    {
        // As in calculateExits, an unavailable graph location is not an
        // observed exit change (for example during chunk loading).
        if let Some(exits) = switch.exits(network)
            && switch.reconcile_exit(&exits)
        {
            changed.push(pos(switch.position));
        }
    }
    if changed.is_empty() {
        return true;
    }
    if !write(world, &data, false) {
        return false;
    }
    for position in changed {
        if state_at(world, position).is_some() {
            world.update_comparator_output(position);
        }
    }
    true
}

pub(super) fn claimed(world: World<'_>, target: &Selection) -> bool {
    target.curve.is_none()
        && read(world).is_none_or(|switches| {
            switches.entries.iter().any(|switch| {
                switch.target.dimension == target.dimension && switch.target.target == target.target
            })
        })
}

fn available(world: World<'_>, content: Content, target: &Selection) -> bool {
    target.curve.is_none()
        && !claimed(world, target)
        && !super::station::claimed(world, target)
        && !super::observer::claimed(world, content, target)
        && !super::couplers::claimed(world, target)
}

pub(super) fn use_item(context: &mut UseOnBlock<'_>, content: Content) -> Option<UseResult> {
    let &(range, _) = BLOCKS.read().ok()?.get(context.item)?;
    Some(
        match targeting::use_target(context, content, |world, target| {
            available(world, content, target)
        }) {
            TargetUse::Handled(result) => result,
            TargetUse::Place(target, clicked) => crate::with_world(context.world, |_| {
                place(context, content, target, clicked, range)
            }),
        },
    )
}

fn place(
    context: &mut UseOnBlock<'_>,
    content: Content,
    target: Selection,
    clicked: u32,
    range: u16,
) -> UseResult {
    let world = context.world;
    if !available(world, content, &target) {
        return UseResult::Fail;
    }
    let (Some(mut data), Some(placement), Some(view), Some((shape, _))) = (
        read(world),
        targeting::placement_with_range(context, content, &target, clicked, i64::from(range)),
        context.player.and_then(|player| player.view()),
        state_at(world, pos(target.target)).and_then(|state| runtime::track_state(content, state)),
    ) else {
        return UseResult::Fail;
    };
    let [axis] = shape.axes() else {
        return UseResult::Fail;
    };
    let facing = ((view.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    let locked = has_signal(world, placement.0, facing, DOWN);
    let Some(state) = content.state(&format!(
        "{}[facing={},locked={locked}]",
        context.item, FACINGS[facing]
    )) else {
        return UseResult::Fail;
    };
    let position = coords(placement.0);
    data.entries.retain(|switch| {
        switch.position != position || switch.target.dimension != target.dimension
    });
    data.entries.push(Switch {
        block: context.item.to_owned(),
        position,
        target: target.clone(),
        axis: [axis.x as i8, axis.y as i8, axis.z as i8],
        selected: Exit::Normal,
        previous_power: 0,
        auto_mode: false,
        locked,
    });
    targeting::place_block(context, &target, placement, state, || {
        write(world, &data, true)
    })
}

fn has_signal(world: World<'_>, position: Pos, facing: usize, direction: u8) -> bool {
    const ROTATION: [u8; 4] = [SOUTH, WEST, NORTH, EAST];
    let direction = match direction {
        SOUTH => ROTATION[facing],
        WEST => ROTATION[(facing + 1) % 4],
        NORTH => ROTATION[(facing + 2) % 4],
        EAST => ROTATION[(facing + 3) % 4],
        _ => direction,
    };
    super::item::relative(position, direction)
        .is_some_and(|source| world.signal(source, direction) != 0)
}

fn switch_state(content: Content, state: u32) -> Option<(String, usize, bool)> {
    let selector = content.describe_state(state)?;
    let (id, properties) = selector.strip_suffix(']')?.split_once('[')?;
    if !BLOCKS.read().ok()?.contains_key(id) {
        return None;
    }
    let facing = properties
        .split(',')
        .find_map(|prop| prop.strip_prefix("facing="))?;
    Some((
        id.to_owned(),
        FACINGS.iter().position(|value| *value == facing)?,
        properties.split(',').any(|prop| prop == "locked=true"),
    ))
}

fn locate_switch<'a>(
    data: &'a mut Switches,
    world: World<'_>,
    position: Pos,
) -> Option<&'a mut Switch> {
    let dimension = world.dimension_id()?;
    data.entries
        .iter_mut()
        .find(|switch| switch.position == coords(position) && switch.target.dimension == dimension)
}

pub(super) fn cycle(
    world: World<'_>,
    content: Content,
    position: Pos,
    action: SwitchAction,
) -> Option<()> {
    let (id, _, locked) = switch_state(content, state_at(world, position)?)?;
    if locked {
        return None;
    }
    crate::with_world(world, |_| {
        let mut data = read(world)?;
        let switch = locate_switch(&mut data, world, position)?;
        if switch.block != id {
            return None;
        }
        let exits = switch.exits(&railway::read(&world).ok()?)?;
        let old = switch.selected;
        switch.cycle(&exits, action);
        if switch.selected == old || !write(world, &data, true) {
            return None;
        }
        world.update_comparator_output(position);
        Some(())
    })
}

pub(super) fn output(world: World<'_>, position: Pos) -> Option<u8> {
    let mut data = read(world)?;
    let switch = locate_switch(&mut data, world, position)?;
    Some(switch.current(&switch.exits(&railway::read(&world).ok()?)?) as u8)
}

fn overlays_overlap(approach: &TrackEdge, offset: f64, signals: &[Cut<'_>]) -> bool {
    signals.iter().any(|signal| {
        let distance = if std::ptr::eq(approach, signal.edge) {
            signal.distance
        } else if approach.from == signal.edge.to && approach.to == signal.edge.from {
            approach.length() - signal.distance
        } else {
            return false;
        };
        (distance - offset).abs() < 0.75
    })
}

/// One read of the graph and switch archive for all presentation consumers in
/// this dimension. Presentation does not mutate or own any switch state.
pub(super) fn views(world: World<'_>) -> Option<Vec<services::create_switch_views::View>> {
    let dimension = world.dimension_id()?;
    let data = read(world)?;
    let network = railway::read(&world).ok()?;
    let signals = super::signal::overlay_points(world, &network)?;
    Some(
        data.entries
            .iter()
            .filter(|switch| switch.target.dimension == dimension)
            .map(|switch| {
                let exits = switch.exits(&network);
                let selected = exits
                    .as_ref()
                    .map_or(Exit::Normal, |exits| switch.current(exits));
                let mask = exits.as_ref().map_or(0, |exits| {
                    exits.iter().enumerate().fold(0, |mask, (i, exit)| {
                        mask | if exit.is_some() { 1 << i } else { 0 }
                    })
                });
                services::create_switch_views::View {
                    position: pos(switch.position),
                    target: pos(switch.target.target),
                    axis: switch.axis.map(i32::from),
                    forward: switch.target.front,
                    selected: selected as u8,
                    exits: mask,
                    valid: exits.is_some(),
                    overlap: switch
                        .approach(&network)
                        .is_some_and(|(edge, offset)| overlays_overlap(edge, offset, &signals)),
                }
            })
            .collect(),
    )
}

fn mode_reading(world: World<'_>, ctx: &settings::Context) -> Option<settings::Reading> {
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.incarnation != ctx.incarnation || snapshot.state != ctx.state {
        return None;
    }
    let (id, facing, _) = switch_state(*crate::CONTENT.get()?, ctx.state)?;
    if !BLOCKS.read().ok()?.get(&id)?.1 {
        return None;
    }
    if ctx.purpose == settings::EDIT {
        let mut offset = [0.75_f32, 4.5 / 16.0, 0.25];
        for _ in 0..facing {
            [offset[0], offset[2]] = [offset[2], 1.0 - offset[0]];
        }
        let distance = offset
            .into_iter()
            .zip(ctx.hit)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>();
        const HIT_RADIUS: f32 = 0.5 / 3.0;
        if distance >= HIT_RADIUS.powi(2) {
            return None;
        }
    }
    let mut data = read(world)?;
    let switch = locate_switch(&mut data, world, ctx.position)?;
    if switch.block != id {
        return None;
    }
    Some(settings::Reading {
        row: 0,
        value: i32::from(switch.auto_mode),
        min: 0,
        max: 1,
        step: 1,
        rows: 1,
    })
}

unsafe extern "C" fn read_mode(ctx: *const settings::Context, out: *mut settings::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the setting service lends both pointers for this call.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the setting context borrows the world during the call.
        let Some(reading) =
            (unsafe { services::with_borrowed_world(ctx.world, |world| mode_reading(world, ctx)) })
                .flatten()
        else {
            return false;
        };
        *out = reading;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn write_mode(
    ctx: *const settings::Context,
    expected: *const settings::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the setting service lends both pointers for this call.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if row != 0 || !(0..=1).contains(&value) {
            return false;
        }
        // SAFETY: the setting context borrows the world during the call.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                crate::with_world(world, |_| {
                    if mode_reading(world, ctx) != Some(*expected) {
                        return false;
                    }
                    let Some(mut data) = read(world) else {
                        return false;
                    };
                    let Some(switch) = locate_switch(&mut data, world, ctx.position) else {
                        return false;
                    };
                    switch.auto_mode = value == 1;
                    write(world, &data, expected.value != value)
                })
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

pub(super) fn request_from_train(
    requests: &mut SwitchRequests,
    network: &RailwayData,
    train: &Train,
) {
    let Some(graph) = train
        .graph(network)
        .filter(|graph| graph.has_automatic_switches)
    else {
        return;
    };
    for wheel in train
        .carriages
        .iter()
        .flat_map(|carriage| carriage.wheels.iter().flatten())
    {
        if let Some((position, exit)) = wheel.edge(graph).and_then(|edge| edge.switch_request) {
            requests.insert(position, exit);
        }
    }
}

pub(super) fn acknowledge(world: World<'_>, requests: &mut SwitchRequests) {
    if requests.is_empty() {
        return;
    }
    let (Some(dimension), Some(mut data), Ok(network)) =
        (world.dimension_id(), read(world), railway::read(&world))
    else {
        return;
    };
    let mut changed = Vec::new();
    for switch in &mut data.entries {
        if switch.target.dimension != dimension || !switch.auto_mode || switch.locked {
            continue;
        }
        let Some(&exit) = requests.get(&switch.position) else {
            continue;
        };
        if exit != switch.selected
            && switch
                .exits(&network)
                .is_some_and(|exits| exits[exit as usize].is_some())
        {
            switch.selected = exit;
            changed.push(pos(switch.position));
        }
    }
    if changed.is_empty() || write(world, &data, true) {
        requests.clear();
        for position in changed {
            world.update_comparator_output(position);
        }
    }
}

pub(super) fn observe(world: World<'_>, content: Content, events: &[ContentEvent]) {
    let positions: BTreeSet<_> = events
        .iter()
        .filter(|event| {
            matches!(
                event.reason,
                content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
                    | content::NEIGHBOR_CHANGED
                    | content::LOADED
            ) && (switch_state(content, event.state).is_some()
                || switch_state(content, event.previous).is_some())
        })
        .map(|event| coords(event.position))
        .collect();
    if positions.is_empty() {
        return;
    }
    let (Some(dimension), Some(mut data), Ok(network)) =
        (world.dimension_id(), read(world), railway::read(&world))
    else {
        return;
    };
    let mut outputs = Vec::new();
    let mut removed = false;
    let mut power_changed = false;
    let mut lock_changed = false;
    data.entries.retain_mut(|switch| {
        if switch.target.dimension != dimension || !positions.contains(&switch.position) {
            return true;
        }
        let position = pos(switch.position);
        let Some(state) = state_at(world, position) else {
            return true;
        };
        let Some((id, facing, locked)) =
            switch_state(content, state).filter(|(id, _, _)| *id == switch.block)
        else {
            removed = true;
            outputs.push(position);
            return false;
        };
        let should_lock = has_signal(world, position, facing, DOWN);
        lock_changed |= switch.locked != should_lock;
        switch.locked = should_lock;
        if locked != should_lock
            && let Some(next) = content.state(&format!(
                "{id}[facing={},locked={should_lock}]",
                FACINGS[facing]
            ))
        {
            world.compare_state(position, state, next);
        }
        let Some(exits) = switch.exits(&network) else {
            return true;
        };
        let (old, previous_power) = (switch.selected, switch.previous_power);
        let next =
            if switch.new_signal(world, facing, EAST) || switch.new_signal(world, facing, WEST) {
                Some(Exit::Normal)
            } else if switch.new_signal(world, facing, NORTH) {
                Some(Exit::ReverseRight)
            } else if switch.new_signal(world, facing, SOUTH) {
                Some(Exit::ReverseLeft)
            } else {
                if switch.new_signal(world, facing, UP) {
                    switch.cycle(&exits, SwitchAction::Cycle);
                }
                None
            };
        if let Some(next) = next.filter(|next| exits[*next as usize].is_some()) {
            switch.selected = next;
        }
        if old != switch.selected {
            outputs.push(position);
        }
        power_changed |= switch.previous_power != previous_power;
        true
    });
    let route_changed = removed || lock_changed || !outputs.is_empty();
    if (route_changed || power_changed) && write(world, &data, route_changed) {
        for position in outputs {
            world.update_comparator_output(position);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trains::travelling_point::next_edges;

    #[test]
    fn removed_selected_exit_does_not_return_when_track_is_restored() {
        let node =
            |z| TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x: 8.5, y: 8.0, z }, 0);
        let straight = node(0.5);
        let left = node(-2.5);
        let mut switch = Switch {
            block: "railways:track_switch_andesite".into(),
            position: [2, 8, 3],
            target: Selection {
                dimension: "minecraft:overworld".into(),
                target: [1, 8, 3],
                front: false,
                curve: None,
            },
            axis: [1, 0, 0],
            selected: Exit::ReverseLeft,
            previous_power: 0,
            auto_mode: false,
            locked: false,
        };
        let both = [Some(straight.clone()), Some(left), None];
        assert!(!switch.reconcile_exit(&both));
        assert!(switch.reconcile_exit(&[Some(straight), None, None]));
        let saved = fastnbt::to_bytes(&switch).unwrap();
        let mut restored: Switch = fastnbt::from_bytes(&saved).unwrap();
        assert!(!restored.reconcile_exit(&both));
        assert_eq!(restored.current(&both), Exit::Normal);
        restored.cycle(&both, SwitchAction::Left);
        assert_eq!(restored.current(&both), Exit::ReverseLeft);
    }

    #[test]
    fn switch_classifies_exits_and_closes_inactive_legs_to_trains_only() {
        let node =
            |x, z| TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 8.0, z }, 0);
        let [origin, junction, left, straight, right] = [
            node(0.5, 0.5),
            node(8.5, 0.5),
            node(16.5, -2.5),
            node(16.5, 0.5),
            node(16.5, 3.5),
        ];
        let mut graph = TrackGraph::default();
        for point in [&origin, &junction, &left, &straight, &right] {
            graph.create_node_if_absent(
                point.clone(),
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            );
        }
        graph.connect_nodes(&origin, &junction, "create:andesite");
        for exit in [&left, &straight, &right] {
            graph.connect_nodes(&junction, exit, "create:andesite");
        }
        let approach = graph.edge(&origin, &junction).unwrap();
        let reverse = graph.edge(&junction, &origin).unwrap();
        let other = graph.edge(&junction, &straight).unwrap();
        assert!(overlays_overlap(
            approach,
            7.5,
            &[Cut {
                edge: reverse,
                distance: 0.5
            }]
        ));
        assert!(overlays_overlap(
            approach,
            7.5,
            &[Cut {
                edge: approach,
                distance: 7.0
            }]
        ));
        assert!(!overlays_overlap(
            approach,
            7.5,
            &[Cut {
                edge: approach,
                distance: 6.75
            }]
        ));
        assert!(!overlays_overlap(
            approach,
            7.5,
            &[Cut {
                edge: other,
                distance: 0.5
            }]
        ));
        assert_eq!(
            classify_exits(&graph, approach, 7.5),
            [
                Some(straight.clone()),
                Some(left.clone()),
                Some(right.clone())
            ]
        );
        assert_eq!(classify_exits(&graph, approach, 6.5), [None, None, None]);

        graph.disable_switch_leg(&junction, &left, None);
        let request = ([2, 8, 3], Exit::ReverseRight);
        graph.disable_switch_leg(&junction, &right, Some(request));
        let approach = graph.edge(&origin, &junction).unwrap();
        assert!(
            next_edges(&graph, approach, true).any(|edge| edge.switch_request == Some(request))
        );
        assert_eq!(
            graph.edge(&right, &junction).unwrap().switch_request,
            Some(request)
        );

        graph.disable_switch_leg(&junction, &right, None);
        let approach = graph.edge(&origin, &junction).unwrap();
        assert_eq!(
            next_edges(&graph, approach, true)
                .map(|edge| &edge.to)
                .collect::<Vec<_>>(),
            [&straight]
        );
        let reverse = graph.edge(&junction, &origin).unwrap();
        assert_eq!(
            next_edges(&graph, reverse, false)
                .map(|edge| &edge.from)
                .collect::<Vec<_>>(),
            [&straight]
        );
        assert!(approach.can_travel_to(graph.edge(&junction, &left).unwrap()));
    }
}
