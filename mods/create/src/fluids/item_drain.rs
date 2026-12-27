//! Create 6.0.10 ItemDrainBlock and its transported item.

use rustc_hash::FxHashMap;
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, ShapeBox, State, World},
    entities::{ENTITY_ALIVE, Entity},
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit},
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
        let limit = if emptying(&item.item).is_some() {
            1
        } else {
            item.max_count()
        };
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

    // Retire the exact saved held stack before giving it to a player.
    // A dirty live arrival is not an admitted durable pickup source.
    fn pickup_image(&self, bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        if self.dirty {
            return None;
        }
        let mut data: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
        let held: TransportedItemStack = fastnbt::from_value(data.get("HeldItem")?).ok()?;
        if held.item != self.held.as_ref()?.item {
            return None;
        }
        let ticks = match data.get("ProcessingTicks") {
            None => 0,
            Some(Value::Int(ticks)) if (0..=FILLING_TIME).contains(ticks) => *ticks,
            _ => return None,
        };
        if ticks != self.processing_ticks {
            return None;
        }
        let stack = held.bytes()?;
        data.remove("HeldItem");
        data.insert("ProcessingTicks".to_owned(), Value::Int(0));
        Some((stack, fastnbt::to_bytes(&data).ok()?))
    }

    fn take_player_stack(&mut self, context: &UseBlock<'_>, player: Entity<'_>) -> Option<()> {
        let world = context.world;
        let pos = context.position;
        let expected = world.entity_snapshot(pos)?;
        if expected.state != context.state || !super::runtime::is_item_drain(expected.state) {
            return None;
        }
        let (stack, replacement) = self.pickup_image(&expected.nbt)?;
        if !player_transactions::require_durable_block_overflow_give()
            .ok()?
            .give_block(
                world,
                player,
                &stack,
                BlockEntityEdit {
                    position: pos,
                    expected: &expected,
                    replacement: &replacement,
                },
            )
        {
            return None;
        }
        if let Some(held) = self.held.take() {
            remove_display(world, &held);
        }
        self.processing_ticks = 0;
        self.dirty = false;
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
        let accepted = next.insert(&TransportedItemStack::new(item.clone()), direction);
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

fn export(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
    side: u8,
) -> (i32, bool) {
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
        return (accepted, false);
    }
    let next = offset(pos, FACES[usize::from(side)]);
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[next], &mut state) || state[0] == content::UNLOADED_STATE {
        return (0, false);
    }
    if let Some(depot) = kinetics.depots.get_mut(&next) {
        return (
            depot::try_inserting_from_side(world, next, depot, &forwarded, side),
            false,
        );
    }
    if let Some(drain) = kinetics.item_drains.get_mut(&next) {
        return (drain.insert(&forwarded, side), true);
    }
    if matches!(kinetics.kind(next), Some(Kind::Belt(_))) {
        let accepted = if belt_inventory::try_inserting_from_side(
            world, kinetics, None, next, &forwarded, side, false,
        ) {
            count(&item.item)
        } else {
            0
        };
        return (accepted, false);
    }
    if let Some(accepted) = crate::basin::insert(world, next, &forwarded.item, false) {
        return (accepted, false);
    }
    let (Some(stacks), Some(bytes)) = (STACKS.get(), item.bytes()) else {
        return (0, false);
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
        return (0, false);
    }
    (count(&item.item), false)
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
            item.prev_pos = item.pos;
            let next = item.pos + MOVEMENT;
            if item.pos < 0.5 && next >= 0.5 && emptying(&item.item).is_some() {
                item.pos = 0.5;
                drain.processing_ticks = FILLING_TIME;
                drain.dirty = true;
            } else {
                item.pos = next.min(1.0);
                drain.dirty |= item.pos != item.prev_pos;
                if next > 1.0 {
                    let side = item.in_direction.clamp(2, 5) as u8;
                    let (inserted, into_drain) = export(world, kinetics, pos, item, side);
                    if inserted > 0 {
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

enum FillImage {
    Full,
    Changed(Vec<u8>),
}

// Full saved entity image: retain even fields unrelated to this tank or a
// transported stack. Refusal never publishes a partial fill.
fn filled_image(bytes: &[u8], fluid: &FluidStack) -> Option<FillImage> {
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let mut tank = smart_tank::load(&data, CAPACITY)?;
    if fluid.amount == 0 {
        return None;
    }
    if tank.fill(fluid, true) != fluid.amount {
        return Some(FillImage::Full);
    }
    if tank.fill(fluid, false) != fluid.amount || !smart_tank::store(&mut data, &tank) {
        return None;
    }
    Some(FillImage::Changed(fastnbt::to_bytes(&data).ok()?))
}

fn settle_direct_container(
    context: &UseBlock<'_>,
    expected_hand: &[u8],
    output: &Value,
    fluid: &FluidStack,
) -> BlockUseResult {
    let Some(expected) = context.world.entity_snapshot(context.position) else {
        return BlockUseResult::Fail;
    };
    if expected.state != context.state || !super::runtime::is_item_drain(expected.state) {
        return BlockUseResult::Fail;
    }
    let Some(image) = filled_image(&expected.nbt, fluid) else {
        return BlockUseResult::Fail;
    };
    let FillImage::Changed(replacement) = image else {
        return BlockUseResult::Success;
    };
    let Ok(output) = fastnbt::to_bytes(output) else {
        return BlockUseResult::Fail;
    };
    if context.compare_hand_block(expected_hand, &output, &expected, &replacement) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn block_item(bytes: &[u8]) -> bool {
    STACKS
        .get()
        .and_then(|stacks| stacks.info(bytes))
        .is_some_and(|info| info.block)
}

// None means the existing block-item fallback, not a failed durable pickup.
fn pickup_empty_main(
    drain: &mut ItemDrain,
    context: &UseBlock<'_>,
    player: Entity<'_>,
) -> Option<BlockUseResult> {
    // The main-hand pass reaches real normal_use without the borrowed
    // hand copy that cannot authorize a durable inventory give.
    if context.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let Some(inventory) = player_transactions::require_archive_transfers()
        .ok()
        .and_then(|api| api.snapshot(player))
    else {
        return Some(BlockUseResult::Consume);
    };
    let Some(selected) = inventory.slots.get(usize::from(inventory.selected)) else {
        return Some(BlockUseResult::Consume);
    };
    if selected.is_empty() {
        return Some(
            if drain.held.is_some() && drain.take_player_stack(context, player).is_none() {
                BlockUseResult::Consume
            } else {
                BlockUseResult::Success
            },
        );
    }
    // Preserve the ordinary block-item pass through normal_use.
    // An unexpected nonempty hand is not proof of an empty slot.
    (!block_item(selected)).then_some(BlockUseResult::Consume)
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
        if bytes.as_deref().is_some_and(block_item) {
            return BlockUseResult::TryEmptyHand;
        }
        let drain = drains
            .entry(context.position)
            .or_insert_with(|| ItemDrain::load(context.world, context.position));
        if context.main_hand
            && !context.creative
            && let Some(player) = context.player
            && !player.is_simulated_player()
            && bytes.is_none()
            && let Some(result) = pickup_empty_main(drain, context, player)
        {
            return result;
        }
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
    // The native compare can atomically publish a genuine changed one-item
    // hand and complete tank image. Other existing container paths (including
    // same-ID outputs, stacked inputs and creative actors) stay unchanged.
    if context.with_item
        && context.main_hand
        && !context.creative
        && context
            .player
            .is_some_and(|player| !player.is_simulated_player())
        && context.stack.count() == 1
        && fluid.amount != 0
        && let Some(expected) = bytes.as_deref()
        && let (Some(input_id), Some(output_id)) = (item.as_ref().and_then(item_id), item_id(&output))
        && input_id != output_id
    {
        return settle_direct_container(context, expected, &output, &fluid);
    }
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
mod tests {
    use super::{FillImage, FluidStack, ItemDrain, TransportedItemStack, Value, filled_image};
    use std::collections::HashMap;

    fn saved_fields(amount: i32) -> HashMap<String, Value> {
        let Value::Compound(fields) = fastnbt::nbt!({
            "id": "create:item_drain",
            "x": 4i32, "y": 152i32, "z": 10i32,
            "future_metadata": 91i32,
            "Tanks": [{
                "TankContent": {"Fluid": {"id": "minecraft:water", "amount": amount}},
                "future_segment": 92i32
            }]
        }) else {
            panic!("saved fields");
        };
        fields
    }

    fn marked_item(mark: i32) -> Value {
        fastnbt::nbt!({
            "id": "minecraft:prismarine_shard", "count": 1i32,
            "components": {"minecraft:custom_data": {"DrainMark": mark}}
        })
    }

    #[test]
    fn direct_fill_changes_only_complete_tank_content() {
        let held = TransportedItemStack::new(marked_item(93));
        let drain = ItemDrain {
            held: Some(held),
            processing_ticks: 5,
            dirty: false,
        };
        let mut before = saved_fields(1200);
        drain.store_held(&mut before).unwrap();
        let bytes = fastnbt::to_bytes(&before).unwrap();
        let fluid = FluidStack {
            id: "minecraft:water".to_owned(),
            amount: 250,
            components: None,
        };
        let Some(FillImage::Changed(after)) = filled_image(&bytes, &fluid) else {
            panic!("complete fill");
        };
        let mut expected = saved_fields(1450);
        drain.store_held(&mut expected).unwrap();
        assert_eq!(fastnbt::from_bytes::<HashMap<String, Value>>(&after).unwrap(), expected);

        assert!(matches!(filled_image(&after, &fluid), Some(FillImage::Full)));
        assert!(filled_image(b"invalid", &fluid).is_none());
        let wrong = FluidStack {
            id: "minecraft:lava".to_owned(),
            ..fluid
        };
        assert!(matches!(filled_image(&bytes, &wrong), Some(FillImage::Full)));
    }

    #[test]
    fn pickup_retires_only_the_matching_clean_saved_item() {
        let marked = marked_item(93);
        let mut drain = ItemDrain {
            held: Some(TransportedItemStack::new(marked.clone())),
            processing_ticks: 5,
            dirty: false,
        };
        let init = saved_fields(125);
        let mut before = init.clone();
        drain.store_held(&mut before).unwrap();
        let bytes = fastnbt::to_bytes(&before).unwrap();
        let (paid, after) = drain.pickup_image(&bytes).unwrap();
        assert_eq!(fastnbt::from_bytes::<Value>(&paid).unwrap(), marked);
        let mut expected = init;
        expected.insert("ProcessingTicks".into(), Value::Int(0));
        assert_eq!(fastnbt::from_bytes::<HashMap<String, Value>>(&after).unwrap(), expected);
        assert!(drain.pickup_image(&after).is_none());

        before.insert("ProcessingTicks".into(), Value::Int(21));
        assert!(drain.pickup_image(&fastnbt::to_bytes(&before).unwrap()).is_none());
        before.insert("ProcessingTicks".into(), Value::Int(4));
        assert!(drain.pickup_image(&fastnbt::to_bytes(&before).unwrap()).is_none());
        drain.held.as_mut().unwrap().item = marked_item(94);
        assert!(drain.pickup_image(&bytes).is_none());
        drain.held.as_mut().unwrap().item = marked;
        drain.dirty = true;
        assert!(drain.pickup_image(&bytes).is_none());
    }
}
