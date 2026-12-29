//! Create 6.0.10's DepotBlock, DepotBlockEntity and DepotBehaviour.

use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, ShapeBox, State, World},
    effects::{SOUND_BLOCKS, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    interaction::{BlockUseResult, UseBlock},
    mobs,
    multi_entity_cas::{self, Participant},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};
use serde::{Deserialize, Serialize};

use crate::{
    DISPLAYS, EFFECTS, STACKS, STONE, StateIds,
    belt_inventory::{
        TransportedItemStack, count, item_display, next_int, remove_display, render_stack,
        with_count,
    },
    fan::{self, FanProcessingType},
    kinetics::{FACES, Kinetics, face_axis},
    press,
    processing_recipes::{self, ProcessingResult, RecipeBook},
};

pub const ID: &str = "create:depot";
const UP: u8 = 1;
const DOWN: u8 = 0;
const SURFACE: f64 = 13.0 / 16.0;
const OUTPUT_SLOTS: u8 = {
    let width = crate::release_layouts::DEPOT_OUTPUT_SLOTS;
    assert!(width <= u8::MAX as usize);
    width.to_le_bytes()[0]
};

fn depot_state_properties() -> [&'static str; 2] {
    crate::release_block_defaults::DEPOT_NATIVE_VARIANTS.map(|(_, properties)| properties)
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let states = depot_state_properties().map(|properties| State {
        properties,
        model: "create:block/depot/block",
        physical: STONE,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[ShapeBox {
            min: [0, 0, 0],
            max: [16, 13, 16],
        }],
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Depot",
            entity: ID,
            item_model: "create:item/depot",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub fn is_depot(states: &StateIds, id: u32) -> bool {
    states.by_id.get(&id).is_some_and(|state| state.block == ID)
}

#[derive(Default)]
pub struct DepotBehaviour {
    held_item: Option<TransportedItemStack>,
    processing_output_buffer: BTreeMap<u8, TransportedItemStack>,
    dirty: bool,
    saved_signal: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DepotData {
    #[serde(skip_serializing_if = "Option::is_none")]
    held_item: Option<TransportedItemStack>,
    #[serde(default)]
    output_buffer: OutputBufferData,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OutputBufferData {
    size: i32,
    items: Vec<Value>,
}

impl Default for OutputBufferData {
    fn default() -> Self {
        Self {
            size: i32::from(OUTPUT_SLOTS),
            items: Vec::new(),
        }
    }
}

impl DepotBehaviour {
    pub(crate) fn has_fan_processable_item(&self) -> bool {
        self.held_item
            .as_ref()
            .is_some_and(|item| 0.5 - item.pos <= 0.51)
    }

    pub(crate) fn fan_process(
        &mut self,
        world: World<'_>,
        pos: Pos,
        kind: &FanProcessingType,
        recipes: &RecipeBook,
        catalyst: &impl Fn() -> Option<crate::addon_fan::Catalyst>,
    ) {
        let Some(item) = &mut self.held_item else {
            return;
        };
        if 0.5 - item.pos > 0.51 {
            return;
        }
        let old = item.fan_processing.clone();
        let products = fan::process_transported(kind, recipes, catalyst, item);
        self.dirty |= old != item.fan_processing;
        let Some(products) = products else { return };
        if matches!(products.as_slice(), [product] if *product == item.item) {
            return;
        }
        remove_display(world, item);
        let mut products = products.into_iter();
        self.held_item = products.next().map(|product| {
            let mut output = item.similar(product);
            output.pos = 0.5;
            output.prev_pos = 0.5;
            output
        });
        for product in products {
            if let Some(extra) = self.insert_output(world, product) {
                spill(world, pos, &extra);
            }
        }
    }

    fn load(world: World<'_>, pos: Pos) -> Self {
        world
            .entity(pos)
            .as_deref()
            .and_then(Self::decode)
            .unwrap_or_default()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let saved: DepotData = fastnbt::from_bytes(bytes).ok()?;
        let outputs = saved
            .output_buffer
            .items
            .into_iter()
            .filter_map(|mut item| {
                let Value::Compound(data) = &mut item else {
                    return None;
                };
                let Some(Value::Int(slot)) = data.remove("Slot") else {
                    return None;
                };
                let slot = u8::try_from(slot)
                    .ok()
                    .filter(|slot| *slot < OUTPUT_SLOTS)?;
                (count(&item) > 0).then(|| (slot, TransportedItemStack::new(item)))
            });
        let mut depot = Self {
            held_item: saved.held_item.filter(|item| !item.is_empty()),
            processing_output_buffer: outputs.collect(),
            ..Self::default()
        };
        depot.saved_signal = depot.get_analog_output_signal();
        Some(depot)
    }

    fn save(&self) -> Result<Vec<u8>, fastnbt::error::Error> {
        let items = self
            .processing_output_buffer
            .iter()
            .filter_map(|(slot, stack)| {
                let Value::Compound(mut item) = stack.item.clone() else {
                    return None;
                };
                item.insert("Slot".into(), Value::Int(i32::from(*slot)));
                Some(Value::Compound(item))
            });
        fastnbt::to_bytes(&DepotData {
            held_item: self.held_item.clone(),
            output_buffer: OutputBufferData {
                items: items.collect(),
                ..OutputBufferData::default()
            },
        })
    }

    pub fn is_occupied(&self) -> bool {
        self.held_item.as_ref().is_some_and(|item| !item.is_empty())
            || !self.processing_output_buffer.is_empty()
    }

    pub(crate) fn capture_mounted(&self) -> Option<HashMap<String, Value>> {
        fastnbt::from_bytes(&self.save().ok()?).ok()
    }

    pub(crate) fn stock_slots(
        &self,
    ) -> (
        Option<&TransportedItemStack>,
        impl Iterator<Item = &TransportedItemStack>,
        usize,
    ) {
        (
            self.held_item.as_ref(),
            self.processing_output_buffer.values(),
            usize::from(OUTPUT_SLOTS),
        )
    }

    fn get_analog_output_signal(&self) -> u8 {
        let held_count = self.held_item.as_ref().map_or(0, |held| count(&held.item));
        let output_count: i32 = self
            .processing_output_buffer
            .values()
            .map(|slot| count(&slot.item))
            .sum();
        let max = self
            .held_item
            .as_ref()
            .and_then(|held| STACKS.get()?.info(&held.bytes()?))
            .map_or(64, |info| {
                if info.max_count == 0 {
                    64
                } else {
                    info.max_count
                }
            });
        let fill = (held_count + output_count) as f32 / max as f32;
        ((fill * 14.0).floor() as i32 + i32::from(fill > 0.0)).clamp(0, 15) as u8
    }

    /// DirectBeltInputBehaviour sets the animation origin before passing it to insert.
    fn insert_from_side(&mut self, stack: &TransportedItemStack, side: u8, max: i32) -> i32 {
        if self.is_occupied() {
            return 0;
        }
        let offered = count(&stack.item);
        let inserted = offered.min(max);
        if inserted <= 0 {
            return 0;
        }
        let mut stack = stack.clone();
        stack.pos = if face_axis(side) == 1 { 0.5 } else { 0.0 };
        stack.prev_pos = stack.pos;
        stack.prev_offset = stack.offset;
        stack.in_direction = i32::from(side);
        stack.locked = false;
        stack.locked_externally = false;
        if offered != inserted {
            stack.item = with_count(&stack.item, inserted);
            stack.clear_display();
        }
        self.held_item = Some(stack);
        self.dirty = true;
        inserted
    }

    /// `DepotItemHandler.insertItem` starts with a fresh transported stack.
    pub fn insert_item(
        &mut self,
        world: World<'_>,
        pos: Pos,
        stack: &TransportedItemStack,
        simulate: bool,
    ) -> i32 {
        if self.is_occupied() {
            return 0;
        }
        let max = stack.max_count();
        let accepted = count(&stack.item).min(max);
        if accepted > 0 && !simulate {
            let mut item = TransportedItemStack::new(with_count(&stack.item, accepted));
            item.pos = 0.0;
            self.held_item = Some(item);
            self.dirty = true;
            play_insert(world, pos, UP);
        }
        accepted
    }

    /// `ItemHelper.extract` from the held slot and then compatible output slots.
    pub fn extract_items(
        &mut self,
        world: World<'_>,
        limit: i32,
        simulate: bool,
        accepts: Option<&dyn Fn(&Value) -> bool>,
    ) -> Option<Value> {
        let mut result = None;
        if let Some(item) = &mut self.held_item
            && accepts.is_none_or(|test| test(&item.item))
            && extract_matching(world, item, &mut result, limit, simulate)
        {
            self.held_item = None;
        }
        self.processing_output_buffer.retain(|_, item| {
            !accepts.is_none_or(|test| test(&item.item))
                || !extract_matching(world, item, &mut result, limit, simulate)
        });
        self.dirty |= !simulate && result.is_some();
        result
    }

    pub(crate) fn take_centered(
        &mut self,
        world: World<'_>,
        pos: Pos,
        receiver: Participant<'_>,
    ) -> Option<()> {
        let expected = world.entity_snapshot(pos)?;
        if self.dirty || !is_depot(crate::states()?, expected.state) {
            return None;
        }
        let Value::Compound(mut saved) = fastnbt::from_bytes(&expected.nbt).ok()? else {
            return None;
        };
        let held: TransportedItemStack = fastnbt::from_value(saved.get("HeldItem")?).ok()?;
        if held.item != self.held_item.as_ref()?.item {
            return None;
        }
        // Only the transported display slot participates, not the output buffer.
        saved.remove("HeldItem");
        let replacement = fastnbt::to_bytes(&saved).ok()?;
        let source = Participant {
            position: pos,
            expected: &expected,
            replacement: &replacement,
        };
        if !multi_entity_cas::require()
            .ok()?
            .compare(world, &[source, receiver])
        {
            return None;
        }
        if let Some(item) = self.held_item.take() {
            remove_display(world, &item);
        }
        self.saved(world, pos);
        Some(())
    }

    /// `DepotBehaviour.handleBeltFunnelOutput`: output slots first, then the held item.
    pub fn export_to_funnel(
        &mut self,
        world: World<'_>,
        mut insert: impl FnMut(&TransportedItemStack) -> i32,
    ) {
        let Some(held) = &mut self.held_item else {
            return;
        };
        if 0.5 - held.pos >= 1.0 / 16.0 {
            return;
        }
        let mut sent = false;
        self.processing_output_buffer.retain(|_, item| {
            if sent {
                return true;
            }
            let (changed, keep) = export_item(world, item, &mut insert);
            sent = changed;
            keep
        });
        if !sent {
            let (changed, keep) = export_item(world, held, &mut insert);
            sent = changed;
            if !keep {
                self.held_item = None;
            }
        }
        self.dirty |= sent;
    }

    fn remove(self, world: World<'_>, pos: Pos, drop: bool) {
        for stack in self
            .held_item
            .into_iter()
            .chain(self.processing_output_buffer.into_values())
        {
            remove_display(world, &stack);
            if drop && let (Some(&stacks), Some(bytes)) = (STACKS.get(), stack.bytes()) {
                stacks.spawn(world, center(pos, 1.0), [0.0; 3], &bytes);
            }
        }
    }
}

pub(crate) fn mounted_stack(tag: &HashMap<String, Value>) -> Option<TransportedItemStack> {
    fastnbt::from_value(tag.get("HeldItem")?).ok()
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MountedDisplay {
    saved: Option<Value>,
    item: Option<TransportedItemStack>,
}

impl MountedDisplay {
    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        saved: Option<&Value>,
        local: [i32; 3],
        interpolation: i32,
        transform: impl FnOnce(moddedmc_api::stacks::ItemDisplay) -> moddedmc_api::stacks::ItemDisplay,
    ) {
        if self.saved.as_ref() != saved {
            self.clear(world);
            self.saved = saved.cloned();
            self.item = saved.and_then(|tag| fastnbt::from_value(tag).ok());
        }
        if let (Some(item), Some(&stacks), Some(&displays)) =
            (&mut self.item, STACKS.get(), DISPLAYS.get())
        {
            let [x, y, z] = local.map(f64::from);
            let mut pose = item_display(
                [x + 0.5, y + 15.0 / 16.0, z + 0.5],
                item.angle,
                item.places_block(stacks),
            );
            pose.interpolation = interpolation;
            render_stack(world, displays, item, transform(pose));
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        if let Some(item) = self.item.take() {
            remove_display(world, &item);
        }
        self.saved = None;
    }
}

pub(crate) fn insert_mounted(
    tag: &mut HashMap<String, Value>,
    item: &Value,
    max: i32,
    remaining: i32,
    merge: bool,
    simulate: bool,
) -> i32 {
    let stored = mounted_stack(tag);
    if merge != stored.is_some()
        || stored
            .as_ref()
            .is_some_and(|stack| !crate::filtering::same_item(&stack.item, item, true))
    {
        return remaining;
    }
    let before = stored.as_ref().map_or(0, |stack| count(&stack.item));
    let inserted = remaining.min(max.saturating_sub(before).max(0));
    if inserted == 0 {
        return remaining;
    }
    if simulate {
        return remaining - inserted;
    }
    let merged = with_count(item, before + inserted);
    let stack = if let Some(mut stack) = stored {
        stack.item = merged;
        stack
    } else {
        TransportedItemStack::new(merged)
    };
    let Ok(data) = fastnbt::to_value(&stack) else {
        return remaining;
    };
    tag.insert("HeldItem".into(), data);
    remaining - inserted
}

pub(crate) fn take_mounted(
    tag: &mut HashMap<String, Value>,
    limit: i32,
    simulate: bool,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let mut stack = mounted_stack(tag)?;
    if !accepts(&stack.item) {
        return None;
    }
    let before = count(&stack.item);
    let amount = before.min(limit);
    if amount <= 0 {
        return None;
    }
    let taken = with_count(&stack.item, amount);
    if !simulate {
        if before == amount {
            tag.remove("HeldItem");
        } else {
            stack.item = with_count(&stack.item, before - amount);
            tag.insert("HeldItem".into(), fastnbt::to_value(&stack).ok()?);
        }
    }
    Some(taken)
}

fn extract_matching(
    world: World<'_>,
    stack: &mut TransportedItemStack,
    result: &mut Option<Value>,
    limit: i32,
    simulate: bool,
) -> bool {
    let total = result.as_ref().map_or(0, count);
    let amount = count(&stack.item);
    let max = stack.max_count();
    let taken = (limit.min(max) - total).min(amount);
    if taken <= 0
        || result
            .as_ref()
            .is_some_and(|result| with_count(result, 1) != with_count(&stack.item, 1))
    {
        return false;
    }
    *result = Some(with_count(&stack.item, total + taken));
    if simulate {
        return false;
    }
    if taken == amount {
        remove_display(world, stack);
        true
    } else {
        stack.resize(world, amount - taken);
        false
    }
}

fn export_item(
    world: World<'_>,
    item: &mut TransportedItemStack,
    insert: &mut impl FnMut(&TransportedItemStack) -> i32,
) -> (bool, bool) {
    let sent = insert(item);
    if sent <= 0 {
        return (false, true);
    }
    let rest = count(&item.item) - sent;
    if rest == 0 {
        remove_display(world, item);
        (true, false)
    } else {
        item.resize(world, rest);
        (true, true)
    }
}

pub fn event(
    world: World<'_>,
    depots: &mut FxHashMap<Pos, DepotBehaviour>,
    states: &StateIds,
    event: &ContentEvent,
) {
    let pos = event.position;
    let after = is_depot(states, event.state);
    match event.reason {
        content::LOADED | content::MOVED_STATE_CHANGED if after => {
            depots
                .entry(pos)
                .or_insert_with(|| DepotBehaviour::load(world, pos));
        }
        content::UNLOADED | content::MOVED_STATE_CHANGED => detach_moved(world, pos, depots),
        content::LOADED | content::NEIGHBOR_CHANGED => {}
        _ if after => {
            depots.entry(pos).or_insert_with(|| DepotBehaviour {
                dirty: true,
                ..DepotBehaviour::default()
            });
        }
        _ if is_depot(states, event.previous) => {
            if let Some(depot) = depots.remove(&pos) {
                depot.remove(world, pos, true);
            }
        }
        _ => {}
    }
}

pub(crate) fn detach_moved(
    world: World<'_>,
    pos: Pos,
    depots: &mut FxHashMap<Pos, DepotBehaviour>,
) {
    if let Some(depot) = depots.remove(&pos) {
        depot.remove(world, pos, false);
    }
}

pub(crate) fn drop_mounted(world: World<'_>, pos: Pos, tag: &HashMap<String, Value>) {
    if let Some(depot) = fastnbt::to_bytes(tag)
        .ok()
        .and_then(|bytes| DepotBehaviour::decode(&bytes))
    {
        depot.remove(world, pos, true);
    }
}
pub fn try_inserting_from_side(
    world: World<'_>,
    pos: Pos,
    depot: &mut DepotBehaviour,
    item: &TransportedItemStack,
    side: u8,
) -> i32 {
    offer_from_side(world, pos, depot, item, side, false)
}

pub(crate) fn offer_from_side(
    world: World<'_>,
    pos: Pos,
    depot: &mut DepotBehaviour,
    item: &TransportedItemStack,
    side: u8,
    simulate: bool,
) -> i32 {
    if depot.is_occupied() {
        return 0;
    }
    let max = item.max_count();
    if simulate {
        return count(&item.item).min(max);
    }
    let inserted = depot.insert_from_side(item, side, max);
    if inserted > 0 {
        play_insert(world, pos, side);
    }
    inserted
}

fn play_insert(world: World<'_>, pos: Pos, side: u8) {
    if let Some(&effects) = EFFECTS.get() {
        let (sound, volume, pitch) = if face_axis(side) == 1 {
            ("minecraft:entity.item_frame.add_item", 0.25, 1.25)
        } else {
            ("minecraft:block.sand.break", 0.125, 1.5)
        };
        effects.play_sound(world, center(pos, 0.5), sound, SOUND_BLOCKS, volume, pitch);
    }
}

/// The ordinary real Survival hand only. A missing inventory/simulation
/// service is not an admission to the older non-durable hand mutation.
fn ordinary_hand_slot(context: &UseBlock<'_>, player: Entity<'_>) -> Option<Option<u32>> {
    if !context.main_hand || context.creative || context.sneaking || !player.may_build() {
        return Some(None);
    }
    let entities = entities::require().ok()?;
    entities
        .require_extension(EntitiesExtension::PlayerInventory)
        .ok()?;
    entities
        .require_extension(EntitiesExtension::SimulatedPlayer)
        .ok()?;
    if player.is_simulated_player() || mobs::require().ok()?.game_mode(player)? != 0 {
        return Some(None);
    }
    let selected = player.player_selected_slot().filter(|slot| *slot < 9)?;
    if player.player_inventory_item(40).is_some() {
        return Some(None);
    }
    Some(Some(selected))
}

fn ordinary_held(item: &TransportedItemStack) -> bool {
    !item.locked && !item.locked_externally && item.fan_processing.is_none()
}

/// Keep the complete saved cell image, including native identity, coordinates
/// and unrelated fields. Admit only the exact ordinary held/cache image and
/// empty output buffer; do not decode away unsupported or stale contents.
fn ordinary_saved_fields(
    bytes: &[u8],
    held: Option<&TransportedItemStack>,
) -> Option<HashMap<String, Value>> {
    let fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(output) = fields.get("OutputBuffer")? else {
        return None;
    };
    if fields.contains_key("Incoming")
        || output.get("Size") != Some(&Value::Int(i32::from(OUTPUT_SLOTS)))
        || !matches!(output.get("Items"), Some(Value::List(items)) if items.is_empty())
    {
        return None;
    }
    match (held, fields.get("HeldItem")) {
        (None, None) => {}
        (Some(held), Some(saved))
            if ordinary_held(held) && fastnbt::to_value(held).ok().as_ref() == Some(saved) => {}
        _ => return None,
    }
    Some(fields)
}

// In the released ordinary interaction, the complete held stack is returned
// even when its internal processor lock is set. An external reservation or
// active fan processing still uses the original specialized path.
fn ordinary_pickup_item(item: &TransportedItemStack) -> bool {
    !item.locked_externally && item.fan_processing.is_none()
}

// One physical stack only; require the exact saved role and preserve every
// unrelated field. A buffer slot is represented by its literal saved Slot.
fn ordinary_pickup_saved_fields(
    bytes: &[u8],
    slot: Option<u8>,
    item: &TransportedItemStack,
) -> Option<HashMap<String, Value>> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    if fields.contains_key("Incoming") || !ordinary_pickup_item(item) {
        return None;
    }
    let Value::Compound(output) = fields.get("OutputBuffer")? else {
        return None;
    };
    if output.get("Size") != Some(&Value::Int(i32::from(OUTPUT_SLOTS))) {
        return None;
    }
    if let Some(slot) = slot {
        if slot >= OUTPUT_SLOTS || fields.contains_key("HeldItem") {
            return None;
        }
        let mut expected = item.item.clone();
        let Value::Compound(data) = &mut expected else {
            return None;
        };
        if data
            .insert("Slot".into(), Value::Int(i32::from(slot)))
            .is_some()
            || !matches!(output.get("Items"), Some(Value::List(items)) if matches!(items.as_slice(), [saved] if *saved == expected))
        {
            return None;
        }
        let Value::Compound(output) = fields.get_mut("OutputBuffer")? else {
            return None;
        };
        output.insert("Items".into(), Value::List(Vec::new()));
    } else {
        if !matches!(output.get("Items"), Some(Value::List(items)) if items.is_empty())
            || fastnbt::to_value(item).ok().as_ref() != fields.get("HeldItem")
        {
            return None;
        }
        fields.remove("HeldItem")?;
    }
    Some(fields)
}

impl DepotBehaviour {
    // The release takes the held stack first and then the output bank. A
    // sole saved stack in either role can use the existing single-stack
    // durable give without changing the multi-stack or special interaction.
    fn ordinary_pickup(&self) -> Option<(Option<u8>, &TransportedItemStack)> {
        match (&self.held_item, self.processing_output_buffer.len()) {
            (Some(item), 0) if ordinary_pickup_item(item) => Some((None, item)),
            (None, 1) => {
                let (&slot, item) = self.processing_output_buffer.iter().next()?;
                ordinary_pickup_item(item).then_some((Some(slot), item))
            }
            _ => None,
        }
    }

    fn take_ordinary(&mut self, context: &UseBlock<'_>, player: Entity<'_>) -> Option<()> {
        // An unsaved earlier mutation is not permission to debit a different
        // cell image. Also refuse newly recognized dirty single outputs;
        // never fall back to the non-durable hand give after this refusal.
        if self.dirty {
            return None;
        }
        let (slot, item) = self.ordinary_pickup()?;
        let stack = item.bytes()?;
        let amount = count(&item.item);
        if amount <= 0 || amount > item.max_count() {
            return None;
        }
        let (world, pos) = (context.world, context.position);
        let expected = world
            .entity_snapshot(pos)
            .filter(|cell| cell.state == context.state)?;
        let fields = ordinary_pickup_saved_fields(&expected.nbt, slot, item)?;
        let replacement = fastnbt::to_bytes(&fields).ok()?;
        let block = BlockEntityEdit {
            position: pos,
            expected: &expected,
            replacement: &replacement,
        };
        // This is the existing native empty-hand default callback, outside the
        // staged hand copy. The journal owns the complete give/overflow and cell
        // debit together; the live Depot is changed only after it succeeds.
        if !player_transactions::require_durable_block_overflow_give()
            .ok()?
            .give_block(world, player, &stack, block)
        {
            return None;
        }
        let removed = match slot {
            None => self.held_item.take(),
            Some(slot) => self.processing_output_buffer.remove(&slot),
        };
        if let Some(item) = removed {
            remove_display(world, &item);
        }
        self.saved(world, pos);
        if slot.is_none()
            && let Some(&effects) = EFFECTS.get()
        {
            let pitch = 1.0 + next_int(1 << 24) as f32 / (1 << 24) as f32;
            effects.play_sound(
                world,
                center(pos, 0.5),
                "minecraft:entity.item.pickup",
                SOUND_PLAYERS,
                0.2,
                pitch,
            );
        }
        Some(())
    }

    fn insert_ordinary(
        &mut self,
        context: &UseBlock<'_>,
        player: Entity<'_>,
        slot: u32,
        hand: Value,
    ) -> Option<()> {
        if self.dirty || self.is_occupied() {
            return None;
        }
        let raw = player.player_inventory_stack(slot)?;
        if fastnbt::from_bytes::<Value>(&raw).ok()? != hand {
            return None;
        }
        let mut item = TransportedItemStack::new(hand);
        let amount = count(&item.item);
        if amount <= 0
            || amount > item.max_count()
            || u32::try_from(amount).ok()? != context.stack.count()
        {
            return None;
        }
        let yaw = player.view().map_or(0.0, |view| view.yaw);
        let from = [3, 4, 2, 5][((yaw / 90.0 + 0.5).floor() as i32 & 3) as usize];
        item.in_direction = i32::from(from);
        item.pos = 0.25;
        item.prev_pos = item.pos;
        let (world, pos) = (context.world, context.position);
        let expected = world
            .entity_snapshot(pos)
            .filter(|cell| cell.state == context.state)?;
        let mut fields = ordinary_saved_fields(&expected.nbt, None)?;
        fields.insert("HeldItem".into(), fastnbt::to_value(&item).ok()?);
        let replacement = fastnbt::to_bytes(&fields).ok()?;
        // Existing player/cell CAS mirrors the committed selected hand, so
        // native use cannot overwrite the paid slot from its borrowed copy.
        if !multi_entity_cas::require_player().ok()?.compare_player(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: &raw,
                replacement: &[],
            }],
            &[Participant {
                position: pos,
                expected: &expected,
                replacement: &replacement,
            }],
            None,
        ) {
            return None;
        }
        self.held_item = Some(item);
        self.saved(world, pos);
        play_insert(world, pos, from);
        Some(())
    }

    fn ordinary_hand_exchange(
        &mut self,
        context: &UseBlock<'_>,
        player: Entity<'_>,
    ) -> Option<BlockUseResult> {
        let raw = context.stack.read();
        let taking = raw.is_none() && self.ordinary_pickup().is_some();
        let inserting = context.with_item
            && raw.is_some()
            && self.held_item.is_none()
            && self.processing_output_buffer.is_empty();
        if !taking && !inserting {
            return None;
        }
        let hand = if inserting {
            let Some(hand) = raw
                .as_deref()
                .and_then(|bytes| fastnbt::from_bytes::<Value>(bytes).ok())
            else {
                return Some(BlockUseResult::Fail);
            };
            if crate::processing_recipes::item_id(&hand) == Some("create:mechanical_arm") {
                return None;
            }
            Some(hand)
        } else {
            None
        };
        let slot = match ordinary_hand_slot(context, player) {
            Some(Some(slot)) => slot,
            Some(None) => return None,
            None => return Some(BlockUseResult::Fail),
        };
        if taking {
            if !context.with_item || player.player_inventory_item(slot).is_some() {
                return Some(BlockUseResult::Fail);
            }
            // The main hand was actually empty. Route only to the dedicated
            // ordinary default callback, outside the borrowed/staged hand.
            return Some(BlockUseResult::TryEmptyHand);
        }
        let Some(hand) = hand else {
            return Some(BlockUseResult::Fail);
        };
        let committed = self.insert_ordinary(context, player, slot, hand);
        Some(if committed.is_some() {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        })
    }
}

/// Native default block interaction, never the older held/output/swap path.
/// The staged ordinary item callback requested this only for a real empty
/// main hand; recheck that live hand and source before the durable give.
pub(crate) fn use_ordinary_empty(
    depots: &mut FxHashMap<Pos, DepotBehaviour>,
    context: &UseBlock<'_>,
) -> BlockUseResult {
    if context.with_item || context.face != UP || context.stack.read().is_some() {
        return BlockUseResult::Pass;
    }
    let Some(player) = context.player else {
        return BlockUseResult::Pass;
    };
    let depot = depots
        .entry(context.position)
        .or_insert_with(|| DepotBehaviour::load(context.world, context.position));
    if depot.ordinary_pickup().is_none() {
        return BlockUseResult::Pass;
    }
    match ordinary_hand_slot(context, player) {
        Some(Some(slot)) if player.player_inventory_item(slot).is_none() => {
            if depot.take_ordinary(context, player).is_some() {
                BlockUseResult::Success
            } else {
                BlockUseResult::Fail
            }
        }
        Some(_) => BlockUseResult::Pass,
        None => BlockUseResult::Fail,
    }
}

/// SharedDepotBlockMethods.onUse. The held stack is returned before the output slots.
pub fn use_item_on(
    depots: &mut FxHashMap<Pos, DepotBehaviour>,
    context: &mut UseBlock<'_>,
) -> BlockUseResult {
    if context.face != UP {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(player) = context.player else {
        return BlockUseResult::Pass;
    };
    let pos = context.position;
    let world = context.world;
    let depot = depots
        .entry(pos)
        .or_insert_with(|| DepotBehaviour::load(world, pos));
    if let Some(result) = depot.ordinary_hand_exchange(context, player) {
        return result;
    }
    let was_empty_handed = context.stack.read().is_none();
    if let Some(item) = &depot.held_item {
        if !item.bytes().is_some_and(|bytes| context.give(&bytes)) {
            return BlockUseResult::Fail;
        }
        remove_display(world, item);
        depot.held_item = None;
        depot.dirty = true;
        if let Some(&effects) = EFFECTS.get() {
            let pitch = 1.0 + next_int(1 << 24) as f32 / (1 << 24) as f32;
            effects.play_sound(
                world,
                center(pos, 0.5),
                "minecraft:entity.item.pickup",
                SOUND_PLAYERS,
                0.2,
                pitch,
            );
        }
    }
    depot.processing_output_buffer.retain(|_, item| {
        if item.bytes().is_some_and(|bytes| context.give(&bytes)) {
            remove_display(world, item);
            depot.dirty = true;
            false
        } else {
            true
        }
    });
    if !was_empty_handed {
        let Some(item) = context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
        else {
            return BlockUseResult::Fail;
        };
        if matches!(&item, Value::Compound(tag) if tag.get("id") == Some(&Value::String("create:mechanical_arm".into())))
        {
            return BlockUseResult::Success;
        }
        if !context.stack.write(&[]) {
            return BlockUseResult::Fail;
        }
        let mut item = TransportedItemStack::new(item);
        let yaw = player.view().map_or(0.0, |view| view.yaw);
        let from = [3, 4, 2, 5][((yaw / 90.0 + 0.5).floor() as i32 & 3) as usize];
        item.in_direction = i32::from(from);
        item.pos = 0.25;
        item.prev_pos = item.pos;
        depot.held_item = Some(item);
        depot.dirty = true;
        play_insert(world, pos, from);
    }
    BlockUseResult::Success
}

/// SharedDepotBlockMethods.onLanded for item entities whose feet reached the depot top.
pub fn on_landed(world: World<'_>, pos: Pos, depot: &mut DepotBehaviour, entity: Entity<'_>) {
    let Some(view) = entity.view() else { return };
    if depot.is_occupied()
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
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return;
    };
    let item = TransportedItemStack::new(item);
    let accepted = try_inserting_from_side(world, pos, depot, &item, DOWN);
    let remaining = count(&item.item) - accepted;
    if accepted > 0 {
        let bytes = if remaining == 0 {
            Vec::new()
        } else if let Ok(bytes) = fastnbt::to_bytes(&with_count(&item.item, remaining)) {
            bytes
        } else {
            depot.held_item = None;
            return;
        };
        if !stacks.set_entity_stack(entity, &bytes) {
            depot.held_item = None;
        }
    }
}

fn center(pos: Pos, y: f64) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + y,
        f64::from(pos.z) + 0.5,
    ]
}

/// DepotBehaviour.tick(TransportedItemStack).
fn slide(item: &mut TransportedItemStack) -> bool {
    item.prev_pos = item.pos;
    item.prev_offset = item.offset;
    let diff = 0.5 - item.pos;
    if diff <= 1.0 / 512.0 {
        return false;
    }
    if diff > 1.0 / 32.0 {
        // Upright item rendering needs the original FluidHandler capability and tags.
        item.angle += 1;
    }
    item.pos += diff * 0.25;
    true
}

pub fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    if kinetics.depots.is_empty() {
        return;
    }
    let (Some(&stacks), Some(&displays)) = (STACKS.get(), DISPLAYS.get()) else {
        return;
    };
    let mut depots = std::mem::take(&mut kinetics.depots);
    for (&pos, depot) in &mut depots {
        if let Some(item) = &mut depot.held_item {
            depot.dirty |= slide(item);
        }
        depot.process(world, kinetics, pos);
        if let Some(item) = &mut depot.held_item {
            let face = (item.in_direction as u8).min(5);
            let mut position = center(pos, 15.0 / 16.0);
            if face_axis(face) != 1 {
                let [x, _, z] = FACES[usize::from(face)].map(f64::from);
                let diff = f64::from(0.5 - item.pos);
                position[0] -= x * diff;
                position[2] -= z * diff;
                if face_axis(face) == 2 {
                    position[0] += f64::from(item.offset);
                } else {
                    position[2] -= f64::from(item.offset);
                }
            }
            let display = item_display(position, item.angle, item.places_block(stacks));
            render_stack(world, displays, item, display);
        }
        for (&slot, item) in &mut depot.processing_output_buffer {
            let (sin, cos) =
                (f64::from(slot) * std::f64::consts::TAU / f64::from(OUTPUT_SLOTS)).sin_cos();
            let mut position = center(pos, 15.0 / 16.0);
            position[0] += 0.35 * cos;
            position[2] -= 0.35 * sin;
            let display = item_display(position, item.angle, item.places_block(stacks));
            render_stack(world, displays, item, display);
        }
        if depot.dirty
            && let Ok(bytes) = depot.save()
            && world.set_entity(pos, &bytes)
        {
            depot.saved(world, pos);
        }
    }
    kinetics.depots = depots;
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos) -> u8 {
    DepotBehaviour::load(world, pos).saved_signal
}

impl DepotBehaviour {
    fn saved(&mut self, world: World<'_>, pos: Pos) {
        self.dirty = false;
        let signal = self.get_analog_output_signal();
        if signal != self.saved_signal {
            self.saved_signal = signal;
            world.update_comparator_output(pos);
        }
    }

    /// `DepotBehaviour.tick` receives a centered stack, then advances any held processing.
    fn process(&mut self, world: World<'_>, kinetics: &mut Kinetics, pos: Pos) {
        let Some(item) = &self.held_item else {
            return;
        };
        if 0.5 - item.pos >= 1.0 / 16.0 {
            return;
        }
        if !item.locked
            && (!processing_recipes::has_processor(world, kinetics, pos)
                || press::is_blocked(world, pos))
        {
            return;
        }
        let mut settled = None;
        let result = processing_recipes::process_with_settlement(
            world,
            kinetics,
            pos,
            item,
            |machine, result| {
                settled = self.settle_conversion(world, pos, machine, result);
                settled.is_some()
            },
        );
        if let Some(next) = settled {
            std::mem::replace(self, next).remove(world, pos, false);
            self.saved(world, pos);
        } else {
            self.apply(world, result, |extra| spill(world, pos, &extra));
        }
    }

    fn settle_conversion(
        &self,
        world: World<'_>,
        pos: Pos,
        machine: Participant<'_>,
        result: &ProcessingResult,
    ) -> Option<Self> {
        let output = multi_entity_cas::require_output().ok()?;
        let snapshot = world.entity_snapshot(pos)?;
        if !is_depot(crate::states()?, snapshot.state) {
            return None;
        }
        // Plan on the saved inventory, detached from live displays. A pending
        // insertion or extraction must reach the block before processing it.
        let mut next = Self::decode(&snapshot.nbt)?;
        if next.held_item.as_ref()?.item != self.held_item.as_ref()?.item
            || !next.held_item.as_ref()?.locked
            || next.processing_output_buffer.len() != self.processing_output_buffer.len()
            || next.processing_output_buffer.iter().any(|(slot, stack)| {
                self.processing_output_buffer
                    .get(slot)
                    .is_none_or(|live| live.item != stack.item)
            })
        {
            return None;
        }
        let mut overflow = Vec::new();
        next.apply(world, result.clone(), |extra| overflow.push(extra));
        let stacks = overflow
            .iter()
            .map(fastnbt::to_bytes)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let drops = stacks.iter().map(Vec::as_slice).collect::<Vec<_>>();
        // World::set_entity normally supplies the block id and coordinates.
        // The journal instead requires the complete replacement image.
        let mut saved: HashMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        saved.remove("HeldItem");
        saved.extend(next.capture_mounted()?);
        let replacement = fastnbt::to_bytes(&saved).ok()?;
        let depot = Participant {
            position: pos,
            expected: &snapshot,
            replacement: &replacement,
        };
        output
            .compare(world, &[machine, depot], &drops, center(pos, 1.0), [0.0; 3])
            .then_some(next)
    }

    fn apply(
        &mut self,
        world: World<'_>,
        result: ProcessingResult,
        mut overflow: impl FnMut(Value),
    ) {
        let Some(item) = &mut self.held_item else {
            return;
        };
        match result {
            ProcessingResult::Pass => {
                self.dirty |= item.locked;
                item.locked = false;
            }
            ProcessingResult::Hold => {
                self.dirty |= !item.locked;
                item.locked = true;
            }
            ProcessingResult::ReplaceHeld(stack) => {
                item.replace_item(world, stack);
                self.dirty = true;
            }
            ProcessingResult::Convert {
                consumed, outputs, ..
            } => {
                item.locked = true;
                let rest = count(&item.item) - consumed;
                if rest == 0 {
                    remove_display(world, item);
                    self.held_item = None;
                } else {
                    item.resize(world, rest);
                    item.pos = 0.5;
                    item.prev_pos = 0.5;
                }
                for output in outputs {
                    if self.held_item.is_none() {
                        let mut product = TransportedItemStack::new(output);
                        product.pos = 0.5;
                        product.prev_pos = 0.5;
                        product.locked = true;
                        self.held_item = Some(product);
                    } else if let Some(extra) = self.insert_output(world, output) {
                        overflow(extra);
                    }
                }
                self.dirty = true;
            }
        }
    }

    fn insert_output(&mut self, world: World<'_>, output: Value) -> Option<Value> {
        let mut remain = count(&output);
        let template = TransportedItemStack::new(output);
        let capacity = template.max_count();
        for slot in self.processing_output_buffer.values_mut() {
            if with_count(&slot.item, 1) == with_count(&template.item, 1) {
                let occupied = count(&slot.item);
                let inserted = (capacity - occupied).max(0).min(remain);
                if inserted > 0 {
                    slot.resize(world, occupied + inserted);
                    remain -= inserted;
                }
            }
        }
        for i in 0..OUTPUT_SLOTS {
            if remain <= 0 || capacity <= 0 {
                break;
            }
            if let std::collections::btree_map::Entry::Vacant(slot) =
                self.processing_output_buffer.entry(i)
            {
                let inserted = capacity.min(remain);
                slot.insert(TransportedItemStack::new(with_count(
                    &template.item,
                    inserted,
                )));
                remain -= inserted;
            }
        }
        (remain > 0).then(|| with_count(&template.item, remain))
    }
}

fn spill(world: World<'_>, pos: Pos, extra: &Value) {
    if let (Some(&stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(extra)) {
        stacks.spawn(world, center(pos, 1.0), [0.0; 3], &bytes);
    }
}

/// Prepare an exact empty-Depot arrival for a cell transaction. Never change the live
/// Depot or its cache before the caller compares both block-entity preimages.
pub(crate) fn prepare_weighted_arrival(
    kinetics: &Kinetics,
    pos: Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
    item: &Value,
) -> Option<(DepotBehaviour, Vec<u8>)> {
    prepare_cell_arrival(kinetics, pos, expected, item, Arrival::Drop)
}

pub(crate) fn prepare_basin_arrival(
    kinetics: &Kinetics,
    pos: Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
    item: &Value,
) -> Option<(DepotBehaviour, Vec<u8>)> {
    prepare_cell_arrival(kinetics, pos, expected, item, Arrival::ItemHandler)
}

enum Arrival {
    Drop,
    ItemHandler,
}

fn prepare_cell_arrival(
    kinetics: &Kinetics,
    pos: Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
    item: &Value,
    arrival: Arrival,
) -> Option<(DepotBehaviour, Vec<u8>)> {
    if kinetics
        .depots
        .get(&pos)
        .is_some_and(|depot| depot.dirty || depot.is_occupied())
    {
        return None;
    }
    let mut next = DepotBehaviour::decode(&expected.nbt)?;
    if next.is_occupied() {
        return None;
    }
    let stack = TransportedItemStack::new(item.clone());
    let amount = count(item);
    if amount <= 0 || amount > stack.max_count() {
        return None;
    }
    match arrival {
        Arrival::Drop => {
            if next.insert_from_side(&stack, UP, stack.max_count()) != amount {
                return None;
            }
        }
        // DepotItemHandler passes a fresh transported stack into the behavior,
        // unlike a physical landing, and does not set a side animation.
        Arrival::ItemHandler => next.held_item = Some(stack),
    }
    next.dirty = false;
    let bytes = weighted_arrival_image(&expected.nbt, next.held_item.as_ref()?)?;
    Some((next, bytes))
}

/// A known denied Depot input has a durable occupied preimage and no pending
/// cache write; corrupt/stale/dirty data is not permission to emit ground output.
pub(crate) fn weighted_arrival_refused(
    kinetics: &Kinetics,
    pos: Pos,
    expected: &moddedmc_api::content::EntitySnapshot,
) -> bool {
    !kinetics
        .depots
        .get(&pos)
        .is_some_and(|depot| depot.dirty || !depot.is_occupied())
        && DepotBehaviour::decode(&expected.nbt).is_some_and(|depot| depot.is_occupied())
}

/// The journal needs the complete cell image, not the partial payload of
/// World::set_entity. A weighted arrival changes only the Depot's held slot.
fn weighted_arrival_image(expected: &[u8], held: &TransportedItemStack) -> Option<Vec<u8>> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(expected).ok()?;
    fields.insert("HeldItem".into(), fastnbt::to_value(held).ok()?);
    fastnbt::to_bytes(&fields).ok()
}

#[cfg(test)]
mod weighted_arrival_tests {
    use super::*;

    #[test]
    fn released_default_keeps_existing_state_order() {
        assert_eq!(
            depot_state_properties(),
            ["waterlogged=false", "waterlogged=true"]
        );
    }

    #[test]
    fn frozen_hand_exchange_only_admits_exact_saved_ordinary_held_and_empty_output() {
        let empty = fastnbt::nbt!({
            "id": "create:depot",
            "x": 4i32, "y": 149i32, "z": 4i32,
            "OutputBuffer": {"Size": 8i32, "Items": [], "unknown": 91i32},
            "future_metadata": {"owner": "test"}
        });
        let empty_bytes = fastnbt::to_bytes(&empty).unwrap();
        let original = ordinary_saved_fields(&empty_bytes, None).unwrap();
        let marked = fastnbt::nbt!({
            "id": "minecraft:iron_ingot", "count": 64i32,
            "components": {"minecraft:custom_data": {"DepotFrozenPaid": 1301i32}}
        });
        let mut held = TransportedItemStack::new(marked);
        let full_bytes = weighted_arrival_image(&empty_bytes, &held).unwrap();
        assert!(ordinary_saved_fields(&full_bytes, None).is_none());
        let mut full = ordinary_saved_fields(&full_bytes, Some(&held)).unwrap();
        full.remove("HeldItem");
        assert_eq!(full, original);
        held.locked = true;
        assert!(ordinary_saved_fields(&full_bytes, Some(&held)).is_none());
        held.locked = false;
        held.item = with_count(&held.item, 63);
        assert!(ordinary_saved_fields(&full_bytes, Some(&held)).is_none());
        let mut incoming = original.clone();
        incoming.insert("Incoming".into(), Value::List(Vec::new()));
        assert!(ordinary_saved_fields(&fastnbt::to_bytes(&incoming).unwrap(), None).is_none());
        let mut outputs = original;
        outputs.insert(
            "OutputBuffer".into(),
            fastnbt::nbt!({
                "Size": 8i32, "Items": [{"Slot": 0i32, "id": "minecraft:iron_ingot", "count": 1i32}]
            }),
        );
        assert!(ordinary_saved_fields(&fastnbt::to_bytes(&outputs).unwrap(), None).is_none());
    }

    #[test]
    fn frozen_single_machine_output_pickup_keeps_complete_saved_images() {
        let empty = fastnbt::nbt!({
            "id": "create:depot",
            "x": 4i32, "y": 152i32, "z": 4i32,
            "OutputBuffer": {"Size": 8i32, "Items": [], "unknown": 91i32},
            "future_metadata": {"owner": "test"}
        });
        let empty_bytes = fastnbt::to_bytes(&empty).unwrap();
        let original: HashMap<String, Value> = fastnbt::from_bytes(&empty_bytes).unwrap();
        let marked = fastnbt::nbt!({
            "id": "minecraft:amethyst_shard", "count": 1i32,
            "components": {"minecraft:custom_data": {"DepotMachinePaid": 1302i32}}
        });
        let mut held = TransportedItemStack::new(marked.clone());
        held.locked = true;
        let held_bytes = weighted_arrival_image(&empty_bytes, &held).unwrap();
        assert!(ordinary_saved_fields(&held_bytes, Some(&held)).is_none());
        assert_eq!(
            ordinary_pickup_saved_fields(&held_bytes, None, &held),
            Some(original.clone())
        );
        held.locked_externally = true;
        assert!(ordinary_pickup_saved_fields(&held_bytes, None, &held).is_none());
        held.locked_externally = false;
        held.locked = false;
        assert!(ordinary_pickup_saved_fields(&held_bytes, None, &held).is_none());

        let mut saved = original.clone();
        let mut tagged = marked.clone();
        let Value::Compound(row) = &mut tagged else {
            panic!("expected stack compound");
        };
        row.insert("Slot".into(), Value::Int(3));
        let Value::Compound(buffer) = saved.get_mut("OutputBuffer").unwrap() else {
            panic!("expected output compound");
        };
        buffer.insert("Items".into(), Value::List(vec![tagged.clone()]));
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        assert_eq!(
            ordinary_pickup_saved_fields(&bytes, Some(3), &held),
            Some(original.clone())
        );
        assert!(ordinary_pickup_saved_fields(&bytes, Some(4), &held).is_none());
        assert!(ordinary_pickup_saved_fields(&bytes, None, &held).is_none());
        held.item = with_count(&held.item, 2);
        assert!(ordinary_pickup_saved_fields(&bytes, Some(3), &held).is_none());
        held.item = marked.clone();

        let mut depot = DepotBehaviour::default();
        depot.processing_output_buffer.insert(3, held);
        assert_eq!(depot.ordinary_pickup().map(|(slot, _)| slot), Some(Some(3)));
        depot
            .processing_output_buffer
            .insert(4, TransportedItemStack::new(marked.clone()));
        assert!(depot.ordinary_pickup().is_none());
        depot.processing_output_buffer.remove(&4);
        depot.held_item = Some(TransportedItemStack::new(marked));
        assert!(depot.ordinary_pickup().is_none());

        let Value::Compound(buffer) = saved.get_mut("OutputBuffer").unwrap() else {
            panic!("expected output compound");
        };
        buffer.insert("Items".into(), Value::List(vec![tagged.clone(), tagged]));
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let item = depot.processing_output_buffer.get(&3).unwrap();
        assert!(ordinary_pickup_saved_fields(&bytes, Some(3), item).is_none());
    }

    #[test]
    fn journal_arrival_changes_only_held_slot_and_keeps_complete_identity() {
        let original = fastnbt::nbt!({
            "id": "create:depot",
            "x": 2451i32, "y": 101i32, "z": 2450i32,
            "OutputBuffer": {"Size": 8i32, "Items": [], "unknown": 91i32},
            "future_metadata": {"owner": "test"}
        });
        let marked = fastnbt::nbt!({
            "id": "minecraft:iron_ingot", "count": 1i32,
            "components": {"minecraft:custom_data": {"ejector_proof": 17i32}}
        });
        let held = TransportedItemStack::new(marked.clone());
        let encoded =
            weighted_arrival_image(&fastnbt::to_bytes(&original).unwrap(), &held).unwrap();
        let mut actual: HashMap<String, Value> = fastnbt::from_bytes(&encoded).unwrap();
        let stack: TransportedItemStack =
            fastnbt::from_value(&actual.remove("HeldItem").unwrap()).unwrap();
        assert_eq!(stack.item, marked);
        assert_eq!(Value::Compound(actual), original);
    }
}
