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
    if let Ok(insert) = containers::require_journaled_insert() {
        insert.register(reg, &BASIN_ITEM_PORTS, plan_insert)?;
    }
    if let Ok(extract) = containers::require_journaled_extract() {
        extract.register(reg, &BASIN_ITEM_PORTS, plan_extract)?;
    }
    Ok(())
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
