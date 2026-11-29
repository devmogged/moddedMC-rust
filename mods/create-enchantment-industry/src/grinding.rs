//! Release 2.5.4 Fabric GrindstoneHelper arithmetic, independent of the host.

/// Experience fluid output of the four unconditional material recipes, in mB.
pub fn material_yield(id: &str) -> Option<u32> {
    match id {
        "create:experience_nugget" | "create_enchantment_industry:super_experience_nugget" => {
            Some(3)
        }
        "create:experience_block" | "create_enchantment_industry:super_experience_block" => {
            Some(27)
        }
        _ => None,
    }
}

/// GrindstoneHelper adds a random integer in [0, ceil(sum / 2)).
/// The caller supplies the bounded random draw from the world RNG.
pub fn experience_bound(non_curse_min_costs: impl IntoIterator<Item = i32>) -> i32 {
    let sum = non_curse_min_costs
        .into_iter()
        .fold(0i32, i32::wrapping_add);
    if sum <= 0 { 0 } else { sum / 2 + sum % 2 }
}

pub fn recovered_experience(bound: i32, draw: i32) -> Option<i32> {
    if bound == 0 && draw == 0 {
        Some(0)
    } else if bound > 0 && (0..bound).contains(&draw) {
        Some(bound.wrapping_add(draw))
    } else {
        None
    }
}

/// Combining two damageable items adds five percent of maximum durability.
pub fn merged_damage(max_damage: i32, first: i32, second: i32) -> i32 {
    let remaining = max_damage
        .wrapping_sub(first)
        .wrapping_add(max_damage.wrapping_sub(second))
        .wrapping_add(max_damage.wrapping_mul(5) / 100);
    max_damage.wrapping_sub(remaining).max(0)
}

/// Only curses survive grinding. A duplicate curse retains the first
/// input's level, matching GrindstoneHelper.mergeEnchantsFrom.
pub fn retained_curses(
    first: &std::collections::BTreeMap<String, i32>,
    second: &std::collections::BTreeMap<String, i32>,
    is_curse: impl Fn(&str) -> bool,
) -> std::collections::BTreeMap<String, i32> {
    let mut result = std::collections::BTreeMap::new();
    for (id, level) in first.iter().chain(second.iter()) {
        if is_curse(id) {
            result.entry(id.clone()).or_insert(*level);
        }
    }
    result
}

/// The anvil prior-work penalty is rebuilt from the number of retained curses.
pub fn repair_cost(curses: usize) -> i32 {
    (0..curses).fold(0i32, |cost, _| cost.wrapping_mul(2).wrapping_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconditional_materials_produce_ordinary_experience() {
        assert_eq!(material_yield("create:experience_nugget"), Some(3));
        assert_eq!(material_yield("create:experience_block"), Some(27));
        assert_eq!(
            material_yield("create_enchantment_industry:super_experience_nugget"),
            Some(3)
        );
        assert_eq!(
            material_yield("create_enchantment_industry:super_experience_block"),
            Some(27)
        );
        assert_eq!(material_yield("minecraft:experience_bottle"), None);
    }

    #[test]
    fn experience_rounding_and_random_bounds() {
        assert_eq!(experience_bound([2, 3]), 3);
        assert_eq!(recovered_experience(3, 0), Some(3));
        assert_eq!(recovered_experience(3, 2), Some(5));
        assert_eq!(recovered_experience(3, 3), None);
        assert_eq!(recovered_experience(0, 0), Some(0));
        assert_eq!(experience_bound([i32::MAX, 1]), 0);
    }

    #[test]
    fn repair_bonus_and_full_repair() {
        assert_eq!(merged_damage(100, 80, 70), 45);
        assert_eq!(merged_damage(100, 20, 20), 0);
        assert_eq!(merged_damage(101, 100, 100), 94);
    }

    #[test]
    fn curses_preserve_first_level_and_rebuild_penalty() {
        let first =
            std::collections::BTreeMap::from([("binding".into(), 1), ("sharpness".into(), 5)]);
        let second =
            std::collections::BTreeMap::from([("binding".into(), 2), ("vanishing".into(), 1)]);
        let result = retained_curses(&first, &second, |id| matches!(id, "binding" | "vanishing"));
        assert_eq!(
            result,
            std::collections::BTreeMap::from([("binding".into(), 1), ("vanishing".into(), 1),])
        );
        assert_eq!(repair_cost(result.len()), 3);
        assert_eq!(repair_cost(0), 0);
    }
}
