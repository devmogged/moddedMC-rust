//! One installed Hopper offer to an ordinary passive native receiver. The
//! same source slot pays all admitted physical credits in one native journal.
use super::*;
use moddedmc_api::containers::{BatchCredit, MixedItemBatch};

struct Credit {
    slot: u32,
    expected: Vec<u8>,
    offered: Vec<u8>,
}

/// None leaves the existing one-slot route in charge of unsupported targets.
/// Once admitted, a failed or stale batch never performs a separate debit.
pub(super) fn try_push(
    world: World<'_>,
    container: &Container,
    inventory: &Inventory,
    (position, face, state): (Pos, u8, u32),
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<bool> {
    let api = API.get()?;
    let state_name = api.content.describe_state(state)?;
    let (payment, slots) = match state_name.split('[').next()? {
        "minecraft:barrel" => (containers::require_mixed_item_batch().ok()?, 27),
        "minecraft:chest" | "minecraft:trapped_chest" if state_name.contains("type=single") => {
            (containers::require_mixed_item_batch().ok()?, 27)
        }
        "minecraft:chest" | "minecraft:trapped_chest" => {
            (containers::require_paired_mixed_item_batch().ok()?, 54)
        }
        _ => return None,
    };
    // The real native preflight checks the closed, loaded passive inventory
    // (both halves for a paired chest), without triggering deferred loot.
    if !containers::require_catalogue_bucket()
        .ok()?
        .can_inspect_native(world, position, state)
    {
        return None;
    }
    let Some(block) = CAPABILITIES.get()?.containers.at(world, position, face) else {
        return Some(false);
    };
    if block.slots() != Some(slots) {
        return Some(false);
    }
    let target = Endpoint::Block(block);
    let Some((source, shadow, credits)) = plan(&target, slots, inventory, hopper, config) else {
        return Some(false);
    };
    // Preserve the existing route for one credit or any empty destination.
    // Matching partials establish the released aggregate budget independently
    // of the native handler's as-yet unqualified empty-slot ordering.
    if credits.len() == 1 || credits.iter().any(|credit| credit.expected.is_empty()) {
        return None;
    }
    Some(
        settle(
            world,
            container,
            source,
            shadow,
            &credits,
            payment,
            (position, face, state),
        )
        .unwrap_or(false),
    )
}

fn plan(
    target: &Endpoint<'_>,
    slots: u32,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<(usize, Inventory, Vec<Credit>)> {
    let stacks = API.get()?.stacks;
    for source in 0..inventory.capacity() {
        let Some((count, sample)) = inventory.preview(source) else {
            continue;
        };
        if !push_matches(target, slots, inventory, hopper, config, &sample)? {
            continue;
        }
        let native = native_stack(&sample)?;
        let max = stacks.info(&native)?.max_count;
        if max == 0 {
            return None;
        }
        let limit = count.min(hopper.limit);
        let mut left = limit;
        let mut credits = Vec::new();
        // Keep the existing complete physical handler order; one source
        // resource is offered to every eligible slot rather than stopping
        // after the first partial acceptance. Each trial has a unique slot.
        for slot in 0..slots {
            if left == 0 {
                break;
            }
            let expected = target.stack(slot).unwrap_or_default();
            let offered = left.min(max);
            let bytes = native_stack(&limited::remainder(&sample, i32::try_from(offered).ok()?)?)?;
            let Some(paid) = target.accepts(slot, &bytes, offered) else {
                continue;
            };
            if paid == 0 || paid > offered {
                continue;
            }
            credits.push(Credit {
                slot,
                expected,
                offered: native_stack(&limited::remainder(&sample, i32::try_from(paid).ok()?)?)?,
            });
            left -= paid;
        }
        let paid = limit - left;
        if paid == 0 {
            continue;
        }
        let mut shadow = inventory.clone();
        let debit = shadow.take(source, paid, None)?;
        shadow.take(source, paid, Some(&debit))?;
        return Some((source, shadow, credits));
    }
    None
}

fn settle(
    world: World<'_>,
    container: &Container,
    source: usize,
    shadow: Inventory,
    credits: &[Credit],
    payment: MixedItemBatch,
    (position, face, state): (Pos, u8, u32),
) -> Option<bool> {
    let credits: Vec<_> = credits
        .iter()
        .map(|credit| BatchCredit {
            slot: credit.slot,
            expected: &credit.expected,
            offered: &credit.offered,
        })
        .collect();
    automation::persist_inventory(world, container, shadow, source, |inventory| {
        container.commit_with(inventory, |participants| {
            payment.credit(world, position, face, state, false, &credits, participants)
        })
    })
}
