//! Item flights and the native landing cycle for Create's Weighted Ejector.
//!
//! Each operation prepares a replacement. The caller must compare the *original*
//! block entity and publish it, or return the unchanged original on rejection.
pub(crate) mod custody;
pub(crate) mod living;
pub(crate) mod stack_setting;
pub(crate) mod targeting;
mod trajectory;
mod visual;

pub(crate) use visual::View;

use crate::belt_inventory::{TransportedItemStack, count};
use fastnbt::Value;
use serde::{Deserialize, Serialize};

use trajectory::Trajectory;

pub(crate) const ID: &str = "create:weighted_ejector";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Lid {
    Retracting,
    Charged,
    Launching,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
struct Target {
    horizontal: i32,
    vertical: i32,
    facing: u8,
}

impl Target {
    fn new(horizontal: i32, vertical: i32, facing: u8, reach: i32) -> Option<Self> {
        if reach < 1
            || !(2..=5).contains(&facing)
            || horizontal < 0
            || horizontal > reach
            || !(-reach..=reach).contains(&vertical)
        {
            return None;
        }
        Some(Self {
            horizontal,
            vertical,
            facing,
        })
    }

    fn trajectory(self) -> Option<Trajectory> {
        Trajectory::new(
            self.horizontal,
            self.vertical,
            self.horizontal.max(self.vertical.checked_abs()?).max(1),
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Flight {
    /// The complete NBT stack image, not a reconstructed id/count pair.
    item: Value,
    /// Capture target at launch. A held item can be reconfigured; an in-flight one cannot.
    target: Target,
    elapsed: u32,
}

impl Flight {
    fn due(&self) -> bool {
        self.target
            .trajectory()
            .is_some_and(|line| f64::from(self.elapsed) >= line.duration())
    }

    fn position(&self, source: moddedmc_api::Pos, tick: f64) -> Option<[f64; 3]> {
        let sample = self.target.trajectory()?.sample(tick);
        let [x, _, z] = *crate::kinetics::FACES.get(usize::from(self.target.facing))?;
        Some([
            f64::from(source.x) + 0.5 + f64::from(x) * sample.horizontal,
            f64::from(source.y) + 0.5 + sample.vertical,
            f64::from(source.z) + 0.5 + f64::from(z) * sample.horizontal,
        ])
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Saved {
    target: Target,
    powered: bool,
    state: Lid,
    lid_progress: f32,
    stack_size: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held_item: Option<TransportedItemStack>,
    launched_items: Vec<Flight>,
}

impl Saved {
    fn placed(facing: u8) -> Option<Self> {
        Some(Self {
            target: Target::new(1, 0, facing, 1)?,
            powered: false,
            state: Lid::Retracting,
            lid_progress: 1.0,
            stack_size: 0,
            held_item: None,
            launched_items: Vec::new(),
        })
    }

    #[cfg(test)]
    fn set_target(&mut self, horizontal: i32, vertical: i32, facing: u8, reach: i32) -> bool {
        let Some(target) = Target::new(horizontal, vertical, facing, reach) else {
            return false;
        };
        self.target = target;
        true
    }

    fn tick_lid(&mut self, rpm: f32) {
        match self.state {
            Lid::Charged => self.lid_progress = 0.0,
            Lid::Launching => {
                self.lid_progress += (1.0 - self.lid_progress) * 0.8;
                if self.lid_progress > 15.0 / 16.0 {
                    self.state = Lid::Retracting;
                    self.lid_progress = 1.0;
                }
            }
            Lid::Retracting => {
                if self.lid_progress == 0.0 {
                    self.state = Lid::Charged;
                } else {
                    let distance =
                        (self.target.horizontal as f32).hypot(self.target.vertical as f32);
                    self.lid_progress =
                        (self.lid_progress - (rpm.abs() / 256.0) / distance).clamp(0.0, 1.0);
                }
            }
        }
    }

    fn launch_centered(&mut self, target_reserved: bool) -> bool {
        if self.powered || self.state != Lid::Charged || !target_reserved {
            return false;
        }
        let Some(held) = self.held_item.as_ref() else {
            return false;
        };
        if held.pos < 0.49 || count(&held.item) < i32::from(self.stack_size.max(1)) {
            return false;
        }
        let held = self.held_item.take().expect("compared held item");
        self.state = Lid::Launching;
        self.launched_items.push(Flight {
            item: held.item,
            target: self.target,
            elapsed: 0,
        });
        true
    }

    // A direct UP arrival and a manual top insertion share exact-stack capacity,
    // but only the former requires a charged recipient.
    fn admit(&mut self, incoming: &Value, natural: i32, direct: bool) -> i32 {
        if direct && self.state != Lid::Charged {
            return 0;
        }
        let capacity = if self.stack_size == 0 {
            natural
        } else {
            natural.min(i32::from(self.stack_size))
        };
        let existing = match &self.held_item {
            Some(held)
                if crate::belt_inventory::with_count(&held.item, 1)
                    == crate::belt_inventory::with_count(incoming, 1) =>
            {
                count(&held.item)
            }
            Some(_) => return 0,
            None => 0,
        };
        let amount = count(incoming);
        let admitted = amount.min(capacity.saturating_sub(existing));
        if admitted <= 0 {
            return 0;
        }

        let combined = crate::belt_inventory::with_count(incoming, existing + admitted);
        if let Some(held) = self.held_item.as_mut() {
            held.item = combined;
        } else {
            let mut carried = TransportedItemStack::new(combined);
            carried.pos = if direct { 0.5 } else { 0.25 };
            carried.prev_pos = carried.pos;
            if direct {
                carried.in_direction = 1; // UP
            }
            self.held_item = Some(carried);
        }
        admitted
    }

    #[cfg(test)]
    fn step_flights(&mut self, mut can_advance: impl FnMut(&Flight) -> bool) {
        for flight in &mut self.launched_items {
            if !flight.due() && can_advance(flight) {
                flight.elapsed = flight.elapsed.saturating_add(1);
            }
        }
    }

    fn first_due<T>(&self, mut prepare: impl FnMut(usize, &Flight) -> Option<T>) -> Option<T> {
        self.launched_items
            .iter()
            .enumerate()
            .filter(|(_, flight)| flight.due())
            .find_map(|(index, flight)| prepare(index, flight))
    }

    /// Prepare a settlement replacement only. This does *not* publish a target
    /// deposit or item drop; the common cell transaction must commit both owners.
    fn prepare_settlement(&self, index: usize) -> Option<(Self, Flight)> {
        if !self.launched_items.get(index)?.due() {
            return None;
        }
        let mut replacement = self.clone();
        let retired = replacement.launched_items.remove(index);
        Some((replacement, retired))
    }
}
pub(crate) fn add_states(content: moddedmc_api::content::Content, states: &mut crate::StateIds) {
    for facing in 2..=5 {
        for waterlogged in [false, true] {
            let props = format!(
                "facing={},waterlogged={waterlogged}",
                crate::DIRECTIONS[usize::from(facing)]
            );
            states.add(
                content,
                ID,
                &props,
                Some(crate::kinetics::Kind::WeightedEjector(facing)),
            );
        }
    }
}

type Compound = std::collections::HashMap<String, Value>;
const SAVED: &str = "WeightedEjector";

fn load(expected: &moddedmc_api::content::EntitySnapshot, facing: u8) -> Option<(Compound, Saved)> {
    let fields = fastnbt::from_bytes::<Compound>(&expected.nbt).ok()?;
    let saved = match fields.get(SAVED) {
        Some(value) => fastnbt::from_value(value).ok()?,
        None => Saved::placed(facing)?,
    };
    let valid = |t: Target| {
        Target::new(t.horizontal, t.vertical, t.facing, targeting::DEFAULT_RANGE).is_some()
    };
    if !valid(saved.target)
        || !(0.0..=1.0).contains(&saved.lid_progress)
        || saved.stack_size > 64
        || saved
            .launched_items
            .iter()
            .any(|flight| !valid(flight.target) || count(&flight.item) <= 0)
    {
        return None;
    }
    Some((fields, saved))
}

fn encode(mut fields: Compound, next: &Saved) -> Option<Vec<u8>> {
    let encoded = fastnbt::to_bytes(next).ok()?;
    fields.insert(SAVED.into(), fastnbt::from_bytes(&encoded).ok()?);
    fastnbt::to_bytes(&fields).ok()
}

pub(crate) fn save_kinetics(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    kinetic: &crate::KineticData,
) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(old) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(kinetic) else {
        return false;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&bytes) else {
        return false;
    };
    fields.extend(
        old.into_iter()
            .filter(|(key, _)| matches!(key.as_str(), SAVED | "id" | "x" | "y" | "z")),
    );
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
}

pub(crate) fn use_item(
    context: &mut moddedmc_api::interaction::UseBlock<'_>,
    facing: u8,
) -> moddedmc_api::interaction::BlockUseResult {
    use moddedmc_api::interaction::BlockUseResult;
    if !context.main_hand
        || context.face != 1
        || context.sneaking
        || !context.player.is_some_and(|player| player.may_build())
    {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(expected) = context.world.entity_snapshot(context.position) else {
        return BlockUseResult::Fail;
    };
    if expected.state != context.state {
        return BlockUseResult::Fail;
    }
    let Some((fields, mut next)) = load(&expected, facing) else {
        return BlockUseResult::Fail;
    };
    let Some(hand) = context.stack.read() else {
        // The real native item callback also borrows an empty hand. Only a
        // charged ordinary player top pickup delegates to the new default
        // interaction; its inventory give is not a staged selected-slot edit.
        if context.with_item
            && context.stack.count() == 0
            && !context.creative
            && context.player.is_some_and(|player| !player.is_simulated_player())
            && next.state == Lid::Charged
        {
            return BlockUseResult::TryEmptyHand;
        }
        return take_held(context, &expected, fields, next);
    };
    let Ok(incoming) = fastnbt::from_bytes::<Value>(&hand) else {
        return BlockUseResult::Fail;
    };
    if crate::processing_recipes::item_id(&incoming) == Some("create:wrench") {
        return BlockUseResult::TryEmptyHand;
    }
    let amount = count(&incoming);
    let natural = TransportedItemStack::new(incoming.clone()).max_count();
    let admitted = next.admit(&incoming, natural, false);
    if admitted <= 0 {
        return BlockUseResult::Fail;
    }
    let remaining = amount - admitted;
    let rest = if remaining == 0 {
        Vec::new()
    } else if let Ok(bytes) =
        fastnbt::to_bytes(&crate::belt_inventory::with_count(&incoming, remaining))
    {
        bytes
    } else {
        return BlockUseResult::Fail;
    };
    let Some(replacement) = encode(fields, &next) else {
        return BlockUseResult::Fail;
    };
    if context.compare_hand_block(&hand, &rest, &expected, &replacement) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

impl Target {
    fn block_pos(self, source: moddedmc_api::Pos) -> Option<moddedmc_api::Pos> {
        let [x, _, z] = *crate::kinetics::FACES.get(usize::from(self.facing))?;
        Some(moddedmc_api::Pos {
            x: source.x.checked_add(x.checked_mul(self.horizontal)?)?,
            y: source.y.checked_add(self.vertical)?,
            z: source.z.checked_add(z.checked_mul(self.horizontal)?)?,
        })
    }
}

pub(crate) fn event(
    world: moddedmc_api::content::World<'_>,
    states: &crate::StateIds,
    kinetics: &mut crate::kinetics::Kinetics,
    event: &moddedmc_api::content::ContentEvent,
) {
    use crate::kinetics::Kind;
    let before = matches!(states.kind(event.previous), Some(Kind::WeightedEjector(_)));
    let after = matches!(states.kind(event.state), Some(Kind::WeightedEjector(_)));
    if ((before && !after)
        || ((before || after) && event.reason == moddedmc_api::content::UNLOADED))
        && let Some(mut view) = kinetics.weighted_ejector_views.remove(&event.position)
    {
        view.clear(world);
    }
}

#[derive(Clone, Copy)]
enum FlightStep {
    Advance,
    Retain,
    GroundOutput { point: [f64; 3], velocity: [f64; 3] },
}

fn release_drop_velocity(flight: &Flight, tick: f64) -> Option<[f64; 3]> {
    let [vx, _, vz] = *crate::kinetics::FACES.get(usize::from(flight.target.facing))?;
    let motion = flight.target.trajectory()?.sample(tick);
    Some([
        f64::from(vx) * motion.velocity_horizontal * 0.5,
        motion.velocity_vertical * 0.5,
        f64::from(vz) * motion.velocity_horizontal * 0.5,
    ])
}

fn loaded_air(world: moddedmc_api::content::World<'_>, position: moddedmc_api::Pos) -> bool {
    world
        .block_state(position)
        .and_then(|state| crate::CONTENT.get()?.describe_state(state))
        .is_some_and(|name| {
            matches!(
                name.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        })
}

// A clear-air endpoint has no external inventory owner. Keep the source's
// claim until the exact ground item and retirement become one journal decision.
fn open_air_output(
    world: moddedmc_api::content::World<'_>,
    source: moddedmc_api::Pos,
    flight: &Flight,
) -> Option<FlightStep> {
    if !loaded_air(world, flight.target.block_pos(source)?) {
        return None;
    }
    let tick = f64::from(flight.target.trajectory()?.duration() as f32);
    let point = flight.position(source, tick)?;
    let cell = moddedmc_api::Pos {
        x: point[0].floor() as i32,
        y: point[1].floor() as i32,
        z: point[2].floor() as i32,
    };
    if !loaded_air(world, cell) {
        return None;
    }
    Some(FlightStep::GroundOutput {
        point,
        velocity: release_drop_velocity(flight, tick)?,
    })
}

fn segment_impact(
    flight: &Flight,
    from: [f64; 3],
    to: [f64; 3],
    hit: [f64; 3],
    face: u8,
) -> Option<FlightStep> {
    fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
        a.into_iter()
            .zip(b)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt()
    }
    let len = distance(from, to);
    let fraction = distance(from, hit) / len;
    if !fraction.is_finite() || len <= f64::EPSILON || fraction > 1.000_001 {
        return None;
    }
    let [nx, ny, nz] = *crate::kinetics::FACES.get(usize::from(face))?;
    let tick = (f64::from(flight.elapsed) + fraction.clamp(0.0, 1.0)) as f32;
    Some(FlightStep::GroundOutput {
        point: [
            hit[0] + f64::from(nx) * 0.25,
            hit[1] + f64::from(ny) * 0.25,
            hit[2] + f64::from(nz) * 0.25,
        ],
        velocity: release_drop_velocity(flight, f64::from(tick))?,
    })
}

fn inspect_flight(
    world: moddedmc_api::content::World<'_>,
    source: moddedmc_api::Pos,
    flight: &Flight,
) -> FlightStep {
    let tick = f64::from(flight.elapsed);
    let Some((from, to)) = flight
        .position(source, tick)
        .zip(flight.position(source, tick + 1.0))
    else {
        return FlightStep::Retain;
    };
    if !loaded_flight_columns(from, to, |cell| world.block_state(cell).is_some()) {
        return FlightStep::Retain;
    }
    if flight.elapsed <= 2 {
        return FlightStep::Advance;
    }
    let Some(hit) = world.clip_colliders(from, to) else {
        return FlightStep::Retain;
    };
    if !hit.hit || flight.target.block_pos(source) == Some(hit.block) {
        return FlightStep::Advance;
    }
    if hit.inside || world.block_entity(hit.block).is_some() {
        return FlightStep::Retain;
    }
    let vanilla = world
        .block_state(hit.block)
        .and_then(|state| crate::CONTENT.get()?.describe_state(state))
        .is_some_and(|name| name.starts_with("minecraft:"));
    if !vanilla {
        return FlightStep::Retain;
    }
    segment_impact(flight, from, to, hit.location.0, hit.face).unwrap_or(FlightStep::Retain)
}

/// Flights travel along one cardinal horizontal axis. Every crossed column is
/// checked without loading chunks, including a segment straddling a boundary.
fn loaded_flight_columns(
    from: [f64; 3],
    to: [f64; 3],
    mut loaded: impl FnMut(moddedmc_api::Pos) -> bool,
) -> bool {
    if !from.into_iter().chain(to).all(f64::is_finite) {
        return false;
    }
    let [x0, y0, z0] = from.map(|n| n.floor() as i32);
    let [x1, y1, z1] = to.map(|n| n.floor() as i32);
    if (x0 != x1 && z0 != z1) || x0.abs_diff(x1).max(z0.abs_diff(z1)) > 32 {
        return false;
    }
    loaded(moddedmc_api::Pos {
        x: x0,
        y: y0,
        z: z0,
    }) && (x0.min(x1)..=x0.max(x1))
        .all(|x| (z0.min(z1)..=z0.max(z1)).all(|z| loaded(moddedmc_api::Pos { x, y: y1, z })))
}

pub(crate) fn prepare_charged_arrival(
    expected: &moddedmc_api::content::EntitySnapshot,
    facing: u8,
    item: &Value,
) -> Option<(i32, Vec<u8>)> {
    let (fields, mut target) = load(expected, facing)?;
    let natural = TransportedItemStack::new(item.clone()).max_count();
    let admitted = target.admit(item, natural, true);
    if admitted <= 0 {
        return None;
    }
    Some((admitted, encode(fields, &target)?))
}

struct Arrival {
    depot: Option<crate::depot::DepotBehaviour>,
    replacement: Vec<u8>,
    remainder: Option<Vec<u8>>,
}

/// Prepare complete images without changing either owner. A charged, matching
/// Ejector may accept a prefix; any remainder is part of the same later journal.
fn prepare_arrival(
    kinetics: &crate::kinetics::Kinetics,
    states: &crate::StateIds,
    destination: moddedmc_api::Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
    item: &Value,
) -> Option<Arrival> {
    if crate::depot::is_depot(states, expected.state) {
        let (depot, replacement) =
            crate::depot::prepare_weighted_arrival(kinetics, destination, expected, item)?;
        return Some(Arrival {
            depot: Some(depot),
            replacement,
            remainder: None,
        });
    }
    let crate::kinetics::Kind::WeightedEjector(facing) = states.kind(expected.state)? else {
        return None;
    };
    let (admitted, replacement) = prepare_charged_arrival(expected, facing, item)?;
    let remaining = count(item).checked_sub(admitted)?;
    let remainder = if remaining == 0 {
        None
    } else {
        Some(fastnbt::to_bytes(&crate::belt_inventory::with_count(item, remaining)).ok()?)
    };
    Some(Arrival {
        depot: None,
        replacement,
        remainder,
    })
}

// A denial is a release destination decision, not a failed CAS. Guard the
// exact unchanged recipient in the same source/ground journal so a race or
// unavailable output service cannot silently become a drop.
fn prepare_refusal(
    kinetics: &crate::kinetics::Kinetics,
    states: &crate::StateIds,
    destination: moddedmc_api::Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
    item: &Value,
) -> Option<Arrival> {
    let refused = if crate::depot::is_depot(states, expected.state) {
        crate::depot::weighted_arrival_refused(kinetics, destination, expected)
    } else if let Some(crate::kinetics::Kind::WeightedEjector(facing)) = states.kind(expected.state)
    {
        let (_, mut target) = load(expected, facing)?;
        let natural = TransportedItemStack::new(item.clone()).max_count();
        natural > 0 && count(item) > 0 && target.admit(item, natural, true) == 0
    } else {
        false
    };
    if !refused || count(item) <= 0 {
        return None;
    }
    Some(Arrival {
        depot: None,
        replacement: expected.nbt.clone(),
        remainder: Some(fastnbt::to_bytes(item).ok()?),
    })
}

fn deliver_arrival(
    world: moddedmc_api::content::World<'_>,
    source: moddedmc_api::Pos,
    flight: &Flight,
    cells: &[moddedmc_api::multi_entity_cas::Participant<'_>],
    remainder: Option<&[u8]>,
) -> bool {
    use moddedmc_api::multi_entity_cas;
    let Some(remainder) = remainder else {
        return multi_entity_cas::require().is_ok_and(|cas| cas.compare(world, cells));
    };
    let Some((position, velocity)) = flight
        .target
        .trajectory()
        .map(|line| f64::from(line.duration() as f32))
        .and_then(|time| {
            flight
                .position(source, time)
                .zip(release_drop_velocity(flight, time))
        })
    else {
        return false;
    };
    let cell = moddedmc_api::Pos {
        x: position[0].floor() as i32,
        y: position[1].floor() as i32,
        z: position[2].floor() as i32,
    };
    world.block_state(cell).is_some()
        && multi_entity_cas::require_output()
            .is_ok_and(|output| output.compare(world, cells, &[remainder], position, velocity))
}

fn can_launch_held(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    states: &crate::StateIds,
    kinetics: &crate::kinetics::Kinetics,
    saved: &Saved,
) -> bool {
    saved.held_item.as_ref().is_some_and(|held| {
        saved.target.block_pos(pos).is_some_and(|to| {
            loaded_air(world, to)
                || world.entity_snapshot(to).is_some_and(|target| {
                    prepare_arrival(kinetics, states, to, &target, &held.item).is_some()
                })
        })
    })
}

pub(crate) fn tick(
    world: moddedmc_api::content::World<'_>,
    states: &crate::StateIds,
    kinetics: &mut crate::kinetics::Kinetics,
) {
    use crate::kinetics::{Kind, KindBucket};
    use moddedmc_api::multi_entity_cas::{self, Participant};

    let contacts = living::take_landings(world);
    let positions = kinetics.take_positions_of(KindBucket::WeightedEjector);
    for &pos in &positions {
        let Some(be) = kinetics.get(pos) else {
            continue;
        };
        let Kind::WeightedEjector(facing) = be.kind else {
            continue;
        };
        let rpm = be.get_speed();
        let Some(before) = world.entity_snapshot(pos) else {
            continue;
        };
        if states.kind(before.state) != Some(Kind::WeightedEjector(facing)) {
            continue;
        }
        let Some((fields, mut next)) = load(&before, facing) else {
            continue;
        };
        let powered = world.has_neighbor_signal(pos);
        let landed = !powered
            && next.state == Lid::Charged
            && contacts
                .get(&pos)
                .is_some_and(|land| land.ready(world, pos, before.incarnation, next.target));
        if !landed
            && next.powered == powered
            && next.state == Lid::Charged
            && next.held_item.is_none()
            && next.launched_items.is_empty()
        {
            let view = kinetics.weighted_ejector_views.entry(pos).or_default();
            if !view.initialized() {
                view.render(world, pos, &next);
            }
            continue;
        }
        next.powered = powered;
        next.target.facing = facing;
        next.tick_lid(rpm);
        if let Some(item) = &mut next.held_item {
            item.prev_pos = item.pos;
            item.pos = (item.pos + 0.125).min(0.5);
        }
        // A land-triggered cycle can launch the occupant and a ready depot
        // stack together. Its source phase is committed before native motion.
        if landed && next.state == Lid::Charged {
            let occupants = living::occupants(world, pos);
            if !occupants.is_empty() {
                let mut launched = next.clone();
                launched.launch_centered(can_launch_held(world, pos, states, kinetics, &next));
                launched.state = Lid::Launching;
                if encode(fields.clone(), &launched)
                    .is_some_and(|bytes| world.compare_entity(pos, &before, &bytes))
                {
                    launch_cue(world, pos);
                    living::launch(world, pos, next.target, occupants);
                    kinetics
                        .weighted_ejector_views
                        .entry(pos)
                        .or_default()
                        .render(world, pos, &launched);
                    continue;
                }
            }
        }
        let mut steps = next
            .launched_items
            .iter()
            .map(|flight| {
                if flight.due() {
                    open_air_output(world, pos, flight).unwrap_or(FlightStep::Retain)
                } else {
                    inspect_flight(world, pos, flight)
                }
            })
            .collect::<Vec<_>>();

        // A collision decision retires one source flight and queues one exact
        // complete ground stack together. Refusal leaves the item in flight.
        let impact = steps.iter().enumerate().find_map(|(index, step)| {
            let FlightStep::GroundOutput { point, velocity } = *step else {
                return None;
            };
            let mut settled = next.clone();
            let flight = settled.launched_items.remove(index);
            Some((
                encode(fields.clone(), &settled)?,
                fastnbt::to_bytes(&flight.item).ok()?,
                settled,
                point,
                velocity,
            ))
        });
        if let Some((replacement, item, settled, point, velocity)) = impact
            && let Ok(outputs) = multi_entity_cas::require_output()
            && outputs.compare(
                world,
                &[Participant {
                    position: pos,
                    expected: &before,
                    replacement: &replacement,
                }],
                &[&item],
                point,
                velocity,
            )
        {
            kinetics
                .weighted_ejector_views
                .entry(pos)
                .or_default()
                .render(world, pos, &settled);
            continue;
        }

        for (flight, step) in next.launched_items.iter_mut().zip(steps.drain(..)) {
            if matches!(step, FlightStep::Advance) {
                flight.elapsed = flight.elapsed.saturating_add(1);
            }
        }

        // A denied flight retains custody, but cannot block a later due flight
        // whose captured target is currently admissible. Compare only one pair
        // against this source snapshot, then plan again on the next tick.
        let settle = next.first_due(|index, flight| {
            let destination = flight.target.block_pos(pos)?;
            let target = world.entity_snapshot(destination)?;
            let arrival = prepare_arrival(kinetics, states, destination, &target, &flight.item)
                .or_else(|| {
                    prepare_refusal(kinetics, states, destination, &target, &flight.item)
                })?;
            let (settled, retired) = next.prepare_settlement(index)?;
            let source_bytes = encode(fields.clone(), &settled)?;
            Some((settled, retired, destination, target, arrival, source_bytes))
        });
        if let Some((settled, retired, destination, target, arrival, source_bytes)) = settle
            && deliver_arrival(
                world,
                pos,
                &retired,
                &[
                    Participant {
                        position: pos,
                        expected: &before,
                        replacement: &source_bytes,
                    },
                    Participant {
                        position: destination,
                        expected: &target,
                        replacement: &arrival.replacement,
                    },
                ],
                arrival.remainder.as_deref(),
            )
        {
            if let Some(depot) = arrival.depot {
                kinetics.depots.insert(destination, depot);
                world.update_comparator_output(destination);
            }
            kinetics
                .weighted_ejector_views
                .entry(pos)
                .or_default()
                .render(world, pos, &settled);
            continue;
        }

        // A target probe describes acceptance; it never mutates the recipient.
        let launched = next.launch_centered(can_launch_held(world, pos, states, kinetics, &next));
        let compatible = fastnbt::to_bytes(&next)
            .ok()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
            .is_some_and(|value| fields.get(SAVED) == Some(&value));
        if compatible
            || encode(fields, &next).is_some_and(|bytes| world.compare_entity(pos, &before, &bytes))
        {
            if launched {
                launch_cue(world, pos);
            }
            kinetics
                .weighted_ejector_views
                .entry(pos)
                .or_default()
                .render(world, pos, &next);
        }
    }
    kinetics.recycle_positions(positions);
}

fn launch_cue(world: moddedmc_api::content::World<'_>, pos: moddedmc_api::Pos) {
    let Some(effects) = crate::EFFECTS.get() else {
        return;
    };
    let at = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
    for (sound, volume, pitch) in [
        ("minecraft:block.wooden_trapdoor.close", 0.35, 1.0),
        ("minecraft:block.chest.open", 0.1, 1.4),
    ] {
        effects.play_sound(
            world,
            at,
            sound,
            moddedmc_api::effects::SOUND_BLOCKS,
            volume,
            pitch,
        );
    }
}

/// Item Names reads the release Depot handler's 0.25 centered window,
/// never an airborne stack that only remains saved for custody.
pub(crate) fn centered_item(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    facing: u8,
) -> Option<Value> {
    let expected = world.entity_snapshot(pos)?;
    let (_, saved) = load(&expected, facing)?;
    saved
        .held_item
        .filter(|item| !item.is_empty() && 0.5 - item.pos <= 0.25)
        .map(|item| item.item)
}

type ChargedManualRow = (Value, Vec<u8>);

fn charged_manual_image(mut fields: Compound, saved: &Saved) -> Option<Option<ChargedManualRow>> {
    // The ordinary release accepts the Depot gesture only when charged.
    // Preserve all the saved trajectory, flight and lid data exactly.
    if saved.state != Lid::Charged {
        return None;
    }
    let raw = fields.get(SAVED)?;
    let canonical = fastnbt::from_bytes::<Value>(&fastnbt::to_bytes(saved).ok()?).ok()?;
    if &canonical != raw {
        return None;
    }
    let Some(held) = saved.held_item.as_ref() else {
        return Some(None);
    };
    let Value::Compound(mut nested) = raw.clone() else {
        return None;
    };
    nested.remove("HeldItem")?;
    fields.insert(SAVED.into(), Value::Compound(nested));
    Some(Some((held.item.clone(), fastnbt::to_bytes(&fields).ok()?)))
}

pub(crate) fn pickup_charged_without_item(
    context: &moddedmc_api::interaction::UseBlock<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    facing: u8,
) -> moddedmc_api::interaction::BlockUseResult {
    use crate::manual_machine_pickup::{give, selected_empty};
    use moddedmc_api::interaction::BlockUseResult;
    match selected_empty(player) {
        Some(true) => {}
        Some(false) => return BlockUseResult::Pass,
        None => return BlockUseResult::Consume,
    }
    let (world, pos) = (context.world, context.position);
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state {
        return BlockUseResult::Consume;
    }
    let Some((fields, saved)) = load(&expected, facing) else {
        return BlockUseResult::Consume;
    };
    // The earlier ordinary charged item callback is the new route. Do not
    // make a legacy uncharged/default or nonempty interaction into a payout.
    if saved.state != Lid::Charged {
        return BlockUseResult::Pass;
    }
    let Some(next) = charged_manual_image(fields, &saved) else {
        return BlockUseResult::Consume;
    };
    let Some((item, replacement)) = next else {
        return BlockUseResult::Success;
    };
    if !give(world, pos, player, &expected, &replacement, &item) {
        return BlockUseResult::Consume;
    }
    if let Some(effects) = crate::EFFECTS.get() {
        effects.play_sound(
            world,
            [f64::from(pos.x) + 0.5, f64::from(pos.y) + 0.5, f64::from(pos.z) + 0.5],
            "minecraft:entity.item.pickup",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.2,
            1.0 + world.random_float().unwrap_or(0.5),
        );
    }
    BlockUseResult::Success
}

fn take_held(
    context: &moddedmc_api::interaction::UseBlock<'_>,
    expected: &moddedmc_api::content::EntitySnapshot,
    fields: Compound,
    mut next: Saved,
) -> moddedmc_api::interaction::BlockUseResult {
    use moddedmc_api::{
        interaction::BlockUseResult,
        player_transactions::{self, BlockEntityEdit, SlotEdit},
    };
    let Some(held) = next.held_item.take() else {
        return BlockUseResult::TryEmptyHand;
    };
    let Some(player) = context.player else {
        return BlockUseResult::Fail;
    };
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return BlockUseResult::Fail;
    };
    let Some(item) = held.bytes() else {
        return BlockUseResult::Fail;
    };
    let Some(replacement) = encode(fields, &next) else {
        return BlockUseResult::Fail;
    };
    if player_transactions::require().is_ok_and(|tx| {
        tx.compare(
            context.world,
            player,
            &[SlotEdit {
                slot,
                expected: &[],
                replacement: &item,
            }],
            Some(BlockEntityEdit {
                position: context.position,
                expected,
                replacement: &replacement,
            }),
        )
    }) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charged_manual_image_removes_only_the_owned_held_row() {
        let mut saved = Saved::placed(5).unwrap();
        saved.state = Lid::Charged;
        saved.powered = true;
        saved.lid_progress = 0.0;
        let item = fastnbt::nbt!({
            "id": "minecraft:amethyst_shard", "count": 2_i32,
            "components": {"minecraft:custom_data": {"EjectorManual": 985_i32}}
        });
        saved.held_item = Some(TransportedItemStack::new(item.clone()));
        saved.launched_items.push(Flight {
            item: fastnbt::nbt!({"id": "minecraft:copper_ingot", "count": 1_i32}),
            target: saved.target,
            elapsed: 3,
        });
        let fields = Compound::from([("Unrelated".into(), Value::Long(19))]);
        let bytes = encode(fields, &saved).unwrap();
        let mut before: Compound = fastnbt::from_bytes(&bytes).unwrap();
        let (returned, replacement) = charged_manual_image(before.clone(), &saved)
            .unwrap()
            .unwrap();
        assert_eq!(returned, item);
        let Some(Value::Compound(nested)) = before.get_mut(SAVED) else {
            panic!("owned ejector image");
        };
        nested.remove("HeldItem");
        let after: Compound = fastnbt::from_bytes(&replacement).unwrap();
        assert_eq!(after, before);
        let mut malformed: Compound = fastnbt::from_bytes(&bytes).unwrap();
        let Some(Value::Compound(nested)) = malformed.get_mut(SAVED) else {
            panic!("owned ejector image");
        };
        nested.insert("UnknownSavedField".into(), Value::Int(7));
        assert!(charged_manual_image(malformed, &saved).is_none());
        saved.state = Lid::Retracting;
        assert!(charged_manual_image(fastnbt::from_bytes(&bytes).unwrap(), &saved).is_none());
    }

    #[test]
    fn direct_arrival_requires_charge_and_caps_the_component_exact_prefix() {
        let mut receiver = Saved::placed(5).unwrap();
        let single = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32,
            "components":{"minecraft:custom_data":{"ejector_proof":17i32}}});
        let different = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32,
            "components":{"minecraft:custom_data":{"ejector_proof":18i32}}});
        let pair = crate::belt_inventory::with_count(&single, 2);
        assert_eq!(receiver.admit(&single, 64, true), 0);
        assert!(receiver.held_item.is_none());

        receiver.state = Lid::Charged;
        receiver.powered = true; // A charged, powered receiver can hold without relaunching.
        receiver.stack_size = 2;
        assert_eq!(receiver.admit(&single, 64, true), 1);
        let first = receiver.held_item.as_ref().unwrap();
        assert_eq!(first.pos, 0.5);
        assert_eq!(first.prev_pos, 0.5);
        assert_eq!(first.in_direction, 1);
        assert_eq!(receiver.admit(&different, 64, true), 0);
        assert_eq!(receiver.held_item.as_ref().unwrap().item, single);
        let accepted = receiver.admit(&pair, 64, true);
        assert_eq!(accepted, 1);
        assert_eq!(receiver.held_item.as_ref().unwrap().item, pair);
        let rest = crate::belt_inventory::with_count(&pair, count(&pair) - accepted);
        assert_eq!(rest, single);
        assert_eq!(receiver.admit(&single, 64, true), 0);
        assert!(!receiver.launch_centered(true));
    }

    #[test]
    fn solid_collision_uses_fractional_time_outward_normal_and_half_velocity() {
        let flight = Flight {
            item: fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32}),
            target: Target::new(6, 0, 5, 8).unwrap(),
            elapsed: 4,
        };
        let from = [200.0, 65.0, -4.5];
        let to = [201.0, 65.0, -4.5];
        let Some(FlightStep::GroundOutput { point, velocity }) =
            segment_impact(&flight, from, to, [200.5, 65.0, -4.5], 4)
        else {
            panic!("valid collision");
        };
        assert_eq!(point, [200.25, 65.0, -4.5]);
        let expected = flight.target.trajectory().unwrap().sample(4.5);
        assert_eq!(
            velocity,
            [
                expected.velocity_horizontal * 0.5,
                expected.velocity_vertical * 0.5,
                0.0
            ]
        );
        assert!(segment_impact(&flight, from, to, [201.5, 65.0, -4.5], 4).is_none());
        assert!(segment_impact(&flight, from, from, from, 4).is_none());
    }

    #[test]
    fn flight_columns_reject_unloaded_middle_and_accept_signed_chunk_boundary() {
        let mut visited = Vec::new();
        assert!(!loaded_flight_columns(
            [-17.5, 82.2, 1.5],
            [-14.5, 83.1, 1.5],
            |pos| {
                visited.push((pos.x, pos.y, pos.z));
                pos.x != -16
            }
        ));
        assert!(visited.contains(&(-16, 83, 1)));
        assert!(loaded_flight_columns(
            [-15.5, 83.1, 1.5],
            [-18.5, 82.2, 1.5],
            |_| true
        ));
        assert!(!loaded_flight_columns(
            [0.5, 83.1, 0.5],
            [1.5, 82.2, 1.5],
            |_| true
        ));
    }

    #[test]
    fn denied_due_target_does_not_take_or_hide_a_later_admissible_flight() {
        let mut source = Saved::placed(5).unwrap();
        let marker = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32});
        for (distance, elapsed) in [(1, 0), (2, 200), (3, 200)] {
            source.launched_items.push(Flight {
                item: marker.clone(),
                target: Target::new(distance, 0, 5, 8).unwrap(),
                elapsed,
            });
        }
        let mut probed = Vec::new();
        let (next, paid) = source
            .first_due(|index, flight| {
                probed.push(flight.target.horizontal);
                if flight.target.horizontal == 2 {
                    return None;
                }
                source.prepare_settlement(index)
            })
            .unwrap();
        assert_eq!(probed, [2, 3]);
        assert_eq!(paid.target.horizontal, 3);
        assert_eq!(source.launched_items.len(), 3);
        assert_eq!(next.launched_items.len(), 2);
        assert_eq!(next.launched_items[1].target.horizontal, 2);
        assert_eq!(next.launched_items[1].item, marker);
    }

    #[test]
    fn guard_and_flight_keep_the_full_marked_stack_until_settlement() {
        let mut state = Saved::placed(5).unwrap();
        assert!(state.set_target(4, 0, 5, 8));
        assert!(!state.set_target(9, 0, 5, 8));
        let marker = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":1i32,
            "components":{"minecraft:custom_data":{"ejector_proof":17i32}}});
        let mut stack = TransportedItemStack::new(marker.clone());
        state.state = Lid::Charged;
        stack.pos = 0.48;
        state.held_item = Some(stack);
        assert!(!state.launch_centered(true));
        state.held_item.as_mut().unwrap().pos = 0.49;
        state.powered = true;
        assert!(!state.launch_centered(true));
        state.powered = false;
        assert!(!state.launch_centered(false));
        state.stack_size = 2;
        assert!(!state.launch_centered(true));
        assert_eq!(state.held_item.as_ref().unwrap().item, marker);
        state.stack_size = 0;
        assert!(state.launch_centered(true));
        assert!(state.held_item.is_none());
        assert_eq!(state.launched_items[0].item, marker);
        assert!(state.prepare_settlement(0).is_none());
        let source = moddedmc_api::Pos {
            x: 200,
            y: 64,
            z: -5,
        };
        assert_eq!(
            state.launched_items[0].position(source, 0.0),
            Some([200.5, 64.5, -4.5])
        );
        let after = state.launched_items[0].position(source, 1.0).unwrap();
        assert!(after[0] > 200.5 && after[1] > 64.5);
        assert_eq!(after[2], -4.5);
        let saved = fastnbt::to_bytes(&state).unwrap();
        let mut reopened: Saved = fastnbt::from_bytes(&saved).unwrap();
        reopened.step_flights(|_| false);
        assert_eq!(reopened.launched_items[0].elapsed, 0);
        assert_eq!(reopened.launched_items[0].item, marker);
        for _ in 0..32 {
            reopened.step_flights(|_| true);
        }
        let (committed, payout) = reopened.prepare_settlement(0).unwrap();
        assert_eq!(payout.item, marker);
        assert!(committed.launched_items.is_empty());
        assert_eq!(reopened.launched_items[0].item, marker);
    }
}
