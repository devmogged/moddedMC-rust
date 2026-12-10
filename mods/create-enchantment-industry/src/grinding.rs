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

/// The anvil prior-work penalty is rebuilt from the number of retained curses.
pub fn repair_cost(curses: usize) -> i32 {
    (0..curses).fold(0i32, |cost, _| cost.wrapping_mul(2).wrapping_add(1))
}
