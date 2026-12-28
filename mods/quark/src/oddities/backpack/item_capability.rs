//! Original Quark BackpackItemHandler's physical 27-slot item ownership,
//! exposed to the existing pure complete-carrier service. No live writes,
//! alternate archive, invented shulker ID, or unowned item settlement.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    services::{
        self,
        item_storage::{self, Contents},
    },
    stacks::{self, ItemStacks, StackInfo, StacksExtension},
};

use super::{
    menu,
    storage::{Image, SIZE, SLOT_LIMIT},
};

// Actual current native Inventory::get_max_count_per_stack is 99. This is
// the fixed service's item-count upper bound, not a promise that mixed
// variants can occupy this many items: native per-stack limits apply below.
const CAPACITY: u64 = SIZE as u64 * SLOT_LIMIT as u64;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    services::require_host()?;
    stacks::require()?.require_extension(StacksExtension::Match)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    item_storage::publish(reg, "quark", inspect, plan)
}

fn info(stacks: ItemStacks, raw: &[u8]) -> Option<StackInfo> {
    let info = stacks.info(raw)?;
    (info.count > 0 && info.count <= info.max_count.min(SLOT_LIMIT)).then_some(info)
}

fn resize(raw: &[u8], before: u32, after: u32) -> Option<Vec<u8>> {
    crate::change_count(
        raw,
        i32::try_from(after)
            .ok()?
            .checked_sub(i32::try_from(before).ok()?)?,
    )
}

fn one(raw: &[u8], count: u32) -> Option<Vec<u8>> {
    resize(raw, count, 1)
}

fn exact_sample(raw: &[u8], count: u32) -> Option<HashMap<String, Value>> {
    fastnbt::from_bytes(&one(raw, count)?).ok()
}

fn same_variant(
    stacks: ItemStacks,
    existing: &[u8],
    existing_count: u32,
    sample: &[u8],
    sample_key: &HashMap<String, Value>,
) -> Option<bool> {
    // Real native logical id plus effective components/damage. The service's
    // actual caller also verifies its singleton canonical saved key, so do
    // not conflate two distinct raw keys in this pure proposal.
    if crate::item_id(existing)? != crate::item_id(sample)?
        || !stacks.matches_components(existing, sample, true, true)?
    {
        return Some(false);
    }
    let existing_key = exact_sample(existing, existing_count)?;
    Some(&existing_key == sample_key)
}

fn inspect(carrier: &[u8]) -> Option<Contents> {
    let stacks = stacks::require().ok()?;
    let bag = Image::read(carrier)?;
    let mut items = Vec::new();
    // Actual physical slot order; the caller aggregates quantities, not a
    // fictitious capacity-sized vector. Every returned sample is one item.
    for raw in bag.slots().iter().flatten() {
        let item = info(stacks, raw)?;
        items.push((one(raw, item.count)?, u64::from(item.count)));
    }
    Some(Contents {
        capacity: CAPACITY,
        items,
    })
}

fn plan(carrier: &[u8], sample: &[u8], requested: u32, insert: bool) -> Option<(u32, Vec<u8>)> {
    if requested == 0 {
        return None;
    }
    let stacks = stacks::require().ok()?;
    let mut bag = Image::read(carrier)?;
    let mut slots = bag.slots().clone();
    for raw in slots.iter().flatten() {
        info(stacks, raw)?;
    }
    let item = info(stacks, sample)?;
    if item.count != 1 || insert && !menu::accepts_cargo(stacks, sample)? {
        return None;
    }
    let sample_key = exact_sample(sample, 1)?;
    let limit = item.max_count.min(SLOT_LIMIT);
    let mut left = requested;
    // Actual consumer inserts matching stacks first, then empty slots. A
    // per-slot InvWrapper has the same native limit and canPlaceItem rule.
    // Extraction visits the same real logical slot order; a previously
    // blocked existing stack can still be removed.
    for slot in &mut slots {
        if left == 0 {
            break;
        }
        let Some(raw) = slot.as_deref() else {
            continue;
        };
        let current = info(stacks, raw)?;
        if !same_variant(stacks, raw, current.count, sample, &sample_key)? {
            continue;
        }
        let moved = left.min(if insert {
            limit.saturating_sub(current.count)
        } else {
            current.count
        });
        if moved == 0 {
            continue;
        }
        let count = if insert {
            current.count + moved
        } else {
            current.count - moved
        };
        *slot = if count == 0 {
            None
        } else {
            Some(resize(raw, current.count, count)?)
        };
        left -= moved;
    }
    if insert && left > 0 {
        for slot in &mut slots {
            if left == 0 {
                break;
            }
            if slot.is_some() {
                continue;
            }
            let moved = left.min(limit);
            *slot = Some(resize(sample, 1, moved)?);
            left -= moved;
        }
    }
    let moved = requested.checked_sub(left)?;
    if moved == 0 {
        return None;
    }
    bag.set_slots(slots.iter().map(Option::as_deref))?;
    let after = bag.encode()?;
    (after.len() <= stacks::MAX_STACK_BYTES).then_some((moved, after))
}
