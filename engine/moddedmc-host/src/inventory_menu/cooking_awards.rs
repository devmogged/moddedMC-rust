//! Notifications from a real cooking output click, published only after commit. Automations do not enter here.
use std::collections::BTreeSet;

use moddedmc_api::abi::{
    InventoryMenuManagedChange, ManagedCookingAwardsV1, ManagedCookingAwardsV2, Str,
};
use pumpkin_core::{
    entity::player::{Player, advancement::trigger::AdvancementTrigger},
    server::recipe::{RecipeManager, RecipeOriginSnapshot},
};
use pumpkin_data::{recipes::get_recipe_experience, statistic::StatisticCategory};
use pumpkin_protocol::{
    codec::recipe::{DynamicRecipe, OwnedCookingRecipeType},
    java::client::play::CRecipeBookUnlock,
};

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
    let server = if preparing {
        let Some(server) = tx.cooking_prepare_server() else {
            return false;
        };
        Some(server)
    } else {
        None
    };
    let manager = server.as_ref().map(|server| server.recipe_manager.as_ref());
    accept_paid_result(tx, after, output_slots, proofs, preparing, manager)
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
    manager: Option<&RecipeManager>,
) -> bool {
    let Some(before) = cooking_before(tx, preparing) else {
        return false;
    };
    if before.len() != after.len() {
        return false;
    }
    let Some(mut award) = from_paid_result(before, after, slots, proofs, preparing) else {
        return false;
    };
    if preparing {
        let Some(manager) = manager else {
            return false;
        };
        let snapshot = manager.recipe_origin_snapshot();
        let Some(live) = current_recipe_claims(manager, &snapshot, &award.recipes) else {
            return false;
        };
        award.recipes = live;
    }
    tx.record_cooking(award);
    true
}

/// Resolve the owner's cooking-experience priority over one immutable catalog:
/// a unique dynamic cooking definition, then unblocked generated vanilla.
/// Ambiguous duplicate live IDs refuse, as do invalid live definitions.
/// An absent ID may retire only in a coherent catalog; invalid live data refuses
/// the entire paid preparation. One final coherent revision check also refuses
/// a catalog change during resolution, without repeated per-ID live lookups.
fn current_recipe_claims(
    manager: &RecipeManager,
    snapshot: &RecipeOriginSnapshot,
    recipes: &BTreeSet<String>,
) -> Option<BTreeSet<String>> {
    let mut live = BTreeSet::new();
    for recipe in snapshot.recipes() {
        let Some(id) = recipe.recipe_id() else {
            continue;
        };
        if !recipes.contains(id) {
            continue;
        }
        let DynamicRecipe::Cooking(recipe) = recipe else {
            // A live non-cooking definition with the same paid ID is an
            // unsupported type replacement, not a retired recipe.
            return None;
        };
        let recipe = match recipe {
            OwnedCookingRecipeType::Blasting(recipe)
            | OwnedCookingRecipeType::Smelting(recipe)
            | OwnedCookingRecipeType::Smoking(recipe)
            | OwnedCookingRecipeType::CampfireCooking(recipe) => recipe,
        };
        if live.contains(id) {
            return None;
        }
        if !recipe.experience.is_finite() || recipe.experience < 0.0 {
            return None;
        }
        live.insert(id.to_owned());
    }
    for id in recipes {
        if live.contains(id)
            || snapshot
                .blocked_vanilla()
                .is_some_and(|blocked| blocked.contains(id.as_str()))
        {
            continue;
        }
        if let Some(xp) = get_recipe_experience(id) {
            if !xp.is_finite() || xp < 0.0 {
                return None;
            }
            live.insert(id.clone());
        } else if id.starts_with("minecraft:") {
            // The generated cooking table cannot prove absence from every
            // other unblocked vanilla recipe kind. Retain that claim instead.
            return None;
        }
    }
    (manager.recipe_origin_snapshot().revision() == snapshot.revision()).then_some(live)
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
    use pumpkin_data::{item::Item, item_stack::ItemStack, recipes::RecipeCategoryTypes};
    use pumpkin_protocol::codec::recipe::{
        OwnedBrewingRecipe, OwnedCookingRecipe, OwnedRecipeIngredient, OwnedRecipeResult,
    };
    use std::{collections::HashSet, sync::Arc};

    const VANILLA: &str = "minecraft:gold_ingot_from_smelting_raw_gold";
    const CUSTOM: &str = "test:custom_gold";
    const RETIRED: &str = "test:retired_gold";

    fn custom_recipe(id: &'static str, experience: f32) -> DynamicRecipe {
        DynamicRecipe::Cooking(OwnedCookingRecipeType::Smelting(OwnedCookingRecipe {
            recipe_id: Arc::from(id),
            category: RecipeCategoryTypes::Misc,
            group: None,
            ingredient: OwnedRecipeIngredient::Simple(Arc::from("minecraft:raw_gold")),
            cooking_time: 200,
            experience,
            result: OwnedRecipeResult {
                item_id: Arc::from("minecraft:gold_ingot"),
                count: 1,
            },
        }))
    }

    fn check_legacy_and_refusals(
        transaction: &impl Fn() -> Transaction,
        after: [Str; 1],
        unchanged: [Str; 1],
        recipes: [Str; 4],
        legacy_recipe: [Str; 1],
        invalid: [Str; 2],
        manager: &RecipeManager,
    ) -> Result<(), &'static str> {
        let mut legacy = transaction();
        assert!(!accept_paid_result(
            &mut legacy,
            &after,
            &[0],
            &recipes,
            false,
            None
        ));
        legacy.committed = true;
        assert!(!accept_paid_result(
            &mut legacy,
            &after,
            &[0],
            &recipes,
            false,
            None
        ));
        assert!(accept_paid_result(
            &mut legacy,
            &after,
            &[0],
            &legacy_recipe,
            false,
            None
        ));
        assert!(!accept_paid_result(
            &mut legacy,
            &after,
            &[0],
            &legacy_recipe,
            false,
            None
        ));
        let award = legacy.take_cooking().ok_or("legacy award")?;
        assert_eq!(award.recipes.len(), 1);
        assert!(award.recipes.contains(CUSTOM));
        assert!(legacy.take_cooking().is_none());

        let mut refused = transaction();
        assert!(!accept_paid_result(
            &mut refused,
            &after,
            &[0],
            &recipes,
            true,
            None
        ));
        assert!(!accept_paid_result(
            &mut refused,
            &after,
            &[0],
            &invalid,
            true,
            Some(manager)
        ));
        assert!(!accept_paid_result(
            &mut refused,
            &unchanged,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(!accept_paid_result(
            &mut refused,
            &after,
            &[1],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(refused.take_cooking().is_none());
        let mut returned = transaction().with_return_slot(Some(0));
        assert!(!accept_paid_result(
            &mut returned,
            &after,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(returned.take_cooking().is_none());
        Ok(())
    }

    fn check_prepared_commit_and_invalid(
        transaction: &impl Fn() -> Transaction,
        after: [Str; 1],
        recipes: [Str; 4],
        legacy_recipe: [Str; 1],
        manager: &RecipeManager,
    ) -> Result<(), &'static str> {
        let mut failed = transaction();
        assert!(accept_paid_result(
            &mut failed,
            &after,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(!accept_paid_result(
            &mut failed,
            &after,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(failed.take_cooking().is_none());
        // Even a later internal flag change cannot resurrect a discarded award.
        failed.committed = true;
        assert!(failed.take_cooking().is_none());

        let mut committed = transaction();
        assert!(accept_paid_result(
            &mut committed,
            &after,
            &[0, 0],
            &recipes,
            true,
            Some(manager)
        ));
        // Exercise the existing committed flag boundary, not actual persistence.
        committed.committed = true;
        assert!(!accept_paid_result(
            &mut committed,
            &after,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(!accept_paid_result(
            &mut committed,
            &after,
            &[0],
            &legacy_recipe,
            false,
            None
        ));
        let award = committed.take_cooking().ok_or("prepared award")?;
        assert_eq!(award.items, vec![(i32::from(Item::GOLD_INGOT.id), 2)]);
        assert_eq!(award.recipes.len(), 2);
        assert!(award.recipes.contains(VANILLA));
        assert!(award.recipes.contains(CUSTOM));
        assert!(!award.recipes.contains(RETIRED));
        assert!(committed.take_cooking().is_none());

        let mut invalid_live = transaction();
        manager.set_recipes(vec![custom_recipe(CUSTOM, f32::NAN)]);
        assert!(!accept_paid_result(
            &mut invalid_live,
            &after,
            &[0],
            &recipes,
            true,
            Some(manager)
        ));
        assert!(invalid_live.take_cooking().is_none());
        Ok(())
    }

    #[test]
    fn cooking_awards_prepare_uses_paid_images_and_explicit_commit_gate() -> Result<(), &'static str>
    {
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
            Str::from(VANILLA),
            Str::from(CUSTOM),
            Str::from(CUSTOM),
            Str::from(RETIRED),
        ];
        let legacy_recipe = [Str::from(CUSTOM)];
        let invalid = [Str::from(CUSTOM), Str::from("minecraft:bad:recipe")];
        let manager = RecipeManager::new();
        manager.add_recipe(custom_recipe(CUSTOM, 1.0));
        // Actual saved stack decoding, recipe catalog snapshots, and the private
        // Transaction award/decision state. No world or external commit is simulated.
        let transaction = || {
            Transaction::new(std::ptr::null(), "test:cooking")
                .with_before_slots(vec![Some(paid.clone())])
        };
        check_legacy_and_refusals(
            &transaction,
            after,
            unchanged,
            recipes,
            legacy_recipe,
            invalid,
            &manager,
        )?;

        check_prepared_commit_and_invalid(
            &transaction,
            after,
            recipes,
            legacy_recipe,
            &manager,
        )
    }

    #[test]
    fn cooking_awards_recipe_snapshot_filters_retired_and_rejects_changed_revision() {
        let manager = RecipeManager::new();
        manager.add_recipe(custom_recipe(CUSTOM, 0.0));
        let recipes = BTreeSet::from([VANILLA.to_owned(), CUSTOM.to_owned(), RETIRED.to_owned()]);
        let before = manager.recipe_origin_snapshot();
        let live = BTreeSet::from([VANILLA.to_owned(), CUSTOM.to_owned()]);
        assert_eq!(
            current_recipe_claims(&manager, &before, &recipes),
            Some(live)
        );

        // The prior immutable snapshot retains its original dynamic recipe.
        // It cannot be used to retire or publish claims after the manager mutates.
        manager.set_datapack_recipes(Vec::new(), HashSet::from([VANILLA]));
        assert_ne!(
            before.revision(),
            manager.recipe_origin_snapshot().revision()
        );
        assert!(current_recipe_claims(&manager, &before, &recipes).is_none());
        let retired = manager.recipe_origin_snapshot();
        assert_eq!(
            current_recipe_claims(&manager, &retired, &recipes),
            Some(BTreeSet::new())
        );

        // A live but invalid dynamic definition is refusal, never retirement.
        manager.set_recipes(vec![custom_recipe(CUSTOM, -1.0)]);
        let invalid = manager.recipe_origin_snapshot();
        assert!(current_recipe_claims(&manager, &invalid, &recipes).is_none());

        // The same ID can still resolve to another live recipe kind, which
        // this cooking-only award interface must refuse instead of retiring.
        manager.set_recipes(vec![DynamicRecipe::Brewing(OwnedBrewingRecipe {
            recipe_id: Arc::from(CUSTOM),
            input_item: Arc::from("minecraft:potion"),
            input_potion: None,
            reagent: Arc::from("minecraft:sugar"),
            output_item: Arc::from("minecraft:potion"),
            output_potion: None,
        })]);
        let changed_kind = manager.recipe_origin_snapshot();
        assert!(current_recipe_claims(&manager, &changed_kind, &recipes).is_none());
        let unknown_vanilla = BTreeSet::from(["minecraft:crafting_table".to_owned()]);
        assert!(current_recipe_claims(&manager, &changed_kind, &unknown_vanilla).is_none());

        manager.set_recipes(vec![custom_recipe(CUSTOM, 1.0), custom_recipe(CUSTOM, 2.0)]);
        let duplicate = manager.recipe_origin_snapshot();
        assert!(current_recipe_claims(&manager, &duplicate, &recipes).is_none());
    }
}
