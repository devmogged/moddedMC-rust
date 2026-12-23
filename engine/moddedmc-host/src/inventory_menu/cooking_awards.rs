//! Notifications from a committed real cooking output click. Automations do not enter here.
use std::{collections::BTreeSet, sync::Arc};

use moddedmc_api::abi::{InventoryMenuManagedChange, ManagedCookingAwardsV1, Str};
use pumpkin_core::entity::player::{Player, advancement::trigger::AdvancementTrigger};
use pumpkin_data::statistic::StatisticCategory;
use pumpkin_protocol::java::client::play::{
    CRecipeBookUnlock, recipe_display_ids, recipe_key_matches,
};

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
    for slot in slots.iter().copied().collect::<BTreeSet<_>>() {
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
            items.push((i32::from(previous.item.id), i32::try_from(count).ok()?));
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
        if !crate::valid_id(id) {
            return None;
        }
        recipes.insert(id.to_owned());
    }
    Some(Award { items, recipes })
}

pub fn publish(player: &Player, award: Award) {
    let Some(live) = player.world().get_player_by_uuid(player.gameprofile.id) else {
        return;
    };
    // Do not dispatch advancement rewards from inside a live menu/inventory
    // borrow: a rewarded function may itself write to the player's inventory.
    let receiver = Arc::downgrade(&live);
    let _ = live.spawn_task(async move {
        let Some(player) = receiver.upgrade() else {
            return;
        };
        for (item, count) in award.items {
            player.increment_stat(StatisticCategory::Crafted, item, count);
        }
        if award.recipes.is_empty() {
            return;
        }
        if let Some(server) = player.world().server.upgrade() {
            let book = server.recipe_manager.get_dynamic_recipes_internal();
            let blocked = server.recipe_manager.blocked_vanilla_recipes();
            let display_ids: Vec<_> = recipe_display_ids(&book, blocked.as_deref())
                .filter_map(|(_, key)| key)
                .collect();
            let represented: Vec<&str> = award
                .recipes
                .iter()
                .map(String::as_str)
                .filter(|id| {
                    display_ids
                        .iter()
                        .any(|display| recipe_key_matches(display, id))
                })
                .collect();
            if !represented.is_empty() {
                player.try_send_client_packet(&CRecipeBookUnlock {
                    dynamic_recipes: &book,
                    recipe_ids: &represented,
                    blocked_vanilla: blocked.as_deref(),
                });
            }
        }
        for recipe_id in award.recipes {
            player.trigger_advancement(AdvancementTrigger::RecipeUnlocked {
                recipe_id: recipe_id.clone(),
            });
            player.trigger_advancement(AdvancementTrigger::RecipeCrafted { recipe_id });
        }
    });
}
