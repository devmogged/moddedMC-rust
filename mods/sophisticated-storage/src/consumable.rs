//! Pay a placed Storage upgrade's native consumable and return its remainder together.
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
    if compressed
        && (!matches!(policy, Remainder::FoodPlayerFallback)
            || !compression::admits_ordinary_feeding(container, inventory))
    {
        return None;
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
            && if compressed {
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
