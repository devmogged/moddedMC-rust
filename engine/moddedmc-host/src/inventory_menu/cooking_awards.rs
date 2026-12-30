//! Notifications from a committed real cooking output click. Automations do not enter here.
use std::collections::BTreeSet;

use moddedmc_api::abi::{InventoryMenuManagedChange, ManagedCookingAwardsV1, Str};
use pumpkin_core::entity::player::{Player, advancement::trigger::AdvancementTrigger};
use pumpkin_data::statistic::StatisticCategory;
use pumpkin_protocol::java::client::play::CRecipeBookUnlock;

use crate::saved_data::Transaction;

pub static TABLE: ManagedCookingAwardsV1 = ManagedCookingAwardsV1 { record };

pub struct Award {
    items: Vec<(i32, i32)>,
    recipes: BTreeSet<String>,
}

unsafe extern "C" fn record(
    change: *const InventoryMenuManagedChange,
    slots: *const u8,
    slot_count: usize,
    recipes: *const Str,
    recipe_count: usize,
) -> bool {
    // SAFETY: the SDK lends the actual managed change and initialized slices
    // only for this synchronous call.
    let Some(change) = (unsafe { change.as_ref() }) else {
        return false;
    };
    if slots.is_null()
        || recipes.is_null()
        || !(1..=8).contains(&slot_count)
        || recipe_count > 4096
        || change.base.count == 0
        || change.base.stacks.is_null()
    {
        return false;
    }
    // SAFETY: persist_managed created this Transaction and lends it to the callback.
    let Some(tx) = (unsafe { change.base.transaction.cast::<Transaction>().as_mut() }) else {
        return false;
    };
    let Some(before) = tx.cooking_before() else {
        return false;
    };
    if before.len() != change.base.count {
        return false;
    }
    // SAFETY: the slices are bounded above by the borrowed managed change and call.
    let after = unsafe { std::slice::from_raw_parts(change.base.stacks, before.len()) };
    // SAFETY: the caller lends the initialized, count-bounded output slots for record.
    let output_slots = unsafe { std::slice::from_raw_parts(slots, slot_count) };
    // SAFETY: the caller lends initialized recipe descriptors through this call.
    let proofs = unsafe { std::slice::from_raw_parts(recipes, recipe_count) };
    let Some(award) = from_paid_result(before, after, output_slots, proofs) else {
        return false;
    };
    tx.record_cooking(award);
    true
}

fn from_paid_result(
    before: &[Option<bytes::Bytes>],
    after: &[Str],
    slots: &[u8],
    proofs: &[Str],
) -> Option<Award> {
    let mut items = Vec::new();
    let mut seen = 0u64;
    for &slot in slots {
        let bit = 1u64.checked_shl(u32::from(slot))?;
        if seen & bit != 0 {
            continue;
        }
        seen |= bit;
        let slot = usize::from(slot);
        let Some(previous) = before.get(slot)?.as_ref() else {
            continue;
        };
        let previous = crate::stacks::read_exact_stack(Str::new(previous))?;
        let remaining = if after[slot].len == 0 {
            0
        } else {
            let next = crate::stacks::read_exact_stack(after[slot])?;
            if !previous.are_items_and_components_equal(&next) {
                return None;
            }
            next.item_count
        };
        let count = previous.item_count.checked_sub(remaining)?;
        if count > 0 {
            items.push((i32::from(previous.item.id), i32::from(count)));
        }
    }
    if items.is_empty() {
        return None;
    }
    let mut recipes = BTreeSet::new();
    for key in proofs {
        if key.ptr.is_null() || !(1..=256).contains(&key.len) {
            return None;
        }
        // SAFETY: the caller lends these identifier bytes with the proof slice.
        let id = std::str::from_utf8(unsafe { key.bytes() }).ok()?;
        if !crate::valid_resource_id(id) {
            return None;
        }
        recipes.insert(id.to_owned());
    }
    Some(Award { items, recipes })
}

/// Run after the native screen handler has installed the live inventory and
/// released the screen lock. Any datapack reward can safely read the paid stack.
pub fn publish(player: &Player, award: &Award) {
    for &(item, count) in &award.items {
        player.increment_stat(StatisticCategory::Crafted, item, count);
    }
    if award.recipes.is_empty() {
        return;
    }
    if let Some(server) = player.world().server.upgrade() {
        let book = server.recipe_manager.get_dynamic_recipes_internal();
        let blocked = server.recipe_manager.blocked_vanilla_recipes();
        // The indexed vanilla writer sends only entries it can represent.
        // Managed-only recipes still drive the exact logical criteria below.
        let recipe_ids: Vec<&str> = award.recipes.iter().map(String::as_str).collect();
        player.try_send_client_packet(&CRecipeBookUnlock {
            dynamic_recipes: &book,
            recipe_ids: &recipe_ids,
            blocked_vanilla: blocked.as_deref(),
        });
    }
    for recipe_id in &award.recipes {
        player.trigger_advancement(AdvancementTrigger::RecipeUnlocked {
            recipe_id: recipe_id.clone(),
        });
        player.trigger_recipe_crafted_id_only(recipe_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    use pumpkin_nbt::Nbt;

    #[test]
    fn actual_paid_result_accepts_vanilla_and_modded_recipe_ids() -> Result<(), &'static str> {
        let image = |count| {
            let stack = ItemStack::new(count, &Item::IRON_INGOT);
            let nbt = stack.to_nbt().ok_or("missing iron stack image")?;
            Ok::<_, &'static str>(Nbt::from(nbt).write_canonical().to_vec())
        };
        let before = [Some(bytes::Bytes::from(image(2)?))];
        let remaining = image(1)?;
        let after = [Str::new(&remaining)];
        let proofs = [
            Str::from("minecraft:iron_ingot_from_smelting_raw_iron"),
            Str::from("fixture:paid_recipe"),
            Str::from("fixture:paid_recipe"),
        ];
        let award = from_paid_result(&before, &after, &[0], &proofs)
            .ok_or("paid output must record recipe keys")?;
        assert_eq!(award.items, [(i32::from(Item::IRON_INGOT.id), 1)]);
        assert_eq!(
            award.recipes,
            BTreeSet::from([
                "fixture:paid_recipe".to_owned(),
                "minecraft:iron_ingot_from_smelting_raw_iron".to_owned(),
            ])
        );

        let unchanged = [Str::new(before[0].as_ref().ok_or("missing before image")?)];
        assert!(from_paid_result(&before, &unchanged, &[0], &proofs).is_none());
        let wrong_stack = ItemStack::new(1, &Item::GOLD_INGOT);
        let wrong_nbt = wrong_stack.to_nbt().ok_or("missing wrong-item image")?;
        let other = Nbt::from(wrong_nbt).write_canonical();
        assert!(from_paid_result(&before, &[Str::new(&other)], &[0], &proofs).is_none());

        for id in [
            "",
            "missing_namespace",
            "minecraft:",
            ":recipe",
            "Minecraft:recipe",
            "minecraft:bad:id",
        ] {
            assert!(from_paid_result(&before, &after, &[0], &[Str::from(id)]).is_none());
        }
        let oversized = format!("fixture:{}", "a".repeat(249));
        assert!(
            from_paid_result(&before, &after, &[0], &[Str::from(oversized.as_str())]).is_none()
        );
        let item_only = from_paid_result(&before, &after, &[0], &[])
            .ok_or("paid result without recipe proofs required")?;
        assert_eq!(item_only.items, [(i32::from(Item::IRON_INGOT.id), 1)]);
        assert!(item_only.recipes.is_empty());
        Ok(())
    }
}
