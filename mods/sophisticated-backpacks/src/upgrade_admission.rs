//! Existing upgrade group and infinity admission rules.

use super::{
    NS, Stack, UPGRADE_ITEMS, item_id, processing, same_stack, single_item_id, storage_config,
};

pub(super) fn admin_infinity(raw: &[u8]) -> bool {
    single_item_id(raw).as_deref() == Some("sophisticatedbackpacks:infinity_upgrade")
}
pub(super) fn infinity_mode(slots: &[Stack]) -> u8 {
    if slots.iter().flatten().any(|raw| admin_infinity(raw)) {
        2
    } else if slots.iter().flatten().any(|raw| {
        single_item_id(raw).as_deref() == Some("sophisticatedbackpacks:survival_infinity_upgrade")
    }) {
        1
    } else {
        0
    }
}
// The managed host restores the exact saved seed after each extraction.
// Validate that invariant again before publishing the archive, including
// permission to populate empty slots. Unsafe legacy stacks remain finite.
pub(super) fn valid_infinity_change(
    mode: u8,
    admin: bool,
    before: &[Stack],
    after: &[Stack],
) -> bool {
    before.len() == after.len()
        && before.iter().zip(after).all(|(old, new)| {
            if same_stack(old, new) {
                return true;
            }
            match old.as_deref() {
                Some(raw) if processing::safe_stack(raw) => false,
                Some(_) => new.is_none(),
                None => (mode != 2 || admin) && new.as_deref().is_some_and(processing::safe_stack),
            }
        })
}
fn upgrade_counts(slots: &[Stack]) -> [usize; 10] {
    let mut groups = [0; 10];
    for stack in slots.iter().flatten() {
        // Unknown legacy items have no upgrade family. The insertion predicate
        // rejects new invalid items; counting them here would trap them.
        let Some(id) = item_id(stack) else {
            continue;
        };
        let Some(id) = id.strip_prefix(NS).filter(|id| UPGRADE_ITEMS.contains(id)) else {
            continue;
        };
        let group = match id {
            id if id.starts_with("stack_upgrade_") || id.starts_with("stack_downgrade_") => 0,
            "smelting_upgrade"
            | "auto_smelting_upgrade"
            | "smoking_upgrade"
            | "auto_smoking_upgrade"
            | "blasting_upgrade"
            | "auto_blasting_upgrade" => 1,
            "jukebox_upgrade" | "advanced_jukebox_upgrade" => 2,
            "inception_upgrade" => 3,
            "everlasting_upgrade" => 4,
            "tool_swapper_upgrade" | "advanced_tool_swapper_upgrade" => 5,
            "mob_catcher_upgrade" | "advanced_mob_catcher_upgrade" => 6,
            "tank_upgrade" => 7,
            "battery_upgrade" => 8,
            "sleeping_upgrade" => 9,
            _ => continue,
        };
        groups[group] += 1;
    }
    groups
}
pub(super) fn valid_upgrades(previous: &[Stack], slots: &[Stack]) -> bool {
    if infinity_mode(slots) != 0
        && slots.iter().flatten().count() > 1
        && slots
            .iter()
            .zip(previous)
            .any(|(new, old)| new.is_some() && !same_stack(new, old))
    {
        return false;
    }
    let (old, new) = (upgrade_counts(previous), upgrade_counts(slots));
    // Existing worlds may contain upgrades installed before all conflicts were enforced.
    // Allow taking them out, but never increase an over-limit group.
    storage_config::permits_counts(previous, slots)
        && new
            .into_iter()
            .zip(old)
            .zip(storage_config::group_limits())
            .all(|((count, previous), max)| count <= max.max(previous))
}
