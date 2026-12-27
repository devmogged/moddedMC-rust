//! Create 6.0.10 registers its combined Basin inventories on every physical face.
use super::{BASIN_SLOTS, Basin, BasinStack, max_stack};
use crate::release_machine_owners::BASIN_ITEM_PORTS;
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry, containers,
    item_input::{HopperTransfer, Offer, Take},
};

pub(crate) const SLOTS: u32 = (BASIN_SLOTS * 2) as u32;
pub(crate) fn matches(state: u32) -> bool {
    crate::states().is_some_and(|all| super::is_basin(all, state))
}

pub(crate) fn register(reg: &mut Registry<'_>, hopper: bool) -> Result<(), RegistrationError> {
    super::super::fluids::basin_tanks::interop::register(reg)?;
    if !hopper {
        return Ok(());
    }
    let insert = containers::require_journaled_insert().ok();
    let extract = containers::require_journaled_extract().ok();
    if let Some(insert) = insert {
        insert.register(reg, &BASIN_ITEM_PORTS, plan_insert)?;
    }
    if let Some(extract) = extract {
        extract.register(reg, &BASIN_ITEM_PORTS, plan_extract)?;
    }
    if insert.is_some()
        && extract.is_some()
        && let Ok(snapshots) = containers::require_snapshot_item_plans()
    {
        snapshots.register_view(reg, &BASIN_ITEM_PORTS, snapshot_view)?;
    }
    Ok(())
}

fn snapshot_view(
    query: containers::ItemSnapshotQuery<'_>,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    if query.face >= 6 || !matches(query.state) {
        return None;
    }
    snapshot_rows(query.entity, emit)
}

/// The same physical input/output indices as the journaled extract plan.
/// Reject any present inventory the ordinary loader would silently normalize
/// (duplicate/out-of-range slots, malformed stacks or unrecognized fields).
fn snapshot_rows(entity: &[u8], emit: &mut dyn FnMut(u32, &[u8])) -> Option<u32> {
    let basin = Basin::from_bytes(entity)?;
    for (key, inventory) in ["InputItems", "OutputItems"]
        .into_iter()
        .zip(&basin.inventories)
    {
        if basin
            .data
            .get(key)
            .is_some_and(|saved| saved != &inventory.save())
        {
            return None;
        }
    }
    for (bank, inventory) in basin.inventories.iter().enumerate() {
        for slot in 0..BASIN_SLOTS {
            if let Some(stack) = inventory.slot(slot) {
                let index = u32::try_from(bank * BASIN_SLOTS + slot).ok()?;
                let raw = fastnbt::to_bytes(&stack.nbt()).ok()?;
                emit(index, &raw);
            }
        }
    }
    Some(SLOTS)
}

fn credit(basin: &mut Basin, raw: &[u8]) -> Option<()> {
    let item: Value = fastnbt::from_bytes(raw).ok()?;
    let stack = BasinStack::from_nbt(&item)?;
    let max = max_stack(&item)?;
    (stack.amount != 0 && basin.inventories[0].insert_stack(&stack, max) == stack.amount)
        .then_some(())
}
fn debit(basin: &mut Basin, slot: u32) -> Option<BasinStack> {
    let n = usize::try_from(slot).ok()?;
    basin
        .inventories
        .get_mut(n / BASIN_SLOTS)?
        .extract(n % BASIN_SLOTS, 1, false)
}
fn plan_insert(plan: containers::InsertPlan<'_>) -> Option<Vec<u8>> {
    if plan.face >= 6 || !matches(plan.state) {
        return None;
    }
    let mut basin = Basin::from_bytes(plan.entity)?;
    credit(&mut basin, plan.stack)?;
    basin.saved()
}
fn plan_extract(plan: containers::ExtractPlan<'_>) -> Option<containers::ExtractedItem> {
    if plan.face >= 6 || !matches(plan.state) {
        return None;
    }
    let mut basin = Basin::from_bytes(plan.entity)?;
    let one = debit(&mut basin, plan.slot)?;
    Some(containers::ExtractedItem {
        entity: basin.saved()?,
        stack: fastnbt::to_bytes(&one.nbt()).ok()?,
    })
}
pub(crate) fn offer(offer: Offer<'_>, transfer: Option<&HopperTransfer<'_>>) -> u32 {
    (|| {
        let before = offer
            .world
            .entity_snapshot(offer.position)
            .filter(|e| e.state == offer.state)?;
        // ItemInput (including Hopper/Dropper settlement) promises one item.
        let offered = BasinStack::from_nbt(&fastnbt::from_bytes(offer.stack).ok()?)?;
        if offered.amount != 1 {
            return None;
        }
        let mut basin = Basin::from_bytes(&before.nbt)?;
        credit(&mut basin, offer.stack)?;
        if !offer.simulate {
            if !crate::millstone::finish_machine_item(
                offer.world,
                offer.position,
                &before,
                &basin.saved()?,
                transfer,
            ) {
                return None;
            }
            offer.world.update_comparator_output(offer.position);
        }
        Some(1)
    })()
    .unwrap_or(0)
}

pub(crate) fn take(take: Take<'_>, transfer: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    let before = take
        .world
        .entity_snapshot(take.position)
        .filter(|e| e.state == take.state)?;
    let mut basin = Basin::from_bytes(&before.nbt)?;
    let one = debit(&mut basin, take.slot)?;
    if let Some(expected) = take.expected {
        let want = BasinStack::from_nbt(&fastnbt::from_bytes(expected).ok()?)?;
        if want.amount != 1
            || !one.same_item(&want)
            || !crate::millstone::finish_machine_item(
                take.world,
                take.position,
                &before,
                &basin.saved()?,
                transfer,
            )
        {
            return None;
        }
        take.world.update_comparator_output(take.position);
    }
    fastnbt::to_bytes(&one.nbt()).ok()
}

#[cfg(test)]
mod tests {
    use super::{BASIN_SLOTS, Basin, BasinStack, SLOTS, debit, snapshot_rows};
    use fastnbt::Value;
    use std::collections::HashMap;

    #[test]
    fn snapshot_rows_preserve_physical_indices_and_exact_stack_components() -> Result<(), &'static str>
    {
        let plain = BasinStack {
            id: "minecraft:bucket".to_owned(),
            amount: 1,
            components: None,
        };
        let marked = BasinStack {
            id: "minecraft:bucket".to_owned(),
            amount: 2,
            components: Some(Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(HashMap::from([("Marker".to_owned(), Value::Int(770))])),
            )]))),
        };
        let empty = fastnbt::to_bytes(&HashMap::<String, Value>::new()).map_err(|_| "empty")?;
        let mut basin = Basin::from_bytes(&empty).ok_or("basin")?;
        basin.inventories[0].restore_slot(1, plain.clone());
        basin.inventories[1].restore_slot(2, marked.clone());
        let before = basin.saved().ok_or("before")?;
        let mut rows = Vec::new();
        assert_eq!(
            snapshot_rows(&before, &mut |slot, raw| rows.push((slot, raw.to_vec()))),
            Some(SLOTS)
        );
        let output_slot = u32::try_from(BASIN_SLOTS + 2).map_err(|_| "slot")?;
        let decoded = rows
            .iter()
            .map(|(slot, raw)| {
                let stack = fastnbt::from_bytes::<Value>(raw).ok()?;
                Some((*slot, BasinStack::from_nbt(&stack)?))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("rows")?;
        assert_eq!(decoded, [(1, plain.clone()), (output_slot, marked.clone())]);
        assert_eq!(debit(&mut basin, 1), Some(plain));
        let staged = basin.saved().ok_or("staged")?;
        rows.clear();
        assert_eq!(
            snapshot_rows(&staged, &mut |slot, raw| rows.push((slot, raw.to_vec()))),
            Some(SLOTS)
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, output_slot);
        let stack = fastnbt::from_bytes::<Value>(&rows[0].1).map_err(|_| "output")?;
        assert_eq!(BasinStack::from_nbt(&stack), Some(marked));

        let mut invalid = fastnbt::from_bytes::<HashMap<String, Value>>(&before)
            .map_err(|_| "invalid fixture")?;
        let Some(Value::Compound(input)) = invalid.get_mut("InputItems") else {
            return Err("input");
        };
        let Some(Value::List(items)) = input.get_mut("Items") else {
            return Err("items");
        };
        let duplicate = items.first().ok_or("row")?.clone();
        items.push(duplicate);
        let invalid = fastnbt::to_bytes(&invalid).map_err(|_| "invalid")?;
        rows.clear();
        assert_eq!(
            snapshot_rows(&invalid, &mut |slot, raw| rows.push((slot, raw.to_vec()))),
            None
        );
        assert!(rows.is_empty());
        Ok(())
    }
}
