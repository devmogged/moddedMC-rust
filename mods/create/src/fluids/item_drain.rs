//! Create 6.0.10 ItemDrainBlock and its transported item.

use rustc_hash::FxHashMap;
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, ShapeBox, State, World},
    entities::{ENTITY_ALIVE, Entity},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
};

use super::{network::FluidHandler, pipe_connection::FluidStack, smart_tank, tank::TankInventory};
use crate::{
    DISPLAYS, FACES, STACKS,
    belt_inventory::{
        self, TransportedItemStack, count, item_display, remove_display, render_stack, with_count,
    },
    depot, face_axis,
    kinetics::{Kind, Kinetics},
    offset,
    processing_recipes::item_id,
};

pub const ID: &str = "create:item_drain";
pub(super) const CAPACITY: u32 = 1_500;
const FILLING_TIME: i32 = 20;
const EMPTY_TICK: i32 = 5;
const MOVEMENT: f32 = 1.0 / 8.0;
const SURFACE: f64 = 13.0 / 16.0;
// Pumpkin's 26.3 stack serializer writes Potion::WATER as a registry number.
const WATER_POTION_ID: i32 = 0;

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Item Drain",
            entity: ID,
            item_model: "create:item/item_drain",
            states: &[State {
                properties: "",
                physical: "minecraft:copper_block",
                model: "create:block/item_drain",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[ShapeBox {
                    min: [0, 0, 0],
                    max: [16, 13, 16],
                }],
            }],
        },
        None,
    )
}

pub fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    smart_tank::load(&smart_tank::read(world, pos)?, CAPACITY)
}

pub(crate) fn bucket_fluid(item: &str) -> Option<&'static str> {
    match item {
        "minecraft:bucket" => Some("minecraft:empty"),
        "minecraft:water_bucket" => Some("minecraft:water"),
        "minecraft:lava_bucket" => Some("minecraft:lava"),
        "minecraft:milk_bucket" => Some("minecraft:milk"),
        _ => None,
    }
}

pub(super) fn filled_bucket(id: &str) -> Option<FluidStack> {
    let source = match bucket_fluid(id) {
        Some("minecraft:empty") => return None,
        Some(fluid) => fluid.to_owned(),
        None => {
            moddedmc_api::fluid_world::require_registration()
                .ok()?
                .by_bucket(id)?
                .source
        }
    };
    Some(FluidStack {
        id: source,
        amount: 1_000,
        components: None,
    })
}

pub(crate) fn emptying(item: &Value) -> Option<(FluidStack, Value)> {
    // GenericItemEmptying checks an explicit emptying recipe first. A capability
    // fallback asks for at most one bucket per transported item, not the tank's capacity.
    if let Some(result) =
        crate::processing_recipes::current().and_then(|book| book.empty_item(item))
    {
        return Some(result);
    }
    // The handler receives a single item even when a component makes the carrier stackable.
    let one = (count(item) > 1).then(|| with_count(item, 1));
    if let Some(result) = super::item_fluid::drain(one.as_ref().unwrap_or(item), 1000) {
        return Some(result);
    }
    let id = item_id(item)?;
    let (fluid, container) = if id == "minecraft:potion" && is_plain_water(item) {
        (
            FluidStack {
                id: "minecraft:water".to_owned(),
                amount: 250,
                components: None,
            },
            "minecraft:glass_bottle",
        )
    } else if let Some(result) = super::potion_container::empty(item) {
        return Some(result);
    } else {
        (filled_bucket(id)?, "minecraft:bucket")
    };
    Some((
        fluid,
        Value::Compound(HashMap::from([
            ("id".to_owned(), Value::String(container.to_owned())),
            ("count".to_owned(), Value::Int(1)),
        ])),
    ))
}

fn is_plain_water(item: &Value) -> bool {
    let Value::Compound(stack) = item else {
        return false;
    };
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    match components.get("minecraft:potion_contents") {
        Some(Value::String(potion)) => potion == "minecraft:water",
        Some(Value::Compound(potion)) => {
            (matches!(potion.get("potion"), Some(Value::String(id)) if id == "minecraft:water")
                || potion.get("potion") == Some(&Value::Int(WATER_POTION_ID)))
                && potion.get("custom_effects").is_none_or(
                    |effects| matches!(effects, Value::List(effects) if effects.is_empty()),
                )
        }
        _ => false,
    }
}

#[derive(Default)]
pub struct ItemDrain {
    held: Option<TransportedItemStack>,
    processing_ticks: i32,
    dirty: bool,
}

impl ItemDrain {
    fn load(world: World<'_>, pos: Pos) -> Self {
        let Some(data) = smart_tank::read(world, pos) else {
            return Self::default();
        };
        let held = data
            .get("HeldItem")
            .and_then(|value| fastnbt::from_value(value).ok());
        let processing_ticks = match data.get("ProcessingTicks") {
            Some(Value::Int(ticks)) => (*ticks).clamp(0, FILLING_TIME),
            _ => 0,
        };
        Self {
            held,
            processing_ticks,
            dirty: false,
        }
    }

    pub fn insert(&mut self, item: &TransportedItemStack, side: u8) -> i32 {
        self.offer(item, side, false)
    }

    pub(crate) fn offer(&mut self, item: &TransportedItemStack, side: u8, simulate: bool) -> i32 {
        if self.held.is_some() {
            return 0;
        }
        self.offer_with_limit(item, side, simulate, Self::arrival_limit(item))
    }

    fn arrival_limit(item: &TransportedItemStack) -> i32 {
        if emptying(&item.item).is_some() {
            1
        } else {
            item.max_count()
        }
    }

    /// The caller has already established an empty receiver; production gets
    /// its capacity from the live registered stack/emptying service.
    fn offer_with_limit(
        &mut self,
        item: &TransportedItemStack,
        side: u8,
        simulate: bool,
        limit: i32,
    ) -> i32 {
        let accepted = count(&item.item).min(limit);
        if accepted <= 0 || simulate {
            return accepted.max(0);
        }
        let mut held = item.copy_with_item(with_count(&item.item, accepted));
        held.in_direction = i32::from(side);
        held.pos = if face_axis(side) == 1 { 0.5 } else { 0.0 };
        held.prev_pos = held.pos;
        held.prev_offset = held.offset;
        self.held = Some(held);
        self.processing_ticks = 0;
        self.dirty = true;
        accepted
    }

    fn persist(&mut self, world: World<'_>, pos: Pos, tank: Option<&TankInventory>) -> bool {
        let Some(mut data) = smart_tank::read(world, pos) else {
            return false;
        };
        if self.store_held(&mut data).is_none()
            || tank.is_some_and(|tank| !smart_tank::store(&mut data, tank))
            || !smart_tank::write(world, pos, &data)
        {
            return false;
        }
        self.dirty = false;
        true
    }

    fn store_held(&self, data: &mut std::collections::HashMap<String, Value>) -> Option<()> {
        if let Some(held) = &self.held {
            data.insert("HeldItem".to_owned(), fastnbt::to_value(held).ok()?);
        } else {
            data.remove("HeldItem");
        }
        data.insert(
            "ProcessingTicks".to_owned(),
            Value::Int(self.processing_ticks),
        );
        Some(())
    }

    pub(crate) fn prepare_basin_arrival(
        &self,
        before: &moddedmc_api::content::EntitySnapshot,
        direction: u8,
        item: &Value,
    ) -> Option<(i32, Vec<u8>, Self)> {
        // The release's IItemHandler is horizontal. The actual stack moves
        // opposite the handler face, so use the Basin's outlet direction.
        self.prepare_arrival(before, direction, || TransportedItemStack::new(item.clone()))
    }

    /// An existing transferred stack keeps its transport metadata; only the
    /// receiving drain's entry position and direction are reset by insert.
    fn prepare_arrival(
        &self,
        before: &moddedmc_api::content::EntitySnapshot,
        direction: u8,
        make_item: impl FnOnce() -> TransportedItemStack,
    ) -> Option<(i32, Vec<u8>, Self)> {
        self.prepare_arrival_with_limit(before, direction, make_item, Self::arrival_limit)
    }

    fn prepare_arrival_with_limit(
        &self,
        before: &moddedmc_api::content::EntitySnapshot,
        direction: u8,
        make_item: impl FnOnce() -> TransportedItemStack,
        limit: impl FnOnce(&TransportedItemStack) -> i32,
    ) -> Option<(i32, Vec<u8>, Self)> {
        if !(2..=5).contains(&direction) || self.dirty || self.held.is_some() {
            return None;
        }
        let mut fields =
            fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(&before.nbt).ok()?;
        if fields.contains_key("HeldItem")
            || fields
                .get("ProcessingTicks")
                .is_some_and(|ticks| *ticks != Value::Int(0))
        {
            return None;
        }
        let mut next = Self::default();
        let item = make_item();
        let accepted = next.offer_with_limit(&item, direction, false, limit(&item));
        if accepted <= 0 {
            return None;
        }
        next.store_held(&mut fields)?;
        next.dirty = false; // The returned replacement already saves the arrival.
        Some((accepted, fastnbt::to_bytes(&fields).ok()?, next))
    }

    fn advance(&mut self, world: World<'_>, pos: Pos) {
        let next = self.processing_ticks - 1;
        if next >= EMPTY_TICK {
            let Some(held) = self.held.as_ref() else {
                return;
            };
            let Some((fluid, output)) = emptying(&held.item) else {
                self.processing_ticks = 0;
                self.dirty = true;
                return;
            };
            let Some(mut tank) = load(world, pos) else {
                return;
            };
            let accepted = tank.fill(&fluid, true);
            if accepted < fluid.amount {
                self.dirty |= self.processing_ticks != FILLING_TIME;
                self.processing_ticks = FILLING_TIME;
                return;
            }
            if next == EMPTY_TICK {
                let Some(previous) = self.held.take() else {
                    return;
                };
                self.held = Some(previous.copy_with_item(output));
                let previous_ticks = self.processing_ticks;
                self.processing_ticks = next;
                tank.fill(&fluid, false);
                if self.persist(world, pos, Some(&tank)) {
                    remove_display(world, &previous);
                    crate::advancements::award_machine(world, pos, "create:drain");
                } else {
                    self.held = Some(previous);
                    self.processing_ticks = previous_ticks;
                }
                return;
            }
        }
        self.processing_ticks = next;
        self.dirty = true;
    }
}

pub fn on_landed(pos: Pos, drain: &mut ItemDrain, entity: Entity<'_>) {
    let Some(view) = entity.view() else { return };
    if drain.held.is_some()
        || entity.flags() & ENTITY_ALIVE == 0
        || !view.on_ground
        || view.motion[1] > 0.0
        || (view.position[1] - f64::from(pos.y) - SURFACE).abs() > 1e-5
        || view.position[0].floor() != f64::from(pos.x)
        || view.position[2].floor() != f64::from(pos.z)
    {
        return;
    }
    let Some(&stacks) = STACKS.get() else { return };
    let Some(item) = stacks
        .entity_stack(entity)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
    else {
        return;
    };
    let item = TransportedItemStack::new(item);
    let [x, _, z] = view.motion;
    let side = if x.abs() > z.abs() {
        if x > 0.0 { 5 } else { 4 }
    } else if z > 0.0 {
        3
    } else {
        2
    };
    let accepted = drain.insert(&item, side);
    if accepted > 0 {
        let remaining = count(&item.item) - accepted;
        let bytes = if remaining == 0 {
            Some(Vec::new())
        } else {
            fastnbt::to_bytes(&with_count(&item.item, remaining)).ok()
        };
        if !bytes.is_some_and(|bytes| stacks.set_entity_stack(entity, &bytes)) {
            drain.held = None;
        }
    }
}

fn position(pos: Pos, progress: f32, side: u8) -> [f64; 3] {
    let [x, _, z] = FACES[usize::from(side)].map(f64::from);
    let along = f64::from(progress - 0.5);
    [
        f64::from(pos.x) + 0.5 + x * along,
        f64::from(pos.y) + 15.0 / 16.0,
        f64::from(pos.z) + 0.5 + z * along,
    ]
}

enum ExportResult {
    Legacy(i32, bool),
    Committed { chained: bool },
}

/// At a blocked outlet the existing tick updates PrevPos to Pos without
/// marking the already-stopped position dirty. Allow only that known saved
/// interpolation lag (the prior one-step approach to the same outlet).
/// The complete saved image still participates in the native CAS.
fn same_chain_row(saved: &Value, previous: &Value) -> bool {
    if saved == previous {
        return true;
    }
    let (Value::Compound(saved), Value::Compound(previous)) = (saved, previous) else {
        return false;
    };
    let (Some(Value::Float(old)), Some(Value::Float(live)), Some(Value::Float(pos))) = (
        saved.get("PrevPos"),
        previous.get("PrevPos"),
        previous.get("Pos"),
    ) else {
        return false;
    };
    if pos.to_bits() != 1.0_f32.to_bits()
        || live.to_bits() != 1.0_f32.to_bits()
        || old.to_bits() != (1.0 - MOVEMENT).to_bits()
    {
        return false;
    }
    let mut canonical = saved.clone();
    canonical.insert("PrevPos".to_owned(), Value::Float(*live));
    &canonical == previous
}

/// Compare the full canonical saved transport from before this tick's movement.
/// The one-count source's next held position has reached the outlet. No other
/// tank, owner, timer or saved metadata is owned by this departure.
fn prepare_chain_departure(
    bytes: &[u8],
    previous: &Value,
    item: &TransportedItemStack,
) -> Option<Vec<u8>> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    if !fields
        .get("HeldItem")
        .is_some_and(|saved| same_chain_row(saved, previous))
        || fields.get("ProcessingTicks") != Some(&Value::Int(0))
        || count(&item.item) != 1
        || !(2..=5).contains(&item.in_direction)
        || item.pos.to_bits() != 1.0_f32.to_bits()
    {
        return None;
    }
    let saved: TransportedItemStack = fastnbt::from_value(previous).ok()?;
    if saved.item != item.item
        || saved.in_direction != item.in_direction
        || saved.pos.to_bits() != 1.0_f32.to_bits()
        || item.prev_pos.to_bits() != saved.pos.to_bits()
    {
        return None;
    }
    fields.remove("HeldItem");
    fastnbt::to_bytes(&fields).ok()
}

fn commit_outlet(
    world: World<'_>,
    source: Participant<'_>,
    receiver: Participant<'_>,
) -> Option<()> {
    multi_entity_cas::require()
        .ok()?
        .compare(world, &[source, receiver])
        .then_some(())
}

fn settle_chain(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    target: Pos,
    item: &TransportedItemStack,
    previous: &Value,
    side: u8,
) -> Option<()> {
    let source = world.entity_snapshot(pos)?;
    let receiver = world.entity_snapshot(target)?;
    if !super::runtime::is_item_drain(source.state)
        || !super::runtime::is_item_drain(receiver.state)
        || kinetics.depots.contains_key(&target)
    {
        return None;
    }
    let source_saved = prepare_chain_departure(&source.nbt, previous, item)?;
    let drain = kinetics.item_drains.get(&target)?;
    if drain.processing_ticks != 0 {
        return None;
    }
    let (accepted, target_saved, next) = drain.prepare_arrival(&receiver, side, || item.clone())?;
    if accepted != 1 {
        return None;
    }
    commit_outlet(
        world,
        Participant {
            position: pos,
            expected: &source,
            replacement: &source_saved,
        },
        Participant {
            position: target,
            expected: &receiver,
            replacement: &target_saved,
        },
    )?;
    kinetics.item_drains.insert(target, next);
    Some(())
}

fn settle_depot(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    target: Pos,
    item: &TransportedItemStack,
    previous: &Value,
    side: u8,
) -> Option<()> {
    let source = world.entity_snapshot(pos)?;
    let receiver = world.entity_snapshot(target)?;
    if !super::runtime::is_item_drain(source.state)
        || !depot::is_depot(crate::states()?, receiver.state)
        || kinetics.item_drains.contains_key(&target)
    {
        return None;
    }
    let source_saved = prepare_chain_departure(&source.nbt, previous, item)?;
    let (next, target_saved) =
        depot::prepare_drain_arrival(kinetics, target, &receiver, side, item)?;
    commit_outlet(
        world,
        Participant {
            position: pos,
            expected: &source,
            replacement: &source_saved,
        },
        Participant {
            position: target,
            expected: &receiver,
            replacement: &target_saved,
        },
    )?;
    depot::publish_drain_arrival(world, kinetics, target, next, side);
    Some(())
}

fn ground_motion(side: u8) -> [f64; 3] {
    let [x, _, z] = FACES[usize::from(side)].map(f64::from);
    [x / 8.0, 1.0 / 8.0, z / 8.0]
}

/// Settle the same ordinary open-air outlet geometry and a complete paid
/// source removal through the native one-cell output journal. Only selected
/// loaded air is in this scope; legacy partial blocks and other receivers
/// retain their existing route. The journal fences the paying cell; the
/// neighboring air is re-read but is not itself a journal participant.
fn settle_ground(
    world: World<'_>,
    pos: Pos,
    target: Pos,
    item: &TransportedItemStack,
    previous: &Value,
    side: u8,
    air: u32,
) -> Option<()> {
    let source = world.entity_snapshot(pos)?;
    if !super::runtime::is_item_drain(source.state)
        || world.block_state(target) != Some(air)
        || world.face_sturdy(target, side ^ 1)
    {
        return None;
    }
    let source_saved = prepare_chain_departure(&source.nbt, previous, item)?;
    let bytes = item.bytes()?;
    multi_entity_cas::require_output()
        .ok()?
        .compare(
            world,
            &[Participant {
                position: pos,
                expected: &source,
                replacement: &source_saved,
            }],
            &[&bytes],
            position(pos, 1.25, side),
            ground_motion(side),
        )
        .then_some(())
}

fn export(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
    side: u8,
    previous_pos: Option<f32>,
) -> ExportResult {
    let mut forwarded = item.clone();
    forwarded.clear_display();
    // A matching pulling belt funnel above the drain owns this route, even
    // when powered or full; an ordinary adjacent outlet is not a fallback.
    if let Some(accepted) = crate::funnel::addon_output(
        world,
        kinetics,
        offset(pos, FACES[1]),
        side ^ 1,
        &forwarded,
        false,
    ) {
        return ExportResult::Legacy(accepted, false);
    }
    let next = offset(pos, FACES[usize::from(side)]);
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[next], &mut state) || state[0] == content::UNLOADED_STATE {
        return ExportResult::Legacy(0, false);
    }
    // The original pulling funnel remains the first owner of export. For a
    // known ordinary single-stack adjacent Drain or Depot, a failed journal
    // is not permission to use an old insert or eject the same paid stack.
    if count(&item.item) == 1 {
        let chained = super::runtime::is_item_drain(state[0]);
        let depot = !chained
            && crate::states().is_some_and(|states| depot::is_depot(states, state[0]));
        if chained || depot {
            return if previous_pos.is_some_and(|previous_pos| {
                // At the exact outlet only PrevPos changed in this tick.
                // Reconstruct the complete pre-move row for this paid route.
                let mut before_move = forwarded.clone();
                before_move.prev_pos = previous_pos;
                let Ok(previous) = fastnbt::to_value(&before_move) else {
                    return false;
                };
                if chained {
                    settle_chain(world, kinetics, pos, next, &forwarded, &previous, side).is_some()
                } else {
                    settle_depot(world, kinetics, pos, next, &forwarded, &previous, side).is_some()
                }
            }) {
                ExportResult::Committed { chained }
            } else {
                ExportResult::Legacy(0, false)
            };
        }
    }
    if let Some(depot) = kinetics.depots.get_mut(&next) {
        return ExportResult::Legacy(
            depot::try_inserting_from_side(world, next, depot, &forwarded, side),
            false,
        );
    }
    if let Some(drain) = kinetics.item_drains.get_mut(&next) {
        return ExportResult::Legacy(drain.insert(&forwarded, side), true);
    }
    if matches!(kinetics.kind(next), Some(Kind::Belt(_))) {
        let accepted = if belt_inventory::try_inserting_from_side(
            world, kinetics, None, next, &forwarded, side, false,
        ) {
            count(&item.item)
        } else {
            0
        };
        return ExportResult::Legacy(accepted, false);
    }
    if let Some(accepted) = crate::basin::insert(world, next, &forwarded.item, false) {
        return ExportResult::Legacy(accepted, false);
    }
    // When no prior receiver owns the outlet, a known open air cell can
    // publish one exact paid stack. Denial retains the source; never fall back
    // to the independent legacy spawn after a selected journal attempt.
    if count(&item.item) == 1
        && let Some(air) = crate::CONTENT
            .get()
            .and_then(|&content| content.state("minecraft:air"))
        && state[0] == air
    {
        return if previous_pos.is_some_and(|previous_pos| {
            let mut before_move = forwarded.clone();
            before_move.prev_pos = previous_pos;
            let Ok(previous) = fastnbt::to_value(&before_move) else {
                return false;
            };
            settle_ground(world, pos, next, &forwarded, &previous, side, air).is_some()
        }) {
            ExportResult::Committed { chained: false }
        } else {
            ExportResult::Legacy(0, false)
        };
    }
    let (Some(stacks), Some(bytes)) = (STACKS.get(), item.bytes()) else {
        return ExportResult::Legacy(0, false);
    };
    let [x, _, z] = FACES[usize::from(side)].map(f64::from);
    if world.face_sturdy(next, side ^ 1)
        || stacks
            .spawn(
                world,
                position(pos, 1.25, side),
                [x / 8.0, 1.0 / 8.0, z / 8.0],
                &bytes,
            )
            .is_none()
    {
        return ExportResult::Legacy(0, false);
    }
    ExportResult::Legacy(count(&item.item), false)
}

pub fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    if kinetics.item_drains.is_empty() {
        return;
    }
    let (Some(&stacks), Some(&displays)) = (STACKS.get(), DISPLAYS.get()) else {
        return;
    };
    let mut positions: Vec<_> = kinetics.item_drains.keys().copied().collect();
    positions.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
    for pos in positions {
        let Some(mut drain) = kinetics.item_drains.remove(&pos) else {
            continue;
        };
        let mut completed_chain = false;
        if drain.processing_ticks > 0 {
            drain.advance(world, pos);
        } else if let Some(item) = &mut drain.held {
            let next = item.pos + MOVEMENT;
            let previous_pos = (next > 1.0
                && item.pos.to_bits() == 1.0_f32.to_bits()
                && !drain.dirty
                && count(&item.item) == 1)
                .then_some(item.prev_pos);
            item.prev_pos = item.pos;
            if item.pos < 0.5 && next >= 0.5 && emptying(&item.item).is_some() {
                item.pos = 0.5;
                drain.processing_ticks = FILLING_TIME;
                drain.dirty = true;
            } else {
                item.pos = next.min(1.0);
                drain.dirty |= item.pos != item.prev_pos;
                if next > 1.0 {
                    let side = item.in_direction.clamp(2, 5) as u8;
                    match export(world, kinetics, pos, item, side, previous_pos) {
                        ExportResult::Committed { chained } => {
                            remove_display(world, item);
                            drain.held = None;
                            drain.dirty = false;
                            if chained {
                                crate::advancements::award_machine(world, pos, "create:chained_drain");
                            }
                        }
                        ExportResult::Legacy(inserted, into_drain) if inserted > 0 => {
                            let remaining = count(&item.item) - inserted;
                            if remaining == 0 {
                                completed_chain = into_drain;
                                remove_display(world, item);
                                drain.held = None;
                            } else {
                                item.resize(world, remaining);
                            }
                            drain.dirty = true;
                        }
                        ExportResult::Legacy(..) => {}
                    }
                }
            }
        }
        if let Some(item) = &mut drain.held {
            let side = item.in_direction.clamp(2, 5) as u8;
            let display = item_display(
                position(pos, item.pos, side),
                item.angle,
                item.places_block(stacks),
            );
            render_stack(world, displays, item, display);
        }
        if drain.dirty && drain.persist(world, pos, None) && completed_chain {
            crate::advancements::award_machine(world, pos, "create:chained_drain");
        }
        kinetics.item_drains.insert(pos, drain);
    }
}

pub fn event(world: World<'_>, drains: &mut FxHashMap<Pos, ItemDrain>, event: &ContentEvent) {
    let pos = event.position;
    if super::runtime::is_item_drain(event.state) && event.reason != content::UNLOADED {
        if event.reason != content::NEIGHBOR_CHANGED {
            drains
                .entry(pos)
                .or_insert_with(|| ItemDrain::load(world, pos));
        }
        return;
    }
    if event.reason == content::NEIGHBOR_CHANGED {
        return;
    }
    if let Some(drain) = drains.remove(&pos)
        && let Some(held) = drain.held
    {
        remove_display(world, &held);
        if !matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        ) && let (Some(stacks), Some(bytes)) = (STACKS.get(), held.bytes())
        {
            stacks.spawn(world, position(pos, 0.5, 3), [0.0, 0.125, 0.0], &bytes);
        }
    }
}

pub fn use_item_on(
    drains: &mut FxHashMap<Pos, ItemDrain>,
    context: &mut UseBlock<'_>,
) -> BlockUseResult {
    let bytes = context.stack.read();
    let item = bytes
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(bytes).ok());
    let Some((fluid, output)) = item.as_ref().and_then(emptying) else {
        if let Some(bytes) = bytes
            && STACKS
                .get()
                .and_then(|stacks| stacks.info(&bytes))
                .is_some_and(|info| info.block)
        {
            return BlockUseResult::TryEmptyHand;
        }
        let drain = drains
            .entry(context.position)
            .or_insert_with(|| ItemDrain::load(context.world, context.position));
        if let Some(held) = &drain.held {
            if !held.bytes().is_some_and(|bytes| context.give(&bytes)) {
                return BlockUseResult::Fail;
            }
            remove_display(context.world, held);
            drain.held = None;
            drain.processing_ticks = 0;
            drain.dirty = true;
        }
        return BlockUseResult::Success;
    };
    let (world, pos) = (context.world, context.position);
    let Some(mut tank) = load(world, pos) else {
        return BlockUseResult::Fail;
    };
    if tank.fill(&fluid, true) != fluid.amount {
        return BlockUseResult::Success;
    }
    let Ok(output) = fastnbt::to_bytes(&output) else {
        return BlockUseResult::Fail;
    };
    tank.fill(&fluid, false);
    if !smart_tank::save(world, pos, &tank) {
        return BlockUseResult::Fail;
    }
    if !context.creative {
        let exchanged = if context.stack.count() == 1 {
            context.stack.write(&output)
        } else if context.give(&output) {
            context.stack.shrink(1);
            true
        } else {
            false
        };
        if !exchanged {
            tank.drain(&fluid, false);
            smart_tank::save(world, pos, &tank);
            return BlockUseResult::Fail;
        }
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod chain_tests {
    use super::*;

    #[test]
    fn open_air_outlet_retains_the_ordinary_geometry_and_exact_paid_image() {
        let marked = fastnbt::nbt!({
            "id":"minecraft:amethyst_shard","count":1i32,
            "components":{"minecraft:custom_data":{"DrainGround":1002i32}}
        });
        let mut item = TransportedItemStack::new(marked.clone());
        item.pos = 1.0;
        item.prev_pos = 0.875;
        item.in_direction = 3;
        let previous = fastnbt::to_value(&item).unwrap();
        let mut fields = HashMap::from([
            ("HeldItem".to_owned(), previous.clone()),
            ("ProcessingTicks".to_owned(), Value::Int(0)),
            ("Unrelated".to_owned(), Value::Int(14)),
        ]);
        let before = fastnbt::to_bytes(&fields).unwrap();
        item.prev_pos = item.pos;
        let after = prepare_chain_departure(&before, &previous, &item).unwrap();
        fields.remove("HeldItem");
        assert_eq!(fastnbt::from_bytes::<HashMap<String, Value>>(&after).unwrap(), fields);
        assert_eq!(fastnbt::from_bytes::<Value>(&item.bytes().unwrap()).unwrap(), marked);
        let pos = Pos { x: 5, y: 150, z: 9 };
        assert_eq!(position(pos, 1.25, 3), [5.5, 150.9375, 10.25]);
        assert_eq!(ground_motion(2), [0.0, 0.125, -0.125]);
        assert_eq!(ground_motion(3), [0.0, 0.125, 0.125]);
        assert_eq!(ground_motion(4), [-0.125, 0.125, 0.0]);
        assert_eq!(ground_motion(5), [0.125, 0.125, 0.0]);
    }

    #[test]
    fn ordinary_chain_prepares_exact_departure_and_copied_transport() {
        let marked = fastnbt::nbt!({
            "id":"minecraft:amethyst_shard","count":1i32,
            "components":{"minecraft:custom_data":{"DrainChain":981i32}}
        });
        let mut item = TransportedItemStack::new(marked.clone());
        item.pos = 1.0;
        item.prev_pos = 0.875;
        item.offset = 0.03;
        item.prev_offset = 0.025;
        item.angle = 37;
        item.in_direction = 3;
        let previous = fastnbt::to_value(&item).unwrap();
        let mut source = HashMap::from([
            ("HeldItem".to_owned(), previous.clone()),
            ("ProcessingTicks".to_owned(), Value::Int(0)),
            ("Unrelated".to_owned(), Value::Int(7)),
        ]);
        let source_before = fastnbt::to_bytes(&source).unwrap();
        item.prev_pos = item.pos;
        let source_after = prepare_chain_departure(&source_before, &previous, &item).unwrap();
        source.remove("HeldItem");
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&source_after).unwrap(),
            source
        );
        assert!(prepare_chain_departure(&source_after, &previous, &item).is_none());
        let mut wrong = item.clone();
        wrong.in_direction = 4;
        assert!(prepare_chain_departure(&source_before, &previous, &wrong).is_none());

        // A blocked outlet does not save its interpolation-only PrevPos
        // change. The same complete paid transport still qualifies next tick.
        let blocked_previous = fastnbt::to_value(&item).unwrap();
        assert!(prepare_chain_departure(&source_before, &blocked_previous, &item).is_some());
        let mut wrong_previous = item.clone();
        wrong_previous.angle += 1;
        let wrong_previous = fastnbt::to_value(&wrong_previous).unwrap();
        assert!(!same_chain_row(&previous, &wrong_previous));

        let target_fields = HashMap::from([
            ("ProcessingTicks".to_owned(), Value::Int(0)),
            ("Unrelated".to_owned(), Value::Int(8)),
        ]);
        let target = moddedmc_api::content::EntitySnapshot {
            state: 8,
            incarnation: 9,
            nbt: fastnbt::to_bytes(&target_fields).unwrap(),
        };
        let drain = ItemDrain::default();
        // This isolated unit does not initialize the native stack registry.
        // Supply the known capacity to the same detached planner.
        assert!(
            drain
                .prepare_arrival_with_limit(&target, 3, || item.clone(), |_| 0)
                .is_none()
        );
        let (accepted, target_after, next) = drain
            .prepare_arrival_with_limit(&target, 3, || item.clone(), |_| 64)
            .unwrap();
        assert_eq!(accepted, 1);
        assert!(!next.dirty);
        let received = next.held.as_ref().unwrap();
        assert_eq!(received.item, marked);
        assert_eq!(received.angle, 37);
        assert_eq!(received.in_direction, 3);
        assert_eq!(received.pos.to_bits(), 0.0_f32.to_bits());
        assert_eq!(received.prev_pos.to_bits(), 0.0_f32.to_bits());
        assert_eq!(received.offset.to_bits(), item.offset.to_bits());
        assert_eq!(received.prev_offset.to_bits(), item.offset.to_bits());
        let mut expected = target_fields;
        next.store_held(&mut expected).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&target_after).unwrap(),
            expected
        );
        assert!(
            next.prepare_arrival_with_limit(
                &target,
                3,
                || panic!("occupied target must not copy input"),
                |_| panic!("occupied target must not inspect capacity"),
            )
            .is_none()
        );
    }
}
