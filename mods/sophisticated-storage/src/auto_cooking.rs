//! The automatic variants use the same persistent furnace inventory as the manual upgrades.
//! All transfers are planned against the logical storage and committed together with the upgrade.
use std::sync::LazyLock;

use fastnbt::Value;
use moddedmc_api::{content::World, crafting::CookingKind};

use crate::{
    API,
    blocks::Storage,
    cooking::{self, State},
    filters,
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    shulkers, stack_upgrades,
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
    if fuel
        && filters::flag(config, "is_allow_list")
        && filters::string(config, "primary_match", "item") != "tags"
        && !(0..count).any(|slot| {
            filters::compound(config, "filter_items")
                .and_then(|items| filters::compound(items, &slot.to_string()))
                .is_some()
        })
    {
        return true;
    }
    filters::matches_filter(count, config, inventory, stack, id)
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

fn push(inventory: &mut Inventory, slot: &mut Option<Compound>, limit: u32) {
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
    if let Some((_, remaining)) = inventory.insert_with_void(&raw, limit, false) {
        set_count(slot, item, count - offered + remaining as u32);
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
            inventory,
            &mut state.slots[index],
            stack_limit(base, &raw, info.max_count),
        );
    }
    for index in [1, 0] {
        pull(
            inventory,
            &mut state.slots[index],
            |inventory, item| {
                matches(upgrade, index == 1, inventory, item)
                    && cooking::accepts_slot(world, kind, index, item)
            },
            |raw| Some(api.stacks.info(raw)?.max_count),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, count: i32) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }

    #[test]
    fn default_input_and_fuel_filters_are_independent() {
        let inventory = Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 2).unwrap();
        let mut upgrade = item("sophisticatedstorage:auto_smelting_upgrade", 1);
        let coal = item("minecraft:coal", 1);
        assert!(!matches(&upgrade, false, &inventory, &coal));
        assert!(matches(&upgrade, true, &inventory, &coal));
        settings_mut(&mut upgrade, true).unwrap().insert(
            "filter_items".into(),
            Value::Compound(Compound::from([(
                "0".into(),
                Value::Compound(item("minecraft:charcoal", 1)),
            )])),
        );
        assert!(!matches(&upgrade, true, &inventory, &coal));
        assert!(matches(
            &upgrade,
            true,
            &inventory,
            &item("minecraft:charcoal", 1)
        ));
        assert!(!matches(&upgrade, false, &inventory, &coal));
    }

    #[test]
    fn pull_and_partial_push_conserve_exact_resources() {
        let mut inventory =
            Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 2).unwrap();
        let mut tagged = item("minecraft:raw_iron", 64);
        tagged.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("marker".into(), Value::Int(1))])),
            )])),
        );
        inventory
            .insert(&cooking::bytes(&tagged).unwrap(), 64)
            .unwrap();
        inventory
            .insert(
                &cooking::bytes(&item("minecraft:raw_iron", 64)).unwrap(),
                64,
            )
            .unwrap();
        let mut slot = None;
        pull(&mut inventory, &mut slot, |_, _| true, |_| Some(8));
        assert_eq!(inventory.count_matching(&tagged), 56);
        assert_eq!(cooking::count(slot.as_ref().unwrap()), Some(8));
        assert_eq!(inventory.count_matching(&item("minecraft:raw_iron", 1)), 64);
        push(&mut inventory, &mut slot, 60);
        assert_eq!(inventory.count_matching(&tagged), 60);
        assert_eq!(cooking::count(slot.as_ref().unwrap()), Some(4));
    }
}
