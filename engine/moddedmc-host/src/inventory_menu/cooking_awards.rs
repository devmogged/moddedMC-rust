//! Notifications from a real cooking output click, published only after commit. Automations do not enter here.
use std::collections::BTreeSet;

use moddedmc_api::abi::{
    InventoryMenuManagedChange, ManagedCookingAwardsV1, ManagedCookingAwardsV2, Str,
};
use pumpkin_core::entity::player::{Player, advancement::trigger::AdvancementTrigger};
use pumpkin_data::statistic::StatisticCategory;
use pumpkin_protocol::java::client::play::CRecipeBookUnlock;

use crate::saved_data::Transaction;

pub static TABLE: ManagedCookingAwardsV1 = ManagedCookingAwardsV1 { record };
pub static PREPARE_TABLE: ManagedCookingAwardsV2 = ManagedCookingAwardsV2 { prepare };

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
    // SAFETY: this v1 callback forwards the exact borrowed descriptors, post-commit only.
    unsafe { accept(change, slots, slot_count, recipes, recipe_count, false) }
}

unsafe extern "C" fn prepare(
    change: *const InventoryMenuManagedChange,
    slots: *const u8,
    slot_count: usize,
    recipes: *const Str,
    recipe_count: usize,
) -> bool {
    // SAFETY: this v2 callback forwards the exact borrowed descriptors, before commit only.
    unsafe { accept(change, slots, slot_count, recipes, recipe_count, true) }
}

unsafe fn accept(
    change: *const InventoryMenuManagedChange,
    slots: *const u8,
    slot_count: usize,
    recipes: *const Str,
    recipe_count: usize,
    preparing: bool,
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
    let Some(before) = cooking_before(tx, preparing) else {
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
    accept_paid_result(tx, after, output_slots, proofs, preparing)
}

fn cooking_before(tx: &Transaction, preparing: bool) -> Option<&[Option<bytes::Bytes>]> {
    if preparing {
        tx.cooking_before_prepare()
    } else {
        tx.cooking_before()
    }
}

fn accept_paid_result(
    tx: &mut Transaction,
    after: &[Str],
    slots: &[u8],
    proofs: &[Str],
    preparing: bool,
) -> bool {
    let Some(before) = cooking_before(tx, preparing) else {
        return false;
    };
    if before.len() != after.len() {
        return false;
    }
    let Some(award) = from_paid_result(before, after, slots, proofs, preparing) else {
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
    allow_vanilla: bool,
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
        let valid = if allow_vanilla {
            crate::valid_resource_id(id)
        } else {
            crate::valid_id(id)
        };
        if !valid {
            return None;
        }
        recipes.insert(id.to_owned());
    }
    Some(Award { items, recipes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::{item::Item, item_stack::ItemStack};

    #[test]
    fn cooking_awards_prepare_uses_paid_images_and_explicit_commit_gate()
    -> Result<(), &'static str> {
        let paid = ItemStack::new(3, &Item::GOLD_INGOT)
            .to_nbt()
            .ok_or("before stack")?;
        let residual = ItemStack::new(1, &Item::GOLD_INGOT)
            .to_nbt()
            .ok_or("after stack")?;
        let paid = pumpkin_nbt::Nbt::from(paid).write_canonical();
        let residual = pumpkin_nbt::Nbt::from(residual).write_canonical();
        let after = [Str::new(&residual)];
        let unchanged = [Str::new(&paid)];
        let recipes = [
            Str::from("minecraft:gold_ingot_from_smelting_raw_gold"),
            Str::from("xp_fixture:paid_potato"),
            Str::from("xp_fixture:paid_potato"),
        ];
        let invalid = [
            Str::from("xp_fixture:paid_potato"),
            Str::from("minecraft:bad:recipe"),
        ];
        // This tests actual saved stack decoding and the private Transaction
        // award/decision state only. No world or external commit is simulated.
        let transaction = || {
            Transaction::new(std::ptr::null(), "test:cooking")
                .with_before_slots(vec![Some(paid.clone())])
        };
        let mut legacy = transaction();
        assert!(!accept_paid_result(&mut legacy, &after, &[0], &recipes, false));
        legacy.committed = true;
        assert!(!accept_paid_result(&mut legacy, &after, &[0], &recipes, false));
        assert!(accept_paid_result(&mut legacy, &after, &[0], &recipes[1..], false));
        assert!(!accept_paid_result(&mut legacy, &after, &[0], &recipes[1..], false));
        let award = legacy.take_cooking().ok_or("legacy award")?;
        assert_eq!(award.recipes.len(), 1);
        assert!(award.recipes.contains("xp_fixture:paid_potato"));
        assert!(legacy.take_cooking().is_none());

        let mut refused = transaction();
        assert!(!accept_paid_result(&mut refused, &after, &[0], &invalid, true));
        assert!(!accept_paid_result(&mut refused, &unchanged, &[0], &recipes, true));
        assert!(!accept_paid_result(&mut refused, &after, &[1], &recipes, true));
        assert!(refused.take_cooking().is_none());
        let mut returned = transaction().with_return_slot(Some(0));
        assert!(!accept_paid_result(&mut returned, &after, &[0], &recipes, true));
        assert!(returned.take_cooking().is_none());

        let mut failed = transaction();
        assert!(accept_paid_result(&mut failed, &after, &[0], &recipes, true));
        assert!(!accept_paid_result(&mut failed, &after, &[0], &recipes, true));
        assert!(failed.take_cooking().is_none());
        // Even a later internal flag change cannot resurrect a discarded award.
        failed.committed = true;
        assert!(failed.take_cooking().is_none());

        let mut committed = transaction();
        assert!(accept_paid_result(&mut committed, &after, &[0, 0], &recipes, true));
        // Exercise the existing committed flag boundary, not actual persistence.
        committed.committed = true;
        assert!(!accept_paid_result(&mut committed, &after, &[0], &recipes, true));
        assert!(!accept_paid_result(&mut committed, &after, &[0], &recipes[1..], false));
        let award = committed.take_cooking().ok_or("prepared award")?;
        assert_eq!(award.items, vec![(i32::from(Item::GOLD_INGOT.id), 2)]);
        assert_eq!(award.recipes.len(), 2);
        assert!(award.recipes.contains("minecraft:gold_ingot_from_smelting_raw_gold"));
        assert!(award.recipes.contains("xp_fixture:paid_potato"));
        assert!(committed.take_cooking().is_none());
        Ok(())
    }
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
