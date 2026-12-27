//! Create 6.0.10's MillstoneBlock, MillstoneBlockEntity and MillstoneInventoryHandler.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, Content, EntitySnapshot, ShapeBox, State, World},
    entities::{ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_ITEM},
    interaction::{BlockUseResult, UseBlock},
    item_input::{HopperTransfer, Offer, OutputQuery, Take},
    items::Item,
};
use moddedmc_processing_results::banks::SavedItemBank;
use serde::{Deserialize, Serialize};

use crate::{
    CRAFTING, ENTITIES, ITEMS, STACKS, STONE, StateIds,
    belt_inventory::{count, with_count},
    kinetics::{Kind, Kinetics},
    processing_recipes::{Process, RecipeBook},
    release_layouts::{
        MILLSTONE_INPUT_SLOTS, MILLSTONE_OUTPUT, MILLSTONE_OUTPUT_SLOTS, MILLSTONE_SAVED_INPUT,
        MILLSTONE_SAVED_OUTPUT,
    },
};

pub const ID: &str = crate::release_machine_owners::MILLSTONE[0];
const NO_RECIPE_RETRY: i32 = 100;

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: "create:wheat_flour",
                display_name: "Wheat Flour",
                carrier: "minecraft:paper",
                model: "create:item/wheat_flour",
            },
        )?;
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Millstone",
            entity: ID,
            item_model: "create:block/millstone/item",
            states: &[State {
                properties: "",
                physical: STONE,
                model: "create:block/millstone/block",
                rotating_model: "create:block/millstone/inner",
                x: 0,
                y: 0,
                orientation: crate::relay_orientation(1),
                shape: &[
                    ShapeBox {
                        min: [0, 0, 0],
                        max: [16, 6, 16],
                    },
                    ShapeBox {
                        min: [2, 6, 2],
                        max: [14, 16, 14],
                    },
                ],
            }],
        },
        None,
    )
}

pub fn add_states(content: Content, states: &mut StateIds) {
    states.add(content, ID, "", Some(Kind::Millstone));
}

#[derive(Clone, Debug, Default)]
pub struct Millstone {
    timer: i32,
    input: Option<Value>,
    output: [Option<Value>; MILLSTONE_OUTPUT_SLOTS],
    pending_output: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MillstoneData {
    timer: i32,
    input_inventory: InventoryData,
    output_inventory: InventoryData,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_output: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct InventoryData {
    size: i32,
    items: Vec<Value>,
}

impl InventoryData {
    pub fn load<const N: usize>(self) -> [Option<Value>; N] {
        self.load_as(SavedItemBank::handler("Items"))
    }

    fn load_as<const N: usize>(self, bank: SavedItemBank) -> [Option<Value>; N] {
        bank.read_rows(self.items, |fields| {
            let item = Value::Compound(fields);
            (count(&item) > 0).then_some(item)
        })
    }

    pub fn save(slots: &[Option<Value>]) -> Self {
        Self::save_as(SavedItemBank::handler("Items"), slots)
    }

    fn save_as(bank: SavedItemBank, slots: &[Option<Value>]) -> Self {
        let items = bank
            .encode_rows(slots, |v| match v {
                Value::Compound(fields) => Some(fields.clone()),
                _ => None,
            })
            .unwrap_or_default();
        Self {
            size: slots.len() as i32,
            items,
        }
    }
}

impl Millstone {
    fn replacement(&self, before: &EntitySnapshot) -> Option<Vec<u8>> {
        let mut data = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        let Value::Compound(mill_data) = fastnbt::to_value(self.save()).ok()? else {
            return None;
        };
        // The mill's flattened fields share this record with kinetic state.
        data.remove("PendingOutput");
        data.extend(mill_data);
        fastnbt::to_bytes(&data).ok()
    }

    pub fn load(data: MillstoneData) -> Self {
        let [input] = data
            .input_inventory
            .load_as::<MILLSTONE_INPUT_SLOTS>(MILLSTONE_SAVED_INPUT);
        Self {
            timer: data.timer,
            input,
            output: data.output_inventory.load_as(MILLSTONE_SAVED_OUTPUT),
            pending_output: data.pending_output,
        }
    }

    pub fn save(&self) -> MillstoneData {
        MillstoneData {
            timer: self.timer,
            input_inventory: InventoryData::save_as(
                MILLSTONE_SAVED_INPUT,
                std::slice::from_ref(&self.input),
            ),
            output_inventory: InventoryData::save_as(MILLSTONE_SAVED_OUTPUT, &self.output),
            pending_output: self.pending_output.clone(),
        }
    }

    fn insert(&mut self, item: &Value, recipes: &RecipeBook, simulate: bool) -> i32 {
        if self
            .input
            .as_ref()
            .is_some_and(|held| with_count(held, 1) != with_count(item, 1))
            || recipes.find(Process::Milling, item).is_none()
        {
            return 0;
        }
        let held = self.input.as_ref().map_or(0, count);
        let accepted = count(item).min((max_count(item) - held).max(0));
        if !simulate && accepted > 0 {
            self.input = Some(with_count(item, held + accepted));
        }
        accepted
    }

    fn extract(
        &mut self,
        limit: i32,
        simulate: bool,
        accepts: Option<&dyn Fn(&Value) -> bool>,
    ) -> Option<Value> {
        let mut result = None;
        for slot in &mut self.output {
            let Some(item) = slot.as_ref() else { continue };
            if !accepts.is_none_or(|test| test(item))
                || result
                    .as_ref()
                    .is_some_and(|prior| with_count(prior, 1) != with_count(item, 1))
            {
                continue;
            }
            let total = result.as_ref().map_or(0, count);
            let limit = limit.min(max_count(item));
            let taken = (limit - total).min(count(item));
            if taken <= 0 {
                break;
            }
            result = Some(with_count(item, total + taken));
            if !simulate {
                let remaining = count(item) - taken;
                *slot = (remaining > 0).then(|| with_count(item, remaining));
            }
            if total + taken == limit {
                break;
            }
        }
        result
    }

    fn insert_output(&mut self, product: &Value, capacity: i32) -> Option<Value> {
        let mut remaining = count(product);
        for slot in self.output.iter_mut().flatten() {
            if with_count(slot, 1) == with_count(product, 1) {
                let held = count(slot);
                let moved = remaining.min((capacity - held).max(0));
                remaining -= moved;
                *slot = with_count(slot, held + moved);
            }
        }
        for slot in self.output.iter_mut().filter(|slot| slot.is_none()) {
            if remaining <= 0 || capacity <= 0 {
                break;
            }
            let moved = capacity.min(remaining);
            *slot = Some(with_count(product, moved));
            remaining -= moved;
        }
        (remaining > 0).then(|| with_count(product, remaining))
    }

    fn flush_pending(&mut self, capacity: impl Fn(&Value) -> i32) -> bool {
        let mut progressed = false;
        let planned = std::mem::take(&mut self.pending_output);
        for product in planned {
            let left = self.insert_output(&product, capacity(&product));
            if let Some(left) = left {
                progressed |= left != product;
                self.pending_output.push(left);
            } else {
                progressed = true;
            }
        }
        progressed
    }

    fn tick(&mut self, speed: f32, recipes: &RecipeBook) -> bool {
        if speed == 0.0 {
            return false;
        }
        if !self.pending_output.is_empty() {
            // Exact rolled stacks, not a second execution of the recipe.
            return self.flush_pending(max_count);
        }
        if self.output.iter().flatten().any(|item| count(item) == 64) {
            return false;
        }
        if self.timer > 0 {
            self.timer -= get_processing_speed(speed);
            if self.timer <= 0
                && let Some(item) = &self.input
                && let Some(recipe) = recipes.find(Process::Milling, item)
            {
                let remainder = fastnbt::to_bytes(&with_count(item, 1))
                    .ok()
                    .and_then(|input| CRAFTING.get()?.remainder(&input))
                    .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
                    .filter(|item| count(item) > 0);
                let mut products = recipe.roll_results(1);
                products.extend(remainder);
                let remaining = count(item) - 1;
                self.input = (remaining > 0).then(|| with_count(item, remaining));
                self.pending_output = products;
                self.flush_pending(max_count);
            }
            return true;
        }
        let Some(item) = &self.input else {
            return false;
        };
        self.timer = recipes
            .find(Process::Milling, item)
            .map_or(NO_RECIPE_RETRY, |recipe| recipe.duration);
        true
    }

    pub fn drop_contents(self, world: World<'_>, pos: Pos) {
        let Some(stacks) = STACKS.get() else { return };
        for item in self
            .input
            .into_iter()
            .chain(self.output.into_iter().flatten())
            .chain(self.pending_output)
        {
            if let Ok(bytes) = fastnbt::to_bytes(&item) {
                stacks.spawn(world, center(pos), [0.0, 0.1, 0.0], &bytes);
            }
        }
    }
}

/// Older hosts retain the existing hand, Belt and Chute paths. Do not publish
/// an ordinary Hopper endpoint unless both halves of its payment can settle.
pub fn automation(io: &moddedmc_api::item_input::ItemInput) -> Option<&'static str> {
    io.require_hopper_transfer().ok()?;
    let cas = moddedmc_api::containers::require_ticking_mixed_item_transfer().ok()?;
    let _ = HOPPER_CAS.set(cas);
    Some(ID)
}

static HOPPER_CAS: std::sync::OnceLock<moddedmc_api::containers::MixedItemTransfer> =
    std::sync::OnceLock::new();

pub(crate) fn is_millstone(state: u32) -> bool {
    crate::states().is_some_and(|states| states.kind(state) == Some(Kind::Millstone))
}

pub(crate) fn finish_machine_item(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    after: &[u8],
    transfer: Option<&HopperTransfer<'_>>,
) -> bool {
    let Some(req) = transfer else {
        return world.compare_entity(pos, old, after);
    };
    HOPPER_CAS.get().is_some_and(|cas| {
        cas.compare_at(
            world,
            req.hopper,
            moddedmc_api::containers::NO_FACE,
            req.hopper_slot,
            req.hopper_state,
            req.expected,
            req.item,
            req.output_slot.is_some(),
            &[moddedmc_api::multi_entity_cas::Participant {
                position: pos,
                expected: old,
                replacement: after,
            }],
        )
    })
}

pub(crate) fn offer(offer: Offer<'_>, transfer: Option<&HopperTransfer<'_>>) -> u32 {
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return 0;
    };
    if count(&item) != 1 || !is_millstone(offer.state) {
        return 0;
    }
    crate::with_world(offer.world, |kinetics| {
        let mill = kinetics.get_mut(offer.position)?.millstone.as_deref_mut()?;
        // A stopped line may be probed every hopper tick. Do not snapshot or
        // serialize its whole entity when the recipe/bank refuses the stack.
        if mill.insert(&item, crate::processing_recipes::current()?.as_ref(), true) != 1 {
            return None;
        }
        if offer.simulate {
            return Some(1);
        }
        let before = offer.world.entity_snapshot(offer.position)?;
        if before.state != offer.state {
            return None;
        }
        let (accepted, after, next) = prepare_basin_arrival(mill, &before, &item)?;
        if accepted != 1 {
            return None;
        }
        if !finish_machine_item(offer.world, offer.position, &before, &after, transfer) {
            return None;
        }
        *mill = next;
        Some(1)
    })
    .unwrap_or(0)
}

pub(crate) fn take(take: Take<'_>, transfer: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    if !is_millstone(take.state) {
        return None;
    }
    crate::with_world(take.world, |kinetics| {
        let mill = kinetics.get_mut(take.position)?.millstone.as_deref_mut()?;
        let proposal = MILLSTONE_OUTPUT.quote(take.slot, &mill.output, take.expected)?;
        proposal.finish(|i, remaining| {
            let before = take.world.entity_snapshot(take.position)?;
            if before.state != take.state {
                return None;
            }
            let mut next = mill.clone();
            next.output[i] = remaining;
            let after = next.replacement(&before)?;
            if !finish_machine_item(take.world, take.position, &before, &after, transfer) {
                return None;
            }
            *mill = next;
            Some(())
        })
    })
}

// The released CombinedInvWrapper exposes input slot zero even though
// extraction refuses it. The existing dense output advertisement already
// includes that hole and the Host appends its separate insertion endpoint.
// This live view fills the real hole without changing any writer or index.
fn visible_bank_slot(mill: &Millstone, slot: u32) -> Option<Option<&Value>> {
    let slot = usize::try_from(slot).ok()?;
    if slot == 0 {
        return Some(mill.input.as_ref());
    }
    mill.output
        .get(slot.checked_sub(MILLSTONE_INPUT_SLOTS)?)
        .map(Option::as_ref)
}

fn with_visible_mill<T>(
    query: OutputQuery<'_>,
    read: impl FnOnce(&Millstone) -> Option<T>,
) -> Option<T> {
    let before = query.world.entity_snapshot(query.position)?;
    if query.face >= 6 || before.state != query.state || !is_millstone(query.state) {
        return None;
    }
    let saved = Millstone::load(fastnbt::from_bytes::<MillstoneData>(&before.nbt).ok()?);
    crate::with_world(query.world, |kinetics| {
        let live = kinetics.get(query.position)?.millstone.as_deref()?;
        // A stale/replaced owner cache cannot turn a physical nonempty bank
        // into an empty view. Emit only the live bank after the saved witness.
        if live.input != saved.input || live.output != saved.output {
            return None;
        }
        read(live)
    })
}

pub(crate) fn visible_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    with_visible_mill(query, |mill| {
        let slots = MILLSTONE_OUTPUT.advertised();
        for slot in start.min(slots)..start.saturating_add(max).min(slots) {
            if let Some(item) = visible_bank_slot(mill, slot)? {
                if count(item) <= 0 {
                    return None;
                }
                emit(slot, &fastnbt::to_bytes(item).ok()?);
            }
        }
        Some(slots)
    })
}

// Keep the old direct adapter's one-unit slot limit. This is only a complete
// occupancy view; it does not widen transfer amounts or the insertion slot.
pub(crate) fn visible_limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    u32::from(is_millstone(query.state) && slot < MILLSTONE_OUTPUT.advertised())
}

/// Native Hopper candidates are still output-only and retain their original
/// logical indices. If the optional live snapshot is unavailable in a read
/// phase, fall back to the same bounded output-range probes as before.
pub(crate) fn visible_output_candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    if with_visible_mill(query, |mill| {
        for slot in MILLSTONE_OUTPUT.0 {
            if mill.output[slot - MILLSTONE_INPUT_SLOTS]
                .as_ref()
                .is_some_and(|item| count(item) > 0)
            {
                emit(slot as u32);
            }
        }
        Some(())
    }).is_none() {
        for slot in MILLSTONE_OUTPUT.0 {
            emit(slot as u32);
        }
    }
}

pub fn max_count(item: &Value) -> i32 {
    fastnbt::to_bytes(item)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .map_or(0, |info| info.max_count as i32)
}

fn get_processing_speed(speed: f32) -> i32 {
    ((speed / 16.0).abs() as i32).clamp(1, 512)
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub fn insert(kinetics: &mut Kinetics, pos: Pos, item: &Value, simulate: bool) -> i32 {
    let Some(recipe_book) = crate::processing_recipes::current() else {
        return 0;
    };
    let Some(be) = kinetics.get_mut(pos) else {
        return 0;
    };
    let Some(millstone) = &mut be.millstone else {
        return 0;
    };
    let accepted = millstone.insert(item, &recipe_book, simulate);
    be.dirty |= !simulate && accepted > 0;
    accepted
}

pub(crate) fn prepare_basin_arrival(
    mill: &Millstone,
    before: &EntitySnapshot,
    item: &Value,
) -> Option<(i32, Vec<u8>, Millstone)> {
    let recipes = crate::processing_recipes::current()?;
    let mut next = mill.clone();
    let accepted = next.insert(item, &recipes, false);
    if accepted <= 0 {
        return None;
    }
    let after = next.replacement(before)?;
    Some((accepted, after, next))
}

pub fn extract(
    kinetics: &mut Kinetics,
    pos: Pos,
    limit: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    let be = kinetics.get_mut(pos)?;
    let item = be.millstone.as_mut()?.extract(limit, simulate, accepts)?;
    be.dirty |= !simulate;
    Some(item)
}

pub fn use_item_on(kinetics: &mut Kinetics, context: &mut UseBlock<'_>) -> BlockUseResult {
    if context.stack.read().is_some() {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(be) = kinetics.get_mut(context.position) else {
        return BlockUseResult::TryEmptyHand;
    };
    let Some(millstone) = &mut be.millstone else {
        return BlockUseResult::TryEmptyHand;
    };
    if millstone.output.iter().all(Option::is_none) {
        be.dirty |= give(context, &mut millstone.input);
    } else {
        for slot in &mut millstone.output {
            be.dirty |= give(context, slot);
        }
    }
    BlockUseResult::Success
}

fn give(context: &mut UseBlock<'_>, slot: &mut Option<Value>) -> bool {
    let Some(item) = slot else { return false };
    if fastnbt::to_bytes(item).is_ok_and(|bytes| context.give(&bytes)) {
        *slot = None;
        true
    } else {
        false
    }
}

/// MillstoneBlock.updateEntityAfterFallOn, using the grounded ItemEntity state.
fn take_landed_items(
    world: World<'_>,
    pos: Pos,
    millstone: &mut Millstone,
    recipes: &RecipeBook,
) -> bool {
    let (Some(&entities), Some(&stacks)) = (ENTITIES.get(), STACKS.get()) else {
        return false;
    };
    let [x, y, z] = center(pos);
    let min = [x - 0.5, y - 0.125, z - 0.5];
    let max = [x + 0.5, y + 0.55, z + 0.5];
    let mut changed = false;
    for id in entities.entities_matching(world, min, max, 0, ENTITY_IS_PLAYER) {
        changed |= entities
            .with_entity(world, id, |entity| {
                let Some(view) = entity.view() else {
                    return false;
                };
                if view.kind & ENTITY_ITEM == 0
                    || entity.flags() & ENTITY_ALIVE == 0
                    || !view.on_ground
                    || view.position[0].floor() != f64::from(pos.x)
                    || view.position[2].floor() != f64::from(pos.z)
                {
                    return false;
                }
                let Some(item) = stacks
                    .entity_stack(entity)
                    .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
                else {
                    return false;
                };
                let accepted = millstone.insert(&item, recipes, true);
                if accepted <= 0 {
                    return false;
                }
                let rest = count(&item) - accepted;
                let remainder = if rest == 0 {
                    Vec::new()
                } else {
                    let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, rest)) else {
                        return false;
                    };
                    bytes
                };
                if !stacks.set_entity_stack(entity, &remainder) {
                    return false;
                }
                millstone.insert(&item, recipes, false);
                true
            })
            .unwrap_or(false);
    }
    changed
}

pub fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Millstone) {
        return;
    }
    let Some(recipes) = crate::processing_recipes::current() else {
        return;
    };
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Millstone);
    for &pos in &positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let speed = be.get_speed();
        let Some(millstone) = &mut be.millstone else {
            continue;
        };
        be.dirty |= millstone.tick(speed, &recipes);
        be.dirty |= take_landed_items(world, pos, millstone, &recipes);
    }
    kinetics.recycle_positions(positions);
}

#[test]
fn complete_visible_millstone_bank_keeps_input_refused_by_legacy_take() {
    let item = |id: &str, count: i32| {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
    };
    let input = item("minecraft:clay", 2);
    let first = item("minecraft:clay_ball", 4);
    let last = item("minecraft:gold_nugget", 1);
    let mut mill = Millstone {
        input: Some(input.clone()),
        ..Millstone::default()
    };
    mill.output[0] = Some(first.clone());
    mill.output[MILLSTONE_OUTPUT_SLOTS - 1] = Some(last.clone());
    assert_eq!(MILLSTONE_OUTPUT.advertised(), 10);
    assert_eq!(visible_bank_slot(&mill, 0), Some(Some(&input)));
    assert_eq!(visible_bank_slot(&mill, 1), Some(Some(&first)));
    assert_eq!(visible_bank_slot(&mill, 2), Some(None));
    assert_eq!(visible_bank_slot(&mill, 9), Some(Some(&last)));
    assert_eq!(visible_bank_slot(&mill, 10), None);
    assert!(MILLSTONE_OUTPUT.quote(0, &mill.output, None).is_none());
    assert!(MILLSTONE_OUTPUT.quote(10, &mill.output, None).is_none());
    assert!(MILLSTONE_OUTPUT.quote(1, &mill.output, None).is_some());
    assert!(MILLSTONE_OUTPUT.quote(9, &mill.output, None).is_some());
}

#[test]
fn millstone_persists_rolled_overflow_without_reprocessing() {
    let copper = fastnbt::nbt!({"id": "minecraft:copper_ingot", "count": 63i32});
    let product = fastnbt::nbt!({"id": "minecraft:copper_ingot", "count": 3i32});
    let bucket = fastnbt::nbt!({"id": "minecraft:bucket", "count": 1i32});
    let mut machine = Millstone::default();
    machine.output.fill(Some(
        fastnbt::nbt!({"id": "minecraft:stone", "count": 64i32}),
    ));
    machine.output[0] = Some(copper);
    machine.pending_output = vec![product, bucket.clone()];
    assert!(machine.flush_pending(|_| 64));
    assert_eq!(machine.output[0].as_ref().map(count), Some(64));
    assert_eq!(
        machine.pending_output.iter().map(count).collect::<Vec<_>>(),
        vec![2, 1]
    );
    let saved = fastnbt::to_bytes(&machine.save()).unwrap();
    let mut restored = Millstone::load(fastnbt::from_bytes(&saved).unwrap());
    assert!(!restored.flush_pending(|_| 64));
    restored.output[1] = None;
    restored.output[2] = None;
    assert!(restored.flush_pending(|_| 64));
    assert!(restored.pending_output.is_empty());
    assert_eq!(restored.output[1].as_ref().map(count), Some(2));
    assert_eq!(restored.output[2].as_ref(), Some(&bucket));
    assert!(!restored.flush_pending(|_| 64));
}
