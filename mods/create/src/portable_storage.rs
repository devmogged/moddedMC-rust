//! Item access to a docked contraption's exposed mounted inventories.

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    item_input::{Offer, OutputQuery, Take},
};

use crate::{
    Kinetics, STACKS, WORLDS,
    belt_inventory::{count, with_count},
    contraption::{Blocks, PaletteEntry},
    filtering::same_item,
    portable_interface::{Controller, actuator_bodies, is_storage},
};

pub(crate) const HOST_OUTPUT_SLOTS: u32 = 256;
const CHEST_SLOTS: usize = 27;

fn access<T>(
    world: World<'_>,
    kinetics: &mut Kinetics,
    port: Pos,
    simulate: bool,
    transfer: impl FnOnce(&mut Blocks) -> Option<T>,
) -> Option<T> {
    let owner = kinetics.portable_interfaces.controller(port)?;
    let mut state = [0];
    if !world.read(&[port], &mut state) || !is_storage(state[0]) {
        return None;
    }
    let now = world.game_time()?;
    let docked = |body: &&mut Blocks| {
        body.docks.values().any(|dock| {
            dock.native_target(world, now)
                .is_some_and(|(target, _)| target == port)
        })
    };
    let body = match owner {
        Controller::Actuator(pos) => actuator_bodies(kinetics.bes.get_mut(&pos)?).find(docked),
        Controller::Train(id) => kinetics
            .train_runtime
            .dock_bodies()
            .filter_map(|(owner, body)| (owner == id).then_some(body))
            .find(docked),
    }?;
    let result = transfer(body)?;
    if !simulate {
        for dock in body.docks.values_mut() {
            dock.keep_native_alive(port);
        }
        match owner {
            Controller::Actuator(pos) => kinetics.bes.get_mut(&pos)?.dirty = true,
            Controller::Train(id) => kinetics
                .train_runtime
                .save_dock_cargo(world, std::iter::once(id)),
        }
    }
    Some(result)
}

pub(crate) fn insert(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &Value,
    simulate: bool,
) -> Option<i32> {
    if !kinetics.portable_interfaces.storage_at(pos) {
        return None;
    }
    let accepted = access(world, kinetics, pos, simulate, |body| {
        let bytes = fastnbt::to_bytes(item).ok()?;
        let max = STACKS.get()?.info(&bytes)?.max_count as i32;
        let moved = count(item) - body.insert_mounted_items(item, max, simulate);
        (moved > 0).then_some(moved)
    });
    Some(accepted.unwrap_or(0))
}

fn slot_count(block: &PaletteEntry) -> usize {
    match block.name.as_str() {
        crate::item_vault::ID => crate::item_vault::SLOTS,
        crate::creative_crate::ID | crate::depot::ID => 1,
        name if crate::toolbox::blocks().any(|id| id == name) => crate::toolbox::SLOTS,
        _ if block.is_simple_mounted_storage() => CHEST_SLOTS,
        _ => 0,
    }
}

fn physical_slot(item: &Value) -> Option<usize> {
    let Value::Compound(fields) = item else {
        return None;
    };
    match fields.get("Slot")? {
        Value::Byte(slot) => usize::try_from(*slot).ok(),
        Value::Int(slot) => usize::try_from(*slot).ok(),
        _ => None,
    }
}

fn take_slot(
    block: &PaletteEntry,
    tag: &mut std::collections::HashMap<String, Value>,
    slot: usize,
    limit: i32,
    simulate: bool,
    accepts: impl Fn(&Value) -> bool,
) -> Option<Value> {
    match block.name.as_str() {
        crate::item_vault::ID => {
            crate::item_vault::mounted::take(tag, slot, limit, simulate, accepts)
        }
        crate::depot::ID => crate::depot::take_mounted(tag, limit, simulate, accepts),
        name if crate::toolbox::blocks().any(|id| id == name) => {
            crate::toolbox::take_mounted(tag, slot, limit, simulate, accepts)
        }
        crate::creative_crate::ID => {
            let item = crate::creative_crate::mounted_sample(tag).filter(|item| accepts(item))?;
            let max = STACKS
                .get()?
                .info(&fastnbt::to_bytes(item).ok()?)?
                .max_count as i32;
            Some(with_count(item, limit.min(max)))
        }
        _ if block.is_simple_mounted_storage() => {
            let Value::List(items) = tag.get_mut("Items")? else {
                return None;
            };
            let (index, item) = items
                .iter()
                .enumerate()
                .find(|(_, item)| physical_slot(item) == Some(slot))?;
            let Value::Compound(mut fields) = item.clone() else {
                return None;
            };
            fields.remove("Slot");
            let stack = Value::Compound(fields);
            let amount = count(&stack).min(limit);
            if amount <= 0 || !accepts(&stack) {
                return None;
            }
            let result = with_count(&stack, amount);
            if !simulate {
                let remaining = count(&stack) - amount;
                if remaining == 0 {
                    items.remove(index);
                } else if let Value::Compound(fields) = &mut items[index] {
                    fields.insert("count".into(), Value::Int(remaining));
                }
            }
            Some(result)
        }
        _ => None,
    }
}

/// The exposed mounted-storage fuel wrapper excludes vaults (fuel blacklist)
/// and internal dispensers. Internal stores have no portable slots here.
fn fuel_storage(entry: &PaletteEntry) -> bool {
    entry.name != crate::item_vault::ID && slot_count(entry) != 0
}

type Fuel = (u32, Option<(Value, i32)>);

/// Consume at most one furnace fuel item from this carriage, returning its
/// crafting remainder to the same eligible mounted inventories.
pub(crate) fn burn_fuel(body: &mut Blocks) -> u32 {
    let Some(stacks) = STACKS.get() else { return 0 };
    consume_fuel(body, |item| {
        let (ticks, remainder) = stacks.fuel(&fastnbt::to_bytes(item).ok()?)?;
        let remainder = if remainder.is_empty() {
            None
        } else {
            let max = stacks.info(&remainder)?.max_count as i32;
            Some((fastnbt::from_bytes(&remainder).ok()?, max))
        };
        Some((ticks, remainder))
    })
}

fn consume_fuel(body: &mut Blocks, lookup: impl Fn(&Value) -> Option<Fuel>) -> u32 {
    let fuel = body.block_list.iter_mut().find_map(|block| {
        let entry = body.palette.get(block.palette_index())?;
        if !fuel_storage(entry) {
            return None;
        }
        let tag = block.nbt.as_mut()?;
        for slot in 0..slot_count(entry) {
            let Some(sample) = take_slot(entry, tag, slot, 1, true, |_| true) else {
                continue;
            };
            let Some((ticks, remainder)) = lookup(&sample).filter(|(ticks, _)| *ticks > 0) else {
                continue;
            };
            if take_slot(entry, tag, slot, 1, false, |_| true).is_some() {
                return Some((ticks, remainder));
            }
        }
        None
    });
    let Some((ticks, remainder)) = fuel else {
        return 0;
    };
    if let Some((item, max)) = remainder {
        // Create inserts the crafting remainder in the same fuel wrapper.
        body.insert_mounted_items_where(&item, max, false, fuel_storage);
    }
    ticks
}

pub(crate) fn extract(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    amount: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    if amount <= 0 || !kinetics.portable_interfaces.storage_at(pos) {
        return None;
    }
    access(world, kinetics, pos, simulate, |body| {
        extract_mounted(body, amount, simulate, accepts)
    })
}

// The released ItemHelper UPTO path is shared by portable storage and
// mounted dispensing; private nine-slot inventories are not exposed here.
pub(crate) fn extract_mounted(
    body: &mut Blocks,
    amount: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    if amount <= 0 {
        return None;
    }
    let mut stack = None;
    let mut total = 0;
    let mut limit = amount;
    'blocks: for block in &mut body.block_list {
        let entry = body.palette.get(block.palette_index())?;
        let Some(tag) = &mut block.nbt else { continue };
        for slot in 0..slot_count(entry) {
            let matches = |item: &Value| {
                accepts.is_none_or(|accepts| accepts(item))
                    && stack
                        .as_ref()
                        .is_none_or(|first| same_item(first, item, true))
            };
            let Some(sample) = take_slot(entry, tag, slot, 1, true, matches) else {
                continue;
            };
            if stack.is_none() {
                let info = STACKS.get()?.info(&fastnbt::to_bytes(&sample).ok()?)?;
                limit = limit.min(info.max_count as i32);
            }
            if let Some(item) = take_slot(entry, tag, slot, limit - total, simulate, matches) {
                total += count(&item);
                stack = Some(item);
                if total == limit {
                    break 'blocks;
                }
            }
        }
    }
    stack.map(|item| with_count(&item, total))
}

pub(crate) fn receive(offer: Offer<'_>) -> u32 {
    let moved = || {
        let item = fastnbt::from_bytes::<Value>(offer.stack).ok()?;
        let mut worlds = WORLDS.try_lock().ok()?;
        let kinetics = worlds.as_mut()?.get_mut(&offer.world.id())?;
        insert(
            offer.world,
            kinetics,
            offer.position,
            &with_count(&item, 1),
            offer.simulate,
        )
    };
    moved().unwrap_or(0) as u32
}

pub(crate) fn extract_one(take: Take<'_>) -> Option<Vec<u8>> {
    let mut worlds = WORLDS.try_lock().ok()?;
    let kinetics = worlds.as_mut()?.get_mut(&take.world.id())?;
    let expected = take
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    let simulate = expected.is_none();
    let mut slot = take.slot as usize;
    let item = access(take.world, kinetics, take.position, simulate, |body| {
        for block in &mut body.block_list {
            let entry = body.palette.get(block.palette_index())?;
            let Some(tag) = &mut block.nbt else { continue };
            let slots = slot_count(entry);
            if slot < slots {
                return take_slot(entry, tag, slot, 1, simulate, |item| {
                    expected
                        .as_ref()
                        .is_none_or(|sample| same_item(sample, item, true))
                });
            }
            slot -= slots;
        }
        None
    })?;
    fastnbt::to_bytes(&item).ok()
}

pub(crate) fn output_candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    let Ok(mut worlds) = WORLDS.try_lock() else {
        return;
    };
    let Some(kinetics) = worlds
        .as_mut()
        .and_then(|worlds| worlds.get_mut(&query.world.id()))
    else {
        return;
    };
    let _ = access(query.world, kinetics, query.position, true, |body| {
        visit_slots(body, |slot, _, _| emit(slot));
        Some(())
    });
}

/// The portable interface and train schedule share the exposed item slots.
/// A creative crate supplies a full stack even when its filter holds a single item.
pub(crate) fn visit_slots(body: &Blocks, mut emit: impl FnMut(u32, &Value, bool)) {
    let mut base = 0;
    for block in &body.block_list {
        let Some(entry) = body.palette.get(block.palette_index()) else {
            return;
        };
        let Some(tag) = &block.nbt else { continue };
        let mut slot = |slot: usize, item: &Value| emit(base + slot as u32, item, false);
        match entry.name.as_str() {
            crate::item_vault::ID => crate::item_vault::mounted::occupied_slots(tag, &mut slot),
            crate::creative_crate::ID => {
                if let Some(sample) = crate::creative_crate::mounted_sample(tag) {
                    emit(base, sample, true);
                }
            }
            crate::depot::ID => {
                if let Some(held) = crate::depot::mounted_stack(tag) {
                    slot(0, &held.item);
                }
            }
            name if crate::toolbox::blocks().any(|id| id == name) => {
                crate::toolbox::mounted_occupied_slots(tag, &mut slot)
            }
            _ if entry.is_simple_mounted_storage() => {
                if let Some(Value::List(items)) = tag.get("Items") {
                    for item in items {
                        if count(item) > 0
                            && let Some(n) = physical_slot(item).filter(|&n| n < CHEST_SLOTS)
                        {
                            slot(n, item);
                        }
                    }
                }
            }
            _ => {}
        }
        base += slot_count(entry) as u32;
    }
}
