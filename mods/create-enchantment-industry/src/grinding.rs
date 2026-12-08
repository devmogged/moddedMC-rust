//! Release 2.5.4 Fabric GrindstoneHelper arithmetic, independent of the host.
use std::sync::{Mutex, OnceLock, PoisonError};

use moddedmc_api::{
    InterfaceUnavailable,
    resources::{self, Resources},
    tags::{self, Tags},
};
use serde_json::Value as Json;

use crate::recipe_data::{self, Ingredient, UNITS_PER_MB};

static RESOURCES: OnceLock<Resources> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static RECIPES: Mutex<Option<(u64, Vec<Recipe>)>> = Mutex::new(None);

struct Recipe {
    input: Ingredient,
    amount: u32,
    duration: f32,
}

impl Recipe {
    fn parse(json: &Json) -> Option<Self> {
        if json.get("type")?.as_str()? != "create_enchantment_industry:grinding"
            || json.get("fabric:load_conditions").is_some()
        {
            return None;
        }
        let [input] = json.get("ingredients")?.as_array()?.as_slice() else {
            return None;
        };
        let [result] = json.get("results")?.as_array()?.as_slice() else {
            return None;
        };
        if result.get("fluid")?.as_str()? != "create_enchantment_industry:experience"
            || result.as_object()?.len() != 2
        {
            return None;
        }
        let droplets = result.get("amount")?.as_u64()?;
        if droplets == 0 || droplets % UNITS_PER_MB != 0 {
            return None;
        }
        let duration = match json.get("processingTime") {
            Some(value) => i32::try_from(value.as_u64()?).ok()?,
            None => 0,
        };
        Some(Self {
            input: Ingredient::parse(input)?,
            amount: u32::try_from(droplets / UNITS_PER_MB).ok()?,
            duration: duration as f32,
        })
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = RESOURCES.set(resources::require()?);
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

pub(crate) fn material(id: &str) -> Option<(u32, f32)> {
    #[cfg(test)]
    if RESOURCES.get().is_none() && id == "create:experience_nugget" {
        let data = include_str!(
            "../resources/data/create_enchantment_industry/recipe/grinding/experience_nugget.json"
        );
        let recipe = Recipe::parse(&serde_json::from_str(data).ok()?)?;
        return Some((recipe.amount, recipe.duration));
    }
    let resources = *RESOURCES.get()?;
    let tags = TAGS.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut recipes = RECIPES.lock().unwrap_or_else(PoisonError::into_inner);
    if recipes.as_ref().is_none_or(|(old, _)| *old != generation) {
        let parsed = recipe_data::paths(resources)
            .iter()
            .filter_map(|path| Recipe::parse(&serde_json::from_slice(&resources.read(path)?).ok()?))
            .collect();
        *recipes = Some((generation, parsed));
    }
    let recipe = recipes.as_ref()?.1.iter().find(|recipe| {
        recipe.input.matches("item", id, &|registry, tag, item| {
            tags.contains(registry, tag, item)
        })
    })?;
    Some((recipe.amount, recipe.duration))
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
    fn tagged_recipe_keeps_its_duration_and_exact_fluid_units() {
        let mut json = serde_json::json!({
            "type": "create_enchantment_industry:grinding",
            "ingredients": [{"tag": "fixture:materials"}],
            "results": [{"fluid": "create_enchantment_industry:experience", "amount": 567}],
            "processingTime": 90
        });
        let recipe = Recipe::parse(&json).unwrap();
        assert_eq!((recipe.amount, recipe.duration), (7, 90.));
        json["results"][0]["amount"] = serde_json::json!(568);
        assert!(Recipe::parse(&json).is_none());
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
