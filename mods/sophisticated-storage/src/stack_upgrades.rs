use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    items::{self, Item},
};

use crate::{
    API,
    blocks::Storage,
    inventory::{Compound, Inventory, decode_stack, normalize, stack_limit},
    limited::Direction,
};

const INSTALLED: &str = "UpgradeItems";
const STACK_UPGRADE_LIMIT: usize = 2;
const UPGRADES: &[(&str, &str, &str, u32)] = &[
    ("upgrade_base", "Upgrade Base", "minecraft:item/paper", 1),
    (
        "stack_upgrade_tier_1",
        "Stack Upgrade Tier 1",
        "minecraft:item/stick",
        2,
    ),
    (
        "stack_upgrade_tier_1_plus",
        "Stack Upgrade Tier 1+",
        "minecraft:item/copper_ingot",
        3,
    ),
    (
        "stack_upgrade_tier_2",
        "Stack Upgrade Tier 2",
        "minecraft:item/iron_ingot",
        4,
    ),
    (
        "stack_upgrade_tier_3",
        "Stack Upgrade Tier 3",
        "minecraft:item/gold_ingot",
        8,
    ),
    (
        "stack_upgrade_tier_4",
        "Stack Upgrade Tier 4",
        "minecraft:item/diamond",
        16,
    ),
    (
        "stack_upgrade_tier_5",
        "Stack Upgrade Tier 5",
        "minecraft:item/netherite_ingot",
        32,
    ),
];

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model, _) in UPGRADES {
        items.add_item(
            reg,
            &Item {
                id: &format!("sophisticatedstorage:{id}"),
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    Ok(())
}

fn factor(stack: &Compound) -> Option<u32> {
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let path = id.strip_prefix("sophisticatedstorage:")?;
    UPGRADES
        .iter()
        .find_map(|&(name, _, _, factor)| (factor > 1 && path == name).then_some(factor))
}

fn installed(data: &Compound) -> &[Value] {
    match data.get(INSTALLED) {
        Some(Value::List(upgrades)) => upgrades,
        _ => &[],
    }
}

fn read_slots(data: &Compound, size: usize) -> Option<Vec<Option<Compound>>> {
    let mut result = vec![None; size];
    for (index, value) in installed(data).iter().enumerate() {
        let Value::Compound(mut stack) = value.clone() else {
            return None;
        };
        let slot = match stack.remove("Slot") {
            Some(Value::Byte(slot)) => usize::from(slot.cast_unsigned()),
            None => index,
            _ => return None,
        };
        normalize(&mut stack);
        if result.get_mut(slot)?.replace(stack).is_some() {
            return None;
        }
    }
    Some(result)
}

fn write_slots(data: &mut Compound, slots: Vec<Option<Compound>>) {
    let stacks = slots
        .into_iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let mut stack = stack?;
            stack.insert("Slot".into(), Value::Byte(slot as i8));
            Some(Value::Compound(stack))
        })
        .collect();
    data.insert(INSTALLED.into(), Value::List(stacks));
}

pub(crate) fn multiplier(storage: &Storage, data: &Compound) -> u32 {
    if !storage.is_limited() {
        return storage.multiplier;
    }
    installed(data)
        .iter()
        .take(storage.upgrade_slots.min(STACK_UPGRADE_LIMIT))
        .fold(storage.multiplier, |base, upgrade| match upgrade {
            Value::Compound(stack) => base * factor(stack).unwrap_or(1),
            _ => base,
        })
}

pub(crate) fn accepts(bytes: &[u8]) -> bool {
    decode_stack(bytes).as_ref().and_then(factor).is_some()
}

pub(crate) fn menu_stacks(data: &Compound, output: &mut [Option<Vec<u8>>]) -> Option<()> {
    let upgrades = read_slots(data, output.len())?;
    for (slot, stack) in output.iter_mut().zip(upgrades) {
        *slot = match stack {
            Some(stack) => Some(fastnbt::to_bytes(&stack).ok()?),
            None => None,
        };
    }
    Some(())
}

pub(crate) fn change_menu<'a>(
    storage: &Storage,
    inventory: &mut Inventory,
    before: impl Iterator<Item = Option<&'a [u8]>>,
    after: impl Iterator<Item = Option<&'a [u8]>>,
) -> Option<()> {
    let decode = |stack: Option<&[u8]>| match stack {
        Some(bytes) => decode_stack(bytes).map(Some),
        None => Some(None),
    };
    let before = before.map(decode).collect::<Option<Vec<_>>>()?;
    if before != read_slots(inventory.entity_data(), storage.upgrade_slots)? {
        return None;
    }
    let after = after.map(decode).collect::<Option<Vec<_>>>()?;
    if after == before {
        return Some(());
    }
    let api = API.get()?;
    let mut new_multiplier = storage.multiplier;
    let mut installed_count = 0;
    for stack in after.iter().flatten() {
        if stack.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        installed_count += 1;
        if installed_count > STACK_UPGRADE_LIMIT {
            return None;
        }
        new_multiplier *= factor(stack)?;
    }
    if !inventory.batches().all(|(count, stack)| {
        api.stacks
            .info(&stack)
            .is_some_and(|info| count <= stack_limit(new_multiplier, &stack, info.max_count))
    }) {
        return None;
    }
    write_slots(inventory.entity_data_mut(), after);
    Some(())
}

pub(crate) fn apply(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if !event.with_item
        || !storage.is_limited()
        || event.face != Direction::read(event.state)?.front
    {
        return None;
    }
    let hand = event.stack.read()?;
    let mut stack: Compound = fastnbt::from_bytes(&hand).ok()?;
    factor(&stack)?;
    let count = match stack.get("count") {
        Some(Value::Int(count)) if *count > 0 => *count,
        _ => return None,
    };
    stack.insert("count".into(), Value::Int(1));
    let success = || {
        let mut saved: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        let mut upgrades = read_slots(&saved, storage.upgrade_slots)?;
        let available = storage
            .upgrade_slots
            .min(STACK_UPGRADE_LIMIT)
            .saturating_sub(upgrades.iter().flatten().count());
        if available == 0 {
            return Some(false);
        }
        let consume = if event.sneaking {
            count.min(available as i32)
        } else {
            1
        };
        for slot in upgrades
            .iter_mut()
            .filter(|slot| slot.is_none())
            .take(consume as usize)
        {
            *slot = Some(stack.clone());
        }
        write_slots(&mut saved, upgrades);
        let saved = fastnbt::to_bytes(&saved).ok()?;
        let remainder = crate::limited::remainder(&hand, count - consume)?;
        Some(event.compare_hand_block(&hand, &remainder, snapshot, &saved))
    };
    Some(if success() == Some(true) {
        event.world.update_comparator_output(event.position);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn drop_installed(
    world: World<'_>,
    origin: [f64; 3],
    storage: &Storage,
    inventory: &Inventory,
) {
    let Some(api) = API.get() else { return };
    let Some(upgrades) = read_slots(inventory.entity_data(), storage.upgrade_slots) else {
        return;
    };
    for stack in upgrades.iter().flatten() {
        if factor(stack).is_some()
            && let Ok(bytes) = fastnbt::to_bytes(stack)
            && api
                .stacks
                .spawn(world, origin, [0.0, 0.15, 0.0], &bytes)
                .is_none()
        {
            moddedmc_api::error("sophisticated-storage: failed to drop an installed stack upgrade");
        }
    }
}
