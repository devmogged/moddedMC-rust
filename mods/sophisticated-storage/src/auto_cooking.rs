//! The automatic variants use the same persistent furnace inventory as the manual upgrades.
//! All transfers are planned against the logical storage and committed together with the upgrade.
use std::sync::LazyLock;

use fastnbt::Value;
use moddedmc_api::{content::World, crafting::CookingKind};

use crate::{
    API,
    blocks::Storage,
    compression,
    cooking::{self, State},
    filters,
    inventory::{Compound, Inventory, decode_stack, matching_count, stack_limit},
    limited, shulkers, stack_upgrades,
};

static DEFAULT: LazyLock<Compound> =
    LazyLock::new(|| Compound::from([("is_allow_list".into(), Value::Byte(1))]));

fn key(fuel: bool) -> &'static str {
    if fuel {
        "cooking_fuel"
    } else {
        "cooking_input"
    }
}

pub(crate) fn settings(upgrade: &Compound, fuel: bool) -> &Compound {
    filters::settings(upgrade)
        .and_then(|settings| filters::compound(settings, key(fuel)))
        .unwrap_or(&DEFAULT)
}

pub(crate) fn settings_mut(upgrade: &mut Compound, fuel: bool) -> Option<&mut Compound> {
    let filter = filters::make_compound(filters::settings_mut(upgrade)?, key(fuel))?;
    filter
        .entry("is_allow_list".into())
        .or_insert(Value::Byte(1));
    Some(filter)
}

pub(crate) fn slots(upgrade: &Compound, fuel: bool) -> Option<usize> {
    Some(filters::item_slots(
        cooking::filter_slots(upgrade, fuel)?,
        settings(upgrade, fuel),
    ))
}

pub(crate) fn matches(
    upgrade: &Compound,
    fuel: bool,
    inventory: &Inventory,
    stack: &Compound,
) -> bool {
    let config = settings(upgrade, fuel);
    let Some(count) = slots(upgrade, fuel) else {
        return false;
    };
    let Some(id) = filters::item_id(stack) else {
        return false;
    };
    // The release's fuel allow-list accepts all fuels until a sample is set.
    let policy = filters::FilterKind::Items.resolve(config);
    if fuel
        && policy.list == filters::ListMode::Allow
        && policy.primary != filters::Primary::Tags
        && !(0..count).any(|slot| {
            filters::compound(config, "filter_items")
                .and_then(|items| filters::compound(items, &slot.to_string()))
                .is_some()
        })
    {
        return true;
    }
    policy.matches_filter(count, config, inventory, stack, id)
}

fn set_count(slot: &mut Option<Compound>, mut item: Compound, count: u32) {
    *slot = if count == 0 {
        None
    } else {
        item.insert("count".into(), Value::Int(count as i32));
        Some(item)
    };
}

fn pull(
    inventory: &mut Inventory,
    slot: &mut Option<Compound>,
    accepts: impl Fn(&Inventory, &Compound) -> bool,
    max_count: impl Fn(&[u8]) -> Option<u32>,
) {
    let current = slot.as_ref().and_then(cooking::count).unwrap_or(0);
    let item = if let Some(item) = slot.as_ref() {
        if !accepts(inventory, item) {
            return;
        }
        item.clone()
    } else {
        let Some(item) = inventory
            .batches()
            .filter_map(|(_, stack)| decode_stack(&stack))
            .find(|item| accepts(inventory, item))
        else {
            return;
        };
        item
    };
    let Some(raw) = cooking::bytes(&item) else {
        return;
    };
    let Some(limit) = max_count(&raw) else { return };
    let amount = u64::from(limit.saturating_sub(current)).min(inventory.count_matching(&item));
    if amount != 0 && inventory.debit_matching(&item, amount) {
        set_count(slot, item, current + amount as u32);
    }
}

// Projected slots are alternate quotations against the same actual bank, not
// stock to count or debit in bulk. Choose a variant as the released processing
// wrapper does, then take it through its real slot transaction.
fn pull_projected(
    world: World<'_>,
    inventory: &mut Inventory,
    base: u32,
    slot: &mut Option<Compound>,
    accepts: impl Fn(&Inventory, &Compound) -> bool,
    max_count: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    let projected =
        compression::projection(world, inventory, base, 0..inventory.capacity(), false)?;
    let current = slot.as_ref().and_then(cooking::count).unwrap_or(0);
    let item = if let Some(item) = slot.as_ref() {
        if !accepts(inventory, item) {
            return None;
        }
        item.clone()
    } else {
        projected
            .iter()
            .flatten()
            .filter_map(|raw| decode_stack(raw))
            .find(|item| accepts(inventory, item))?
    };
    let limit = max_count(&cooking::bytes(&item)?)?;
    if limit <= current {
        return None;
    }
    let mut paid = 0;
    for (index, preview) in projected.iter().enumerate() {
        let Some(stock) = preview.as_deref().and_then(decode_stack) else {
            continue;
        };
        if matching_count(&stock, &item).is_none() {
            continue;
        }
        let remaining = limit - current - paid;
        let debit = if compression::protected(inventory.entity_data(), index) {
            let count = cooking::count(&stock)?.min(remaining);
            let raw = limited::remainder(&cooking::bytes(&item)?, count as i32)?;
            compression::quote_transfer_take(world, inventory, base, index, &raw)
        } else {
            let Some(expected) = inventory.take(index, remaining, None) else {
                continue;
            };
            inventory.take(index, remaining, Some(&expected))
        };
        if let Some(debit) = debit {
            paid += matching_count(&decode_stack(&debit)?, &item)?;
            if current + paid == limit {
                break;
            }
        }
    }
    if paid != 0 {
        set_count(slot, item, current + paid);
    }
    Some(())
}

fn push(
    world: World<'_>,
    storage: &Storage,
    inventory: &mut Inventory,
    slot: &mut Option<Compound>,
    limit: u32,
    compressed: bool,
) {
    let Some(item) = slot.clone() else { return };
    let Some(count) = cooking::count(&item) else {
        return;
    };
    let offered = limit.min(count);
    if offered == 0 {
        return;
    }
    let mut stack = item.clone();
    stack.insert("count".into(), Value::Int(offered as i32));
    let Some(raw) = cooking::bytes(&stack) else {
        return;
    };
    let remaining = if compressed {
        let mut candidate = inventory.clone();
        compression::offer_processed(world, storage, &mut candidate, &raw, |_| true).and_then(
            |offer| {
                let remaining = if offer.remainder.is_empty() {
                    0
                } else {
                    matching_count(&decode_stack(&offer.remainder)?, &stack)?
                };
                if remaining > offered {
                    return None;
                }
                *inventory = candidate;
                Some(remaining)
            },
        )
    } else {
        inventory
            .insert_with_void(&raw, limit, false)
            .map(|(_, rest)| rest as u32)
    };
    if let Some(remaining) = remaining {
        set_count(slot, item, count - offered + remaining);
    }
}

pub(crate) fn transfer(
    world: World<'_>,
    kind: CookingKind,
    upgrade: &Compound,
    storage: &Storage,
    inventory: &mut Inventory,
    state: &mut State,
) {
    let Some(api) = API.get() else { return };
    // Internal upgrade processing uses the storage inventory directly, not its external I/O filters.
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let compressed = compression::has_mode(inventory.entity_data());
    for index in [2, 1] {
        let Some(item) = &state.slots[index] else {
            continue;
        };
        if index == 1 && cooking::accepts_slot(world, kind, 1, item) {
            continue;
        }
        let Some(raw) = cooking::bytes(item) else {
            continue;
        };
        if !shulkers::accepts(storage, &raw) {
            continue;
        }
        let Some(info) = api.stacks.info(&raw) else {
            continue;
        };
        push(
            world,
            storage,
            inventory,
            &mut state.slots[index],
            stack_limit(base, &raw, info.max_count),
            compressed,
        );
    }
    for index in [1, 0] {
        let accepts = |inventory: &Inventory, item: &Compound| {
            matches(upgrade, index == 1, inventory, item)
                && cooking::accepts_slot(world, kind, index, item)
        };
        let max_count = |raw: &[u8]| Some(api.stacks.info(raw)?.max_count);
        if compressed {
            // Invalid or changed recipe projections cannot fall back to an
            // ordinary raw slot debit inside a reserved bank.
            let mut candidate = inventory.clone();
            if pull_projected(
                world,
                &mut candidate,
                base,
                &mut state.slots[index],
                accepts,
                max_count,
            )
            .is_some()
            {
                *inventory = candidate;
            }
        } else {
            pull(inventory, &mut state.slots[index], accepts, max_count);
        }
    }
}
