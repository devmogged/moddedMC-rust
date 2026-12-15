//! Plan a complete inventory image before debiting the death archive.
use std::collections::{BTreeSet, HashMap};

use fastnbt::Value;
use moddedmc_api::{
    block_output::ArchiveEdit as DropEdit,
    content::World,
    entities::Entity,
    equipment::Slot,
    player_transactions::{ArchiveEdit, SlotEdit},
    services::curios,
};

use super::{Id, Runtime, read};

type Compound = HashMap<String, Value>;

pub(super) fn item_id(stack: &[u8]) -> Option<String> {
    let mut nbt: Compound = fastnbt::from_bytes(stack).ok()?;
    let Value::String(id) = nbt.remove("id")? else {
        return None;
    };
    Some(id)
}

pub(super) fn equipped_types(world: World<'_>, player: &Id) -> BTreeSet<String> {
    let Some(accessories) = curios::lookup() else {
        return BTreeSet::new();
    };
    accessories
        .slots(world, player)
        .into_iter()
        .flat_map(|slot| accessories.equipped(world, player, &slot))
        .filter_map(|(_, stack)| item_id(&stack))
        .collect()
}

fn count_image(stack: &[u8], count: u32, original: u32) -> Option<Vec<u8>> {
    if count == original {
        return Some(stack.to_vec());
    }
    if count == 0 {
        return Some(Vec::new());
    }
    let mut nbt: Compound = fastnbt::from_bytes(stack).ok()?;
    nbt.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&nbt).ok()
}

fn armor_slot(id: &str, slot: Slot) -> Option<usize> {
    // ArmorItem in the original excludes elytra, pumpkins, and decorative
    // heads even though those items may advertise an equippable component.
    match slot {
        Slot::Feet if id.ends_with("_boots") => Some(36),
        Slot::Legs if id.ends_with("_leggings") => Some(37),
        Slot::Chest if id.ends_with("_chestplate") => Some(38),
        Slot::Head if id.ends_with("_helmet") => Some(39),
        Slot::OffHand if id == "minecraft:shield" => Some(40),
        _ => None,
    }
}

fn insert(
    runtime: Runtime,
    slots: &mut [Vec<u8>],
    selected: usize,
    source: &[u8],
) -> Option<Vec<u8>> {
    let source_info = runtime.host.stacks.info(source)?;
    let id = item_id(source)?;
    let mut remaining = source_info.count;
    if remaining == 0 || source_info.max_count == 0 || selected >= 9 {
        return None;
    }
    // The vanilla insertion order is selected, matching offhand, other main
    // slots, then empty main slots. The offhand is never filled when empty.
    for index in std::iter::once(selected)
        .chain(std::iter::once(40))
        .chain((0..36).filter(|i| *i != selected))
    {
        if remaining == 0 {
            break;
        }
        let slot = slots.get_mut(index)?;
        if slot.is_empty() || item_id(slot).as_deref() != Some(id.as_str()) {
            continue;
        }
        if runtime
            .host
            .stacks
            .matches_components(slot, source, true, true)
            != Some(true)
        {
            continue;
        }
        let info = runtime.host.stacks.info(slot)?;
        let amount = remaining.min(info.max_count.saturating_sub(info.count));
        if amount > 0 {
            *slot = count_image(slot, info.count + amount, info.count)?;
            remaining -= amount;
        }
    }
    for slot in slots.get_mut(..36)? {
        if remaining == 0 {
            break;
        }
        if !slot.is_empty() {
            continue;
        }
        let amount = remaining.min(source_info.max_count);
        *slot = count_image(source, amount, source_info.count)?;
        remaining -= amount;
    }
    count_image(source, remaining, source_info.count)
}

pub(super) fn flush(runtime: Runtime, world: World<'_>, id: Id) -> bool {
    let Some((Some(expected), mut archive)) = read(runtime, world) else {
        return false;
    };
    let Some(record) = archive.get_mut(id) else {
        return false;
    };
    if record.overflow.is_empty() {
        return true;
    }
    let origin = record.position;
    let stacks = std::mem::take(&mut record.overflow);
    let Some(replacement) = archive.encode() else {
        return false;
    };
    let stacks: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
    runtime.host.drops.spawn(
        world,
        origin,
        &stacks,
        DropEdit {
            key: runtime.key,
            expected: Some(&expected),
            replacement: &replacement,
        },
        None,
    )
}

pub(super) fn withdraw(runtime: Runtime, world: World<'_>, player: Entity<'_>, id: Id) -> bool {
    if !flush(runtime, world, id) {
        return false;
    }
    let Some((Some(expected), mut archive)) = read(runtime, world) else {
        return false;
    };
    let Some(record) = archive.get_mut(id) else {
        return false;
    };
    let Some(source) = record.items.first().cloned() else {
        return false;
    };
    let Some(snapshot) = runtime.host.transfers.snapshot(player) else {
        return false;
    };
    let mut slots = snapshot.slots.clone();
    let mut remaining = source.clone();
    let Some(source_id) = item_id(&source) else {
        return false;
    };
    if let Some(slot) = runtime
        .host
        .equipment
        .stack_slot(&source)
        .and_then(|slot| armor_slot(&source_id, slot))
    {
        let old = &slots[slot];
        let replace = old.is_empty()
            || (slot != 40
                && item_id(old).as_deref() != Some("quark:backpack")
                && runtime.host.equipment.stack_prevents_armor_change(old) == Some(false)
                && runtime.host.equipment.stack_prevents_armor_change(&source) == Some(true));
        if replace
            && runtime
                .host
                .stacks
                .info(&source)
                .is_some_and(|i| i.count == 1)
        {
            remaining = std::mem::replace(&mut slots[slot], source);
        }
    }
    record.items.remove(0);
    // TotemOfHoldingCuriosCompat tries a vacant worn slot after armor and
    // before the ordinary inventory. Debit the totem in the same journal entry.
    if !remaining.is_empty()
        && slots == snapshot.slots
        && record.curios.contains(&source_id)
        && let Some(storage) = curios::storage::lookup()
        && let Some(uuid) = runtime.host.mobs.uuid(player)
        && let Some(after) = archive.encode()
        && storage.equip_first(world, &uuid, &remaining, (runtime.key, &expected, &after))
    {
        return true;
    }
    let overflow = if remaining.is_empty() {
        Vec::new()
    } else {
        let Some(overflow) = insert(
            runtime,
            &mut slots,
            usize::from(snapshot.selected),
            &remaining,
        ) else {
            return false;
        };
        overflow
    };
    let edits: Vec<_> = snapshot
        .slots
        .iter()
        .zip(&slots)
        .enumerate()
        .filter(|(_, (before, after))| before != after)
        .map(|(slot, (before, after))| SlotEdit {
            slot: slot as u32,
            expected: before,
            replacement: after,
        })
        .collect();
    if !overflow.is_empty() {
        let Some(record) = archive.get_mut(id) else {
            return false;
        };
        record.overflow.push(overflow);
    }
    let Some(replacement) = archive.encode() else {
        return false;
    };
    if edits.is_empty() {
        // All items are overflow. No player image needs changing, but the
        // archive debit and physical item publication must still be atomic.
        let Some(record) = archive.get_mut(id) else {
            return false;
        };
        let origin = record.position;
        let outputs = std::mem::take(&mut record.overflow);
        let Some(replacement) = archive.encode() else {
            return false;
        };
        let stacks: Vec<_> = outputs.iter().map(Vec::as_slice).collect();
        return runtime.host.drops.spawn(
            world,
            origin,
            &stacks,
            DropEdit {
                key: runtime.key,
                expected: Some(&expected),
                replacement: &replacement,
            },
            None,
        );
    }
    // A partial insertion or cursed armor swap can owe a ground item. Its
    // exact remainder is still owned by the archive until flush commits the
    // publication. A crash between these decisions cannot lose or duplicate it.
    if !runtime.host.equipped.compare(
        world,
        player,
        ArchiveEdit {
            key: runtime.key,
            expected: Some(&expected),
            replacement: &replacement,
            slots: &edits,
            selected: Some(snapshot.selected),
            selected_after: None,
            cursor: None,
            item: None,
        },
    ) {
        return false;
    }
    flush(runtime, world, id);
    true
}
