//! Pay a placed Storage upgrade's native consumable and return its remainder together.
use moddedmc_api::{content::World, entities::Entity, interaction};

use crate::{
    API,
    double_chests::Container,
    inventory::{Inventory, stack_limit},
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
    let mut updated = inventory.clone();
    updated.take_one(slot, Some(stack))?;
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
        if shulkers::accepts(container.storage, &use_info.remainder)
            && stored.insert(&use_info.remainder, limit).is_some()
        {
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
