//! Item access to a docked contraption's exposed mounted inventories.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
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

// These ordinary hand offers are deliberately separate from the live one-item
// automation callbacks. A single loaded, detached native Barrel is the only
// supported physical receiving bank, and the payer/owner commit happens above.
pub(crate) struct HatchDeposit {
    pub(crate) controller: Pos,
    pub(crate) expected: EntitySnapshot,
    pub(crate) data: crate::bearing::BearingData,
    pub(crate) next: Vec<u8>,
}

fn ordinary_hatch_owner(world: World<'_>, kinetics: &mut Kinetics, port: Pos) -> Option<Pos> {
    if kinetics.train_runtime.pending_native_dock_at(world, port) {
        return None;
    }
    let now = world.game_time()?;
    let mut owner = None;
    let actuators = kinetics.bes.iter_mut().flat_map(|(&pos, be)| {
        actuator_bodies(be).map(move |body| (Controller::Actuator(pos), body))
    });
    let trains = kinetics.train_runtime.dock_bodies()
        .map(|(id, body)| (Controller::Train(id), body));
    for (controller, body) in actuators.chain(trains) {
        for dock in body.docks.values() {
            if dock.native_target(world, now).is_some_and(|(target, _)| target == port)
                && owner.replace(controller).is_some()
            {
                return None;
            }
        }
    }
    let Controller::Actuator(controller) = owner? else {
        return None;
    };
    (kinetics.portable_interfaces.controller(port) == Some(Controller::Actuator(controller)))
        .then_some(controller)
}

pub(crate) fn prepare_hatch_deposit(
    world: World<'_>,
    kinetics: &mut Kinetics,
    port: Pos,
    port_state: u32,
    item: &Value,
) -> Option<Option<HatchDeposit>> {
    if !crate::portable_interface::connected_standard_storage(port_state)
        || !kinetics.portable_interfaces.storage_at(port)
        || count(item) != 1
    {
        return None;
    }
    let controller = ordinary_hatch_owner(world, kinetics, port)?;
    let crate::bearing::HatchBody { expected, mut data, mut saved } =
        crate::bearing::prepare_hatch_body(
            world, kinetics, controller, port, crate::bearing::HatchDock::Storage,
        )?;
    let body = data.mounted_blocks()?;
    if body.block_list.len() != 2 {
        return None;
    }
    let (index, _) = body.block_list.iter().enumerate().find(|(_, block)| {
        body.palette.get(block.palette_index()).is_some_and(|entry|
            entry.name == "minecraft:barrel")
    })?;
    let other = body.block_list.get(1 - index)?;
    if body.palette.get(other.palette_index())?.name != crate::portable_interface::STORAGE {
        return None;
    }
    let tag = body.block_list.get_mut(index)?.nbt.as_mut()?;
    if !insert_hatch_barrel(tag, item, native_hatch_stack_limit)? {
        return Some(None);
    }
    for dock in body.docks.values_mut() {
        dock.keep_native_alive(port);
    }
    let next = crate::bearing::complete_hatch_image(&data, &mut saved)?;
    Some(Some(HatchDeposit { controller, expected, data, next }))
}

fn native_hatch_stack_limit(item: &Value) -> Option<i32> {
    let Value::Compound(expected) = item else {
        return None;
    };
    let Value::Int(count) = expected.get("count")? else {
        return None;
    };
    if !expected.keys().all(|key| matches!(key.as_str(), "id" | "count" | "components"))
        || !matches!(expected.get("id"), Some(Value::String(id)) if !id.is_empty())
        || *count <= 0
    {
        return None;
    }
    let raw = fastnbt::to_bytes(item).ok()?;
    let stacks = STACKS.get()?;
    let info = stacks.info(&raw)?;
    if info.count != u32::try_from(*count).ok()? || info.count > info.max_count {
        return None;
    }
    let converted = stacks.damage(&raw, 0)?;
    let mut actual: HashMap<String, Value> = fastnbt::from_bytes(&converted).ok()?;
    let mut expected = expected.clone();
    moddedmc_block_components::stack_images::omit_empty_patch(&mut expected);
    moddedmc_block_components::stack_images::omit_empty_patch(&mut actual);
    (actual == expected).then_some(i32::try_from(info.max_count).ok()?)
}

/// One exact physically paid singleton. The release scans physical slots in
/// order, merging before filling the first empty. Preserve the actual raw
/// list order and unrelated Barrel data; malformed rows refuse before writing.
fn insert_hatch_barrel(
    tag: &mut HashMap<String, Value>,
    item: &Value,
    limit: impl Fn(&Value) -> Option<i32>,
) -> Option<bool> {
    if tag.get("id") != Some(&Value::String("minecraft:barrel".into()))
        || ["LootTable", "LootTableSeed", "Lock", "lock", "x", "y", "z"]
            .iter().any(|key| tag.contains_key(*key))
        || count(item) != 1
    {
        return None;
    }
    let Value::Compound(offered) = item else {
        return None;
    };
    let maximum = limit(item)?;
    if maximum < 1 {
        return None;
    }
    let Value::List(items) = tag.get_mut("Items")? else {
        return None;
    };
    let mut slots = [None; CHEST_SLOTS];
    for (index, row) in items.iter().enumerate() {
        let Value::Compound(mut stack) = row.clone() else {
            return None;
        };
        let Value::Byte(slot) = stack.remove("Slot")? else {
            return None;
        };
        let target = slots.get_mut(usize::try_from(slot).ok()?)?;
        let stack = Value::Compound(stack);
        let cap = limit(&stack)?;
        if count(&stack) <= 0 || count(&stack) > cap || target.replace(index).is_some() {
            return None;
        }
    }
    let merge = slots.iter().flatten().copied().find(|&index|
        same_item(&items[index], item, true) && count(&items[index]) < maximum);
    if let Some(index) = merge {
        let amount = count(&items[index]) + 1;
        let Value::Compound(row) = &mut items[index] else {
            return None;
        };
        row.insert("count".into(), Value::Int(amount));
        return Some(true);
    }
    let Some(slot) = slots.iter().position(Option::is_none) else {
        return Some(false);
    };
    let mut row = offered.clone();
    moddedmc_block_components::stack_images::ensure_native_patch(&mut row)?;
    row.insert("Slot".into(), Value::Byte(i8::try_from(slot).ok()?));
    items.push(Value::Compound(row));
    Some(true)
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

#[cfg(test)]
mod hatch_tests {
    use super::*;

    fn input(marker: i32, amount: i32) -> Value {
        fastnbt::nbt!({"id":"minecraft:iron_ingot", "count":amount,
            "components":{"minecraft:custom_data":{"Hatch":marker}}})
    }

    fn row(slot: i8, marker: i32, count: i32) -> Value {
        let Value::Compound(mut row) = input(marker, count) else {
            panic!("test stack is a compound")
        };
        row.insert("Slot".into(), Value::Byte(slot));
        Value::Compound(row)
    }

    fn bank(rows: Vec<Value>) -> HashMap<String, Value> {
        HashMap::from([
            ("id".into(), Value::String("minecraft:barrel".into())),
            ("Items".into(), Value::List(rows)),
            ("Unrelated".into(), Value::Long(47)),
        ])
    }

    #[test]
    fn ordinary_hatch_merges_first_physical_slot_then_first_free() {
        let mut tag = bank(vec![row(8, 1, 9), row(2, 1, 63)]);
        assert_eq!(insert_hatch_barrel(&mut tag, &input(1, 1), |_| Some(64)), Some(true));
        assert_eq!(tag, bank(vec![row(8, 1, 9), row(2, 1, 64)]));
        assert_eq!(insert_hatch_barrel(&mut tag, &input(2, 1), |_| Some(64)), Some(true));
        assert_eq!(tag, bank(vec![row(8, 1, 9), row(2, 1, 64), row(0, 2, 1)]));
    }

    #[test]
    fn ordinary_hatch_refuses_full_or_invalid_barrel_without_writing() {
        let mut full = bank((0..27).map(|slot| row(slot, 1, 64)).collect());
        let old = full.clone();
        assert_eq!(insert_hatch_barrel(&mut full, &input(2, 1), |_| Some(64)), Some(false));
        assert_eq!(full, old);
        let mut duplicate = bank(vec![row(0, 1, 2), row(0, 2, 3)]);
        let old = duplicate.clone();
        assert_eq!(insert_hatch_barrel(&mut duplicate, &input(1, 1), |_| Some(64)), None);
        assert_eq!(duplicate, old);
        let mut bad_count = bank(vec![row(0, 1, 65)]);
        let old = bad_count.clone();
        assert_eq!(insert_hatch_barrel(&mut bad_count, &input(2, 1), |_| Some(64)), None);
        assert_eq!(bad_count, old);
        let mut locked = bank(Vec::new());
        locked.insert("lock".into(), Value::String("test".into()));
        let old = locked.clone();
        assert_eq!(insert_hatch_barrel(&mut locked, &input(1, 1), |_| Some(64)), None);
        assert_eq!(locked, old);
        assert_eq!(insert_hatch_barrel(&mut full, &input(1, 2), |_| Some(64)), None);
        assert_eq!(full, bank((0..27).map(|slot| row(slot, 1, 64)).collect()));
    }
}
