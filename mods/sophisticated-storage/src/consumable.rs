//! Pay a placed Storage upgrade's native consumable and return its remainder together.
use fastnbt::Value;
use moddedmc_api::{content::World, entities::Entity, interaction};

use crate::{
    API, compression,
    double_chests::Container,
    inventory::{Inventory, decode_stack, stack_limit},
    pages, shulkers, stack_upgrades,
};

#[derive(Clone, Copy)]
pub(crate) enum Remainder {
    FoodPlayerFallback,
    RequireStorage,
}

/// The first compressed Alchemy scope is a single ordinary native potion
/// and its plain native glass bottle, not a new consumable or virtual dose.
/// Cosmetic item markers remain part of the exact paid physical image.
pub(crate) fn compressed_alchemy_dose(stack: &[u8], remainder: &[u8]) -> bool {
    let Some(stack) = decode_stack(stack) else {
        return false;
    };
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(contents)) = components.get("minecraft:potion_contents") else {
        return false;
    };
    if stack.len() != 3
        || crate::filters::item_id(&stack) != Some("minecraft:potion")
        || stack.get("count") != Some(&Value::Int(1))
        || contents.len() != 1
        || !matches!(contents.get("potion"), Some(Value::String(id)) if id.starts_with("minecraft:"))
        || !components.keys().all(|key| {
            matches!(
                key.as_str(),
                "minecraft:potion_contents"
                    | "minecraft:custom_data"
                    | "minecraft:custom_name"
                    | "minecraft:item_name"
            )
        })
    {
        return false;
    }
    let Ok(mut bottle) = fastnbt::from_bytes::<crate::inventory::Compound>(remainder) else {
        return false;
    };
    if bottle.get("count") != Some(&Value::Int(1)) {
        return false;
    }
    crate::inventory::normalize(&mut bottle);
    bottle.len() == 2 && crate::filters::item_id(&bottle) == Some("minecraft:glass_bottle")
}

pub(crate) fn settle(
    world: World<'_>,
    container: &Container,
    inventory: &Inventory,
    slot: usize,
    target: Entity<'_>,
    stack: &[u8],
    policy: Remainder,
) -> Option<()> {
    let use_info = interaction::require_durable_consumable()
        .ok()?
        .describe(stack)?;
    if !container.is_tick_owner() {
        return None;
    }
    let compressed = compression::has_mode(inventory.entity_data());
    let ordinary_alchemy = compressed && matches!(policy, Remainder::RequireStorage);
    if compressed {
        match policy {
            Remainder::FoodPlayerFallback
                if compression::admits_ordinary_feeding(container, inventory) => {}
            Remainder::RequireStorage
                if compression::admits_ordinary_alchemy(container, inventory)
                    && !compression::protected(inventory, slot)
                    && compressed_alchemy_dose(stack, &use_info.remainder) => {}
            _ => return None,
        }
    }
    let mut updated = inventory.clone();
    if compressed && compression::protected(inventory, slot) {
        let base = stack_upgrades::base_limit(container.storage, inventory.entity_data());
        let paid = compression::quote_take(world, &mut updated, base, slot, stack)?;
        if decode_stack(&paid)? != decode_stack(stack)? {
            return None;
        }
    } else {
        updated.take_one(slot, Some(stack))?;
    }
    let mut return_container = false;
    if !use_info.remainder.is_empty() {
        let info = API.get()?.stacks.info(&use_info.remainder)?;
        let limit = stack_limit(
            stack_upgrades::base_limit(container.storage, updated.entity_data()),
            &use_info.remainder,
            info.max_count,
        );
        // Failed insertion can change a draft prefix; never commit that draft.
        let mut stored = updated.clone();
        let inserted = shulkers::accepts(container.storage, &use_info.remainder)
            && if ordinary_alchemy {
                // A hypothetical live custom glass-bottle denomination is a
                // different scope. Quote privately: never publish its credit
                // or silently choose a physical gap ahead of that route.
                let mut projected = updated.clone();
                if compression::quote_controller_offer(
                    world,
                    &mut projected,
                    stack_upgrades::base_limit(container.storage, updated.entity_data()),
                    &use_info.remainder,
                )
                .is_some()
                {
                    return None;
                }
                // This is one plain bottle. A failed or partial private draft
                // must never pay the dose, and no protected slot can take it.
                compression::insert_ordinary(&mut stored, &use_info.remainder, limit).is_some()
            } else if compressed {
                // The protected ranges are never ordinary physical gaps.
                // Keep any partial quote private if the entire native
                // remainder cannot be returned to this Storage holder.
                compression::quote_stash_offer(
                    world,
                    container.storage,
                    &mut stored,
                    stack_upgrades::base_limit(container.storage, updated.entity_data()),
                    limit,
                    &use_info.remainder,
                )
                .is_some_and(|rest| rest.is_empty())
            } else {
                stored.insert(&use_info.remainder, limit).is_some()
            };
        if inserted {
            updated = stored;
        } else if matches!(policy, Remainder::FoodPlayerFallback) {
            return_container = true;
        } else {
            return None;
        }
    }
    let committed = if let Some(bank) = container.shared_bank() {
        bank.commit_consumable(world, target, container, updated, stack, return_container)?
    } else {
        let transaction = interaction::require_placed_consumable_cells().ok()?;
        container.commit_with(updated, |cells| {
            transaction.finish(world, target, stack, cells, return_container)
        })
    };
    if !committed {
        return None;
    }
    container.update_comparators(world);
    pages::schedule_refresh(world, container.position);
    if container.storage.is_limited() {
        crate::limited_visual::changed(world, container.position);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_alchemy_admits_only_ordinary_potion_and_plain_glass() -> Result<(), String> {
        let potion = fastnbt::nbt!({
            "id": "minecraft:potion", "count": 1i32,
            "components": {
                "minecraft:potion_contents": {"potion": "minecraft:swiftness"},
                "minecraft:custom_data": {"AlchemyRung": 6705i32},
            },
        });
        let glass =
            fastnbt::nbt!({"id": "minecraft:glass_bottle", "count": 1i32, "components": {}});
        let encode = |stack: &Value| fastnbt::to_bytes(stack).map_err(|error| error.to_string());
        let raw = encode(&potion)?;
        let bottle = encode(&glass)?;
        assert!(compressed_alchemy_dose(&raw, &bottle));
        for refusal in [
            fastnbt::nbt!({"id": "minecraft:glass_bottle", "count": 2i32}),
            fastnbt::nbt!({"id": "minecraft:glass_bottle"}),
            fastnbt::nbt!({"id": "minecraft:bowl", "count": 1i32}),
            fastnbt::nbt!({"id": "minecraft:glass_bottle", "count": 1i32,
                "components": {"minecraft:custom_data": {"Other": 1i32}}}),
        ] {
            assert!(!compressed_alchemy_dose(&raw, &encode(&refusal)?));
        }
        for refusal in [
            fastnbt::nbt!({"id": "minecraft:splash_potion", "count": 1i32,
                "components": {"minecraft:potion_contents": {"potion": "minecraft:swiftness"}}}),
            fastnbt::nbt!({"id": "minecraft:potion", "count": 2i32,
                "components": {"minecraft:potion_contents": {"potion": "minecraft:swiftness"}}}),
            fastnbt::nbt!({"id": "minecraft:potion", "count": 1i32,
                "components": {"minecraft:potion_contents": {"potion": "minecraft:swiftness",
                    "custom_effects": []}}}),
            fastnbt::nbt!({"id": "minecraft:potion", "count": 1i32,
                "components": {"minecraft:potion_contents": {"potion": "minecraft:swiftness"},
                    "minecraft:consumable": {}}}),
        ] {
            assert!(!compressed_alchemy_dose(&encode(&refusal)?, &bottle));
        }
        Ok(())
    }
}
