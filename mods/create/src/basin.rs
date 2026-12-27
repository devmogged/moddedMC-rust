//! Create 6.0.10's basin item inventories and world interaction.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, ShapeBox, State, World},
    entities::{ENTITY_ALIVE, Entity},
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit},
};

use crate::{
    EFFECTS, STACKS, STONE, StateIds,
    basin_inventory::{BASIN_SLOTS, SLOT_LIMIT, BasinInventory, BasinStack},
    belt_inventory::next_int,
    fluids::{
        basin_tanks::{BasinTanks, container_exchange, is_container},
        pipe_connection::FluidStack,
    },
};

pub(crate) mod automation;
mod filter;
mod outlet;
pub(crate) use outlet::wrench as wrench_outlet;
mod visual;
pub(crate) use visual::Visuals;

pub const ID: &str = crate::release_machine_owners::BASIN[0];
pub const FACINGS: [&str; 5] = ["down", "north", "south", "west", "east"];

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let states = [
        ("down", 0),
        ("north", 180),
        ("south", 0),
        ("west", 90),
        ("east", 270),
    ];
    let properties = states.map(|(face, _)| format!("facing={face}"));
    let modeled: [State; 5] = std::array::from_fn(|index| State {
        properties: &properties[index],
        physical: STONE,
        model: if index == 0 {
            "create:block/basin/block"
        } else {
            "create:block/basin/block_directional"
        },
        rotating_model: "",
        x: 0,
        y: states[index].1,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[
            ShapeBox {
                min: [0, 2, 0],
                max: [16, 16, 2],
            },
            ShapeBox {
                min: [0, 2, 14],
                max: [16, 16, 16],
            },
            ShapeBox {
                min: [0, 2, 2],
                max: [2, 16, 14],
            },
            ShapeBox {
                min: [14, 2, 2],
                max: [16, 16, 14],
            },
            ShapeBox {
                min: [2, 0, 2],
                max: [14, 2, 14],
            },
        ],
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Basin",
            entity: ID,
            item_model: "create:item/basin",
            states: &modeled,
        },
        None,
    )
}

pub fn add_states(content: Content, ids: &mut StateIds) {
    for face in FACINGS {
        ids.add(content, ID, &format!("facing={face}"), None);
    }
}

pub fn is_basin(states: &StateIds, id: u32) -> bool {
    states.by_id.get(&id).is_some_and(|entry| entry.block == ID)
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos) -> u8 {
    Basin::load(world, pos).map_or(0, |basin| {
        crate::belt_inventory::inventory_comparator_output(
            BASIN_SLOTS,
            (0..BASIN_SLOTS)
                .filter_map(|slot| basin.inventories[0].slot(slot))
                .map(BasinStack::nbt),
        )
    })
}

fn basin_at(world: World<'_>, pos: Pos) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state)
        && crate::states().is_some_and(|states| is_basin(states, state[0]))
}

/// Offer items to the input inventory. `None` means the target is a different block.
pub fn insert(world: World<'_>, pos: Pos, item: &Value, simulate: bool) -> Option<i32> {
    if !basin_at(world, pos) {
        return None;
    }
    let Some((mut basin, (stack, max))) =
        Basin::load(world, pos).zip(BasinStack::from_nbt(item).zip(max_stack(item)))
    else {
        return Some(0);
    };
    let accepted = basin.inventories[0].insert_stack(&stack, max);
    if accepted > 0 && (simulate || basin.save(world, pos)) {
        Some(accepted as i32)
    } else {
        Some(0)
    }
}

/// `CombinedInvWrapper` exposes input slots first, then output slots, to extractors.
pub fn extract(
    world: World<'_>,
    pos: Pos,
    limit: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    let limit = u32::try_from(limit).ok()?;
    if limit == 0 || !basin_at(world, pos) {
        return None;
    }
    let mut basin = Basin::load(world, pos)?;
    let mut taken = basin
        .inventories
        .iter()
        .flat_map(|inventory| (0..BASIN_SLOTS).filter_map(|slot| inventory.slot(slot)))
        .find(|item| accepts.is_none_or(|test| test(&item.nbt())))?
        .clone();
    let limit = limit.min(max_stack(&taken.nbt())?);
    taken.amount = 0;
    'inventories: for inventory in &mut basin.inventories {
        for slot in 0..BASIN_SLOTS {
            if inventory
                .slot(slot)
                .is_some_and(|item| item.same_item(&taken))
                && let Some(stack) = inventory.extract(slot, limit - taken.amount, false)
            {
                taken.amount += stack.amount;
            }
            if taken.amount == limit {
                break 'inventories;
            }
        }
    }
    (taken.amount != 0 && (simulate || basin.save(world, pos))).then(|| taken.nbt())
}

#[derive(Clone)]
pub struct Basin {
    data: HashMap<String, Value>,
    inventories: [BasinInventory; 2],
    fluid_spoutput: bool,
    item_spoutput: bool,
    pub(crate) recipe_filter: crate::filtering::Filter,
}

impl Basin {
    pub(crate) fn stacks(&self) -> impl Iterator<Item = &BasinStack> {
        self.inventories
            .iter()
            .flat_map(|inventory| (0..BASIN_SLOTS).filter_map(|slot| inventory.slot(slot)))
    }

    pub(crate) fn tooltip_contents(bytes: &[u8]) -> Option<(Vec<BasinStack>, Vec<FluidStack>)> {
        let basin = Self::from_bytes(bytes)?;
        let items = basin.stacks().cloned().collect();
        let fluids = BasinTanks::load(&basin.data)?
            .rendered_fluids()
            .cloned()
            .collect();
        Some((items, fluids))
    }

    pub fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        Self::from_bytes(&world.entity(pos)?)
    }

    /// Only a processing operation authorizes a new overflow dose.
    pub(crate) fn load_for_processing(world: World<'_>, pos: Pos) -> Option<Self> {
        let mut basin = Self::load(world, pos)?;
        let (items, fluids) = outlet::active_receiver_capabilities(world, pos, &basin.data);
        basin.item_spoutput = items;
        basin.fluid_spoutput = fluids;
        Some(basin)
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let data: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
        let mut inventories = [BasinInventory::default(), BasinInventory::output()];
        inventories[0].load(data.get("InputItems"));
        inventories[1].load(data.get("OutputItems"));
        let recipe_filter = filter::load(&data);
        Some(Self {
            data,
            inventories,
            fluid_spoutput: false,
            item_spoutput: false,
            recipe_filter,
        })
    }

    fn saved(&mut self) -> Option<Vec<u8>> {
        let [input, output] = &self.inventories;
        self.data.insert("InputItems".to_owned(), input.save());
        self.data.insert("OutputItems".to_owned(), output.save());
        fastnbt::to_bytes(&self.data).ok()
    }

    pub fn save(&mut self, world: World<'_>, pos: Pos) -> bool {
        if !self
            .saved()
            .is_some_and(|bytes| world.set_entity(pos, &bytes))
        {
            return false;
        }
        world.update_comparator_output(pos);
        true
    }

    pub(crate) fn consume(&mut self, matches: impl Fn(&BasinStack) -> bool) -> bool {
        self.take_matching_stack(matches).is_some()
    }

    pub(crate) fn take_ingredient(&mut self, matches: impl Fn(&str) -> bool) -> Option<BasinStack> {
        self.take_matching_stack(|item| matches(&item.id))
    }

    pub(crate) fn take_matching_stack(
        &mut self,
        matches: impl Fn(&BasinStack) -> bool,
    ) -> Option<BasinStack> {
        for inventory in &mut self.inventories {
            let slot = (0..BASIN_SLOTS).find(|&slot| inventory.slot(slot).is_some_and(&matches));
            if let Some(slot) = slot {
                return inventory.extract(slot, 1, false);
            }
        }
        None
    }

    pub fn put_result(&mut self, item: &Value) -> bool {
        let Some(stack) = BasinStack::from_nbt(item) else {
            return false;
        };
        if self.item_spoutput {
            return max_stack(item).is_some_and(|max| (1..=max).contains(&stack.amount))
                && outlet::queue_item(&mut self.data, item.clone());
        }
        let output = &mut self.inventories[1];
        output.allow_insertion = true;
        let accepted = output.insert_stack(&stack, max_stack(item).unwrap_or_default());
        output.allow_insertion = false;
        accepted == stack.amount
    }

    pub(crate) fn brewing_fluids(&self) -> Option<Vec<FluidStack>> {
        Some(
            BasinTanks::load(&self.data)?
                .rendered_fluids()
                .cloned()
                .collect(),
        )
    }

    pub fn consume_fluid(&mut self, matches: impl Fn(&FluidStack) -> bool, amount: u32) -> bool {
        self.modify_tanks(|tanks| tanks.drain_matching(matches, amount).then_some(()))
            .is_some()
    }

    pub fn put_fluid_result(&mut self, fluid: &FluidStack) -> bool {
        if self.fluid_spoutput {
            return outlet::queue_fluid(&mut self.data, fluid);
        }
        self.modify_tanks(|tanks| tanks.insert_result(fluid).then_some(()))
            .is_some()
    }

    fn modify_tanks<T>(&mut self, change: impl FnOnce(&mut BasinTanks) -> Option<T>) -> Option<T> {
        let mut tanks = BasinTanks::load(&self.data)?;
        let result = change(&mut tanks)?;
        tanks.store(&mut self.data);
        Some(result)
    }

    fn take_contents(&mut self) -> Vec<(usize, usize, BasinStack)> {
        self.inventories
            .iter_mut()
            .enumerate()
            .flat_map(|(inventory, stacks)| {
                (0..BASIN_SLOTS).filter_map(move |slot| {
                    Some((inventory, slot, stacks.extract(slot, u32::MAX, false)?))
                })
            })
            .collect()
    }
}

fn max_stack(item: &Value) -> Option<u32> {
    let bytes = fastnbt::to_bytes(item).ok()?;
    Some(STACKS.get()?.info(&bytes)?.max_count)
}

enum ManualPickup {
    Empty,
    Stack { paid: Vec<u8>, replacement: Vec<u8> },
}

// The released CombinedInvWrapper visits the nine input slots, then the
// nine output slots. Validate every saved slot but preserve the raw ordering
// and all unrelated fields in the entity and either inventory.
fn first_manual_slot(
    data: &HashMap<String, Value>,
    key: &str,
) -> Option<Option<(usize, Value)>> {
    let Some(inventory) = data.get(key) else {
        return Some(None);
    };
    let Value::Compound(inventory) = inventory else {
        return None;
    };
    if inventory
        .get("Size")
        .is_some_and(|size| *size != Value::Int(BASIN_SLOTS as i32))
    {
        return None;
    }
    let Some(items) = inventory.get("Items") else {
        return Some(None);
    };
    let Value::List(items) = items else {
        return None;
    };
    let mut seen = [false; BASIN_SLOTS];
    let mut first: Option<(usize, usize, Value)> = None;
    for (index, raw) in items.iter().enumerate() {
        let Value::Compound(mut item) = raw.clone() else {
            return None;
        };
        let Value::Int(slot) = item.remove("Slot")? else {
            return None;
        };
        let slot = usize::try_from(slot).ok()?;
        if std::mem::replace(seen.get_mut(slot)?, true) {
            return None;
        }
        let item = Value::Compound(item);
        let saved = BasinStack::from_nbt(&item)?;
        if saved.amount > SLOT_LIMIT || item != saved.nbt() {
            return None;
        }
        if first.as_ref().is_none_or(|(earliest, _, _)| slot < *earliest) {
            first = Some((slot, index, item));
        }
    }
    Some(first.map(|(_, index, item)| (index, item)))
}

fn manual_pickup_image(bytes: &[u8]) -> Option<ManualPickup> {
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let input = first_manual_slot(&data, "InputItems")?;
    let output = first_manual_slot(&data, "OutputItems")?;
    let Some((key, (index, item))) = input
        .map(|slot| ("InputItems", slot))
        .or_else(|| output.map(|slot| ("OutputItems", slot)))
    else {
        return Some(ManualPickup::Empty);
    };
    let Value::Compound(inventory) = data.get_mut(key)? else {
        return None;
    };
    let Value::List(items) = inventory.get_mut("Items")? else {
        return None;
    };
    items.remove(index);
    Some(ManualPickup::Stack {
        paid: fastnbt::to_bytes(&item).ok()?,
        replacement: fastnbt::to_bytes(&data).ok()?,
    })
}

fn same_saved_image(left: &[u8], right: &[u8]) -> bool {
    fastnbt::from_bytes::<HashMap<String, Value>>(left)
        .ok()
        .zip(fastnbt::from_bytes::<HashMap<String, Value>>(right).ok())
        .is_some_and(|(left, right)| left == right)
}

fn play_pickup(world: World<'_>, pos: Pos) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.item.pickup",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.2,
            1.0 + next_int(100) as f32 / 100.0,
        );
    }
}

fn settle_manual_pickup(context: &UseBlock<'_>, player: Entity<'_>) -> BlockUseResult {
    let world = context.world;
    let pos = context.position;
    let Some(mut expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    let Some(states) = crate::states() else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state || !is_basin(states, expected.state) {
        return BlockUseResult::Consume;
    }
    let Ok(api) = player_transactions::require_durable_block_overflow_give() else {
        return BlockUseResult::Consume;
    };
    let mut given = false;
    let mut refused = false;
    for _ in 0..2 * BASIN_SLOTS {
        let Some(image) = manual_pickup_image(&expected.nbt) else {
            refused = true;
            break;
        };
        let ManualPickup::Stack { paid, replacement } = image else {
            break;
        };
        if !api.give_block(
            world,
            player,
            &paid,
            BlockEntityEdit {
                position: pos,
                expected: &expected,
                replacement: &replacement,
            },
        ) {
            refused = true;
            break;
        }
        given = true;
        // Each paid source is committed before proceeding to the next slot.
        // Never reinterpret a changed cell or accept newly arrived items.
        let Some(current) = world.entity_snapshot(pos) else {
            break;
        };
        if current.state != expected.state
            || current.incarnation != expected.incarnation
            || !same_saved_image(&current.nbt, &replacement)
        {
            break;
        }
        expected = current;
    }
    if given {
        if world.block_state(pos) == Some(context.state) {
            world.update_comparator_output(pos);
        }
        play_pickup(world, pos);
    }
    if refused && !given {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Success
    }
}

// Native normal_use has an empty borrowed representation even if the real
// selected slot is not empty. Do not re-enter the filter or the old fallback.
pub(crate) fn pickup_without_item(context: &UseBlock<'_>, player: Entity<'_>) -> BlockUseResult {
    let Some(inventory) = player_transactions::require_archive_transfers()
        .ok()
        .and_then(|api| api.snapshot(player))
    else {
        return BlockUseResult::Consume;
    };
    let Some(selected) = inventory.slots.get(usize::from(inventory.selected)) else {
        return BlockUseResult::Consume;
    };
    if selected.is_empty() {
        settle_manual_pickup(context, player)
    } else {
        BlockUseResult::Pass
    }
}

fn settle_direct_container(
    context: &UseBlock<'_>,
    expected_hand: &[u8],
    output: &Value,
    before: &Basin,
    after: &Basin,
) -> BlockUseResult {
    let (world, pos) = (context.world, context.position);
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Fail;
    };
    if expected.state != context.state
        || !crate::states().is_some_and(|states| is_basin(states, expected.state))
        || fastnbt::from_bytes::<HashMap<String, Value>>(&expected.nbt)
            .ok()
            .as_ref()
            != Some(&before.data)
    {
        return BlockUseResult::Fail;
    }
    let Some(replacement) = BasinTanks::manual_changed_image(&before.data, &after.data) else {
        return BlockUseResult::Fail;
    };
    let Ok(output) = fastnbt::to_bytes(output) else {
        return BlockUseResult::Fail;
    };
    if !context.compare_hand_block(expected_hand, &output, &expected, &replacement) {
        return BlockUseResult::Fail;
    }
    world.update_comparator_output(pos);
    BlockUseResult::Success
}

pub fn use_item_on(context: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = filter::use_plate(context) {
        return result;
    }
    let (world, pos) = (context.world, context.position);
    let Some(mut basin) = Basin::load(world, pos) else {
        return BlockUseResult::Pass;
    };
    if let Some(bytes) = context.stack.read() {
        let Ok(item) = fastnbt::from_bytes::<Value>(&bytes) else {
            return BlockUseResult::Pass;
        };
        let mut before = basin.clone();
        let Some(container) = basin.modify_tanks(|tanks| tanks.use_held(&item)) else {
            return if is_container(&item) {
                BlockUseResult::Success
            } else {
                BlockUseResult::TryEmptyHand
            };
        };
        // A genuine different-ID one-count main-hand exchange can publish
        // its actual fluid and held afterimages in a single existing journal.
        if context.with_item
            && context.main_hand
            && !context.creative
            && context
                .player
                .is_some_and(|player| !player.is_simulated_player())
            && context.stack.count() == 1
            && let Some(output) = container.as_ref()
            && let (Some(input_id), Some(output_id)) = (
                crate::processing_recipes::item_id(&item),
                crate::processing_recipes::item_id(output),
            )
            && input_id != output_id
        {
            return settle_direct_container(context, &bytes, output, &before, &basin);
        }
        if !basin.save(world, pos) {
            return BlockUseResult::Fail;
        }
        if !container_exchange(context, container) {
            before.save(world, pos);
            return BlockUseResult::Fail;
        }
        return BlockUseResult::Success;
    }
    if context.main_hand
        && !context.creative
        && let Some(player) = context.player
        && !player.is_simulated_player()
    {
        // This real main-hand pass is handled by the dedicated normal-use
        // route without re-entering the filter or the legacy fallback.
        return if context.with_item {
            BlockUseResult::TryEmptyHand
        } else {
            pickup_without_item(context, player)
        };
    }
    let mut holding = basin.take_contents();
    if holding.is_empty() {
        return BlockUseResult::Success;
    }
    if !basin.save(world, pos) {
        return BlockUseResult::Fail;
    }
    let attempted = holding.len();
    holding.retain(|(_, _, item)| {
        !fastnbt::to_bytes(&item.nbt()).is_ok_and(|bytes| context.give(&bytes))
    });
    let given = holding.len() != attempted;
    if !holding.is_empty() {
        for (inventory, slot, item) in holding {
            basin.inventories[inventory].restore_slot(slot, item);
        }
        basin.save(world, pos);
    }
    if given {
        play_pickup(world, pos);
    }
    BlockUseResult::Success
}

pub fn on_landed(world: World<'_>, pos: Pos, entity: Entity<'_>) {
    let Some(view) = entity.view() else { return };
    if entity.flags() & ENTITY_ALIVE == 0
        || !view.on_ground
        || view.motion[1] > 0.0
        || view.position.map(|coord| coord.floor() as i32) != [pos.x, pos.y, pos.z]
    {
        return;
    }
    let Some(stacks) = STACKS.get() else { return };
    let Some(bytes) = stacks.entity_stack(entity) else {
        return;
    };
    let Some(max) = stacks.info(&bytes).map(|info| info.max_count) else {
        return;
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(&bytes) else {
        return;
    };
    let Some(mut stack) = BasinStack::from_nbt(&item) else {
        return;
    };
    let Some(mut basin) = Basin::load(world, pos) else {
        return;
    };
    let before = basin.clone();
    let accepted = basin.inventories[0].insert_stack(&stack, max);
    if accepted == 0 {
        return;
    }
    stack.amount -= accepted;
    let bytes = if stack.amount == 0 {
        Vec::new()
    } else {
        let Ok(bytes) = fastnbt::to_bytes(&stack.nbt()) else {
            return;
        };
        bytes
    };
    if basin.save(world, pos) && !stacks.set_entity_stack(entity, &bytes) {
        let mut before = before;
        before.save(world, pos);
    }
}

pub fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(states) = crate::states() else {
        return;
    };
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !is_basin(states, event.previous)
        || is_basin(states, event.state)
    {
        return;
    }
    let Some((mut basin, stacks)) = Basin::load(world, event.position).zip(STACKS.get()) else {
        return;
    };
    outlet::drop_items_on_removal(world, event.position, &basin.data);
    filter::drop_installed(world, event.position, &basin.recipe_filter);
    for (_, _, stack) in basin.take_contents() {
        if let Ok(bytes) = fastnbt::to_bytes(&stack.nbt()) {
            stacks.spawn(world, center(event.position), [0.0, 0.125, 0.0], &bytes);
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

#[cfg(test)]
mod manual_pickup_tests {
    use super::{ManualPickup, Value, manual_pickup_image};
    use std::collections::HashMap;

    fn saved() -> HashMap<String, Value> {
        let Value::Compound(data) = fastnbt::nbt!({
            "id": "create:basin", "x": 8i32, "y": 149i32, "z": 10i32,
            "future": 93i32,
            "InputItems": {"Size": 9i32, "future_input": 94i32, "Items": [
                {"Slot": 4i32, "id": "minecraft:brick", "count": 2i32,
                 "components": {"minecraft:custom_data": {"Mark": 2i32}}},
                {"Slot": 1i32, "id": "minecraft:amethyst_shard", "count": 3i32,
                 "components": {"minecraft:custom_data": {"Mark": 1i32}}}
            ]},
            "OutputItems": {"Size": 9i32, "future_output": 95i32, "Items": [
                {"Slot": 0i32, "id": "minecraft:iron_block", "count": 1i32}
            ]},
            "InputTanks": [{"TankContent": {"Fluid": {"id": "minecraft:water", "amount": 1000i32}}}]
        }) else {
            panic!("saved basin");
        };
        data
    }

    fn items<'a>(data: &'a mut HashMap<String, Value>, key: &str) -> &'a mut Vec<Value> {
        let Value::Compound(inventory) = data.get_mut(key).unwrap() else {
            panic!("inventory");
        };
        let Value::List(items) = inventory.get_mut("Items").unwrap() else {
            panic!("items");
        };
        items
    }

    #[test]
    fn manual_pickup_uses_physical_input_then_output_order_without_normalizing() {
        let mut expected = saved();
        let mut bytes = fastnbt::to_bytes(&expected).unwrap();
        for (key, index) in [("InputItems", 1), ("InputItems", 0), ("OutputItems", 0)] {
            let ManualPickup::Stack { paid, replacement } = manual_pickup_image(&bytes).unwrap()
            else {
                panic!("saved stack");
            };
            let Value::Compound(mut item) = items(&mut expected, key).remove(index) else {
                panic!("item");
            };
            item.remove("Slot");
            assert_eq!(fastnbt::from_bytes::<Value>(&paid).unwrap(), Value::Compound(item));
            assert_eq!(
                fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap(),
                expected
            );
            bytes = replacement;
        }
        assert!(matches!(
            manual_pickup_image(&bytes),
            Some(ManualPickup::Empty)
        ));
    }

    #[test]
    fn manual_pickup_rejects_duplicate_slots_and_unknown_item_shape() {
        let mut malformed = saved();
        let slots = items(&mut malformed, "OutputItems");
        slots.push(slots[0].clone());
        assert!(manual_pickup_image(&fastnbt::to_bytes(&malformed).unwrap()).is_none());
        let mut malformed = saved();
        let Value::Compound(stack) = &mut items(&mut malformed, "InputItems")[0] else {
            panic!("stack");
        };
        stack.insert("future_item".into(), Value::Int(96));
        assert!(manual_pickup_image(&fastnbt::to_bytes(&malformed).unwrap()).is_none());
    }
}
