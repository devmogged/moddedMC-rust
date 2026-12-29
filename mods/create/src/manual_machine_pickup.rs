//! Exact saved machine item images for ordinary empty-main hand retrieval.
//! A malformed row is not permission to debit a different physical stack.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    player_transactions::{self, BlockEntityEdit},
};

pub(crate) fn selected_empty(player: Entity<'_>) -> Option<bool> {
    let inventory = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(player)?;
    Some(
        inventory
            .slots
            .get(usize::from(inventory.selected))?
            .is_empty(),
    )
}

pub(crate) fn stack_shape(item: &Value) -> bool {
    let Value::Compound(fields) = item else {
        return false;
    };
    fields
        .keys()
        .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
        && matches!(fields.get("id"), Some(Value::String(id)) if !id.is_empty())
        && matches!(fields.get("count"), Some(Value::Int(count)) if (1..=99).contains(count))
        && fields
            .get("components")
            .is_none_or(|value| matches!(value, Value::Compound(_)))
}

/// Read the actual NeoForge-shaped saved bank without dropping invalid rows.
#[cfg(test)]
pub(crate) fn handler_rows<const N: usize>(
    saved: &HashMap<String, Value>,
    key: &str,
) -> Option<[Option<(usize, Value)>; N]> {
    let Value::Compound(bank) = saved.get(key)? else {
        return None;
    };
    if bank.get("Size") != Some(&Value::Int(i32::try_from(N).ok()?)) {
        return None;
    }
    let Value::List(rows) = bank.get("Items")? else {
        return None;
    };
    let mut slots = std::array::from_fn(|_| None);
    for (row, item) in rows.iter().enumerate() {
        let Value::Compound(mut fields) = item.clone() else {
            return None;
        };
        let Value::Int(slot) = fields.remove("Slot")? else {
            return None;
        };
        let slot = slots.get_mut(usize::try_from(slot).ok()?)?;
        let item = Value::Compound(fields);
        if slot.is_some() || !stack_shape(&item) {
            return None;
        }
        *slot = Some((row, item));
    }
    Some(slots)
}

/// The Host's zero-wear stack conversion uses the native decoder and saved
/// encoder without changing durability. The native encoder always writes an
/// empty top-level component compound, even when a plain recipe omitted it.
/// Treat only these two empty-patch encodings as equivalent.
pub(crate) fn same_saved_stack(item: &Value, native_bytes: &[u8]) -> bool {
    let (Value::Compound(expected), Ok(Value::Compound(actual))) =
        (item, fastnbt::from_bytes::<Value>(native_bytes))
    else {
        return false;
    };
    let empty_patch = |fields: &HashMap<String, Value>| matches!(fields.get("components"), Some(Value::Compound(patch)) if patch.is_empty());
    let (expected_empty, actual_empty) = (empty_patch(expected), empty_patch(&actual));
    expected.len() - usize::from(expected_empty) == actual.len() - usize::from(actual_empty)
        && expected.iter().all(|(key, value)| {
            (expected_empty && key == "components") || actual.get(key) == Some(value)
        })
}

pub(crate) fn give(
    world: World<'_>,
    pos: Pos,
    player: Entity<'_>,
    expected: &EntitySnapshot,
    replacement: &[u8],
    item: &Value,
) -> bool {
    let Ok(paid) = fastnbt::to_bytes(item) else {
        return false;
    };
    let Some(stacks) = crate::STACKS.get() else {
        return false;
    };
    let Some(info) = stacks.info(&paid) else {
        return false;
    };
    if !stack_shape(item)
        || u32::try_from(crate::belt_inventory::count(item)).ok() != Some(info.count)
        || info.count == 0
        || info.count > info.max_count
        || !stacks
            .damage(&paid, 0)
            .is_some_and(|native| same_saved_stack(item, &native))
    {
        return false;
    }
    player_transactions::require_durable_block_overflow_give().is_ok_and(|api| {
        api.give_block(
            world,
            player,
            &paid,
            BlockEntityEdit {
                position: pos,
                expected,
                replacement,
            },
        )
    })
}

pub(crate) fn next_snapshot(
    world: World<'_>,
    pos: Pos,
    previous: &EntitySnapshot,
    replacement: &[u8],
) -> Option<EntitySnapshot> {
    let current = world.entity_snapshot(pos)?;
    if current.state != previous.state || current.incarnation != previous.incarnation {
        return None;
    }
    let expected = fastnbt::from_bytes::<HashMap<String, Value>>(replacement).ok()?;
    let actual = fastnbt::from_bytes::<HashMap<String, Value>>(&current.nbt).ok()?;
    (expected == actual).then_some(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_roundtrip_must_keep_the_complete_saved_stack() {
        let item = fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1_i32,
            "components": {"minecraft:custom_data": {"manual": 7_i32}}
        });
        let canonical = fastnbt::to_bytes(&item).unwrap();
        assert!(same_saved_stack(&item, &canonical));
        let normalized = fastnbt::nbt!({"id": "minecraft:paper", "count": 1_i32});
        assert!(!same_saved_stack(
            &item,
            &fastnbt::to_bytes(&normalized).unwrap()
        ));
        assert!(!same_saved_stack(&item, &[]));

        let empty_patch = Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            ("count".into(), Value::Int(1)),
            ("components".into(), Value::Compound(HashMap::new())),
        ]));
        assert!(same_saved_stack(
            &normalized,
            &fastnbt::to_bytes(&empty_patch).unwrap()
        ));
        assert!(same_saved_stack(
            &empty_patch,
            &fastnbt::to_bytes(&normalized).unwrap()
        ));
        assert!(!same_saved_stack(
            &item,
            &fastnbt::to_bytes(&empty_patch).unwrap()
        ));
        let Value::Compound(mut different_count) = empty_patch else {
            panic!("test stack is a compound");
        };
        different_count.insert("count".into(), Value::Int(2));
        assert!(!same_saved_stack(
            &normalized,
            &fastnbt::to_bytes(&different_count).unwrap()
        ));
    }

    #[test]
    fn handler_rows_refuse_duplicate_and_wrong_type_slots() {
        let Value::Compound(mut raw) = fastnbt::nbt!({
            "Bank": {"Size": 2_i32, "Items": [
                {"Slot": 1_i32, "id": "minecraft:paper", "count": 1_i32}
            ]}
        }) else {
            panic!("test bank is a compound");
        };
        let rows = handler_rows::<2>(&raw, "Bank").unwrap();
        assert!(rows[0].is_none());
        assert_eq!(rows[1].as_ref().map(|(row, _)| *row), Some(0));
        let Some(Value::Compound(bank)) = raw.get_mut("Bank") else {
            panic!("test bank is a compound");
        };
        let Some(Value::List(items)) = bank.get_mut("Items") else {
            panic!("test rows are a list");
        };
        let duplicate = items[0].clone();
        items.push(duplicate);
        assert!(handler_rows::<2>(&raw, "Bank").is_none());
        let wrong = fastnbt::nbt!({
            "Bank": {"Size": 2_i32, "Items": [
                {"Slot": 1_i8, "id": "minecraft:paper", "count": 1_i32}
            ]}
        });
        let Value::Compound(wrong) = wrong else {
            panic!("test bank is a compound")
        };
        assert!(handler_rows::<2>(&wrong, "Bank").is_none());
    }
}
