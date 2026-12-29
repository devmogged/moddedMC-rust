use std::{
    collections::HashMap,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, content::World, effects::Effects, items::ItemDefaults,
    resources::Resources, tags::Tags,
};
use rand::Rng;
use serde::Deserialize;

use crate::cutting::{Ingredient, ResultItem};

pub(crate) const INPUT_SLOTS: usize = 6;

pub(super) fn particle_position(pos: Pos, y: f64, radius: f64, random: &mut impl Rng) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5 + random.random_range(-radius..radius),
        f64::from(pos.y) + y,
        f64::from(pos.z) + 0.5 + random.random_range(-radius..radius),
    ]
}

pub(super) fn steam(
    effects: Effects,
    world: World<'_>,
    pos: Pos,
    height: f64,
    random: &mut impl Rng,
) {
    let position = particle_position(pos, height + 0.3, 0.2, random);
    let rise = if random.random() { 0.015 } else { 0.005 };
    effects.custom_particles(
        world,
        "farmersdelight:steam",
        position,
        [0.0, rise, 0.0],
        1.0,
        0,
        32.0,
    );
}

#[derive(Clone, Deserialize)]
pub(crate) struct CampfireRecipe {
    ingredient: Ingredient,
    pub result: ResultItem,
    #[serde(rename = "cookingtime", default = "default_campfire_time")]
    pub cook_time: u32,
}

const fn default_campfire_time() -> u32 {
    600
}

const MAX_CAMPFIRE_MATCH_CACHE: usize = 512;

#[derive(Default)]
struct CampfireCache {
    generation: u64,
    recipes: Vec<CampfireRecipe>,
    by_item: HashMap<String, Option<usize>>,
}

static CAMPFIRE: LazyLock<RwLock<CampfireCache>> = LazyLock::new(RwLock::default);

pub(crate) fn campfire_recipe(
    resources: Resources,
    tags: Tags,
    item: &str,
) -> Option<CampfireRecipe> {
    let generation = resources.generation();
    {
        let cache = CAMPFIRE.read().unwrap_or_else(PoisonError::into_inner);
        if cache.generation == generation
            && let Some(&matched) = cache.by_item.get(item)
        {
            return matched.and_then(|index| cache.recipes.get(index).cloned());
        }
    }
    let mut cache = CAMPFIRE.write().unwrap_or_else(PoisonError::into_inner);
    if cache.generation != generation {
        let loaded = resources
            .list("recipe")?
            .into_iter()
            .filter_map(|path| {
                let bytes = resources.read(&path)?;
                let text = std::str::from_utf8(&bytes).ok()?;
                if !text.contains("\"minecraft:campfire_cooking\"") {
                    return None;
                }
                #[derive(Deserialize)]
                struct File {
                    #[serde(rename = "type")]
                    kind: String,
                    #[serde(flatten)]
                    recipe: CampfireRecipe,
                }
                let file: File = serde_json::from_str(text).ok()?;
                (file.kind == "minecraft:campfire_cooking"
                    && file.recipe.cook_time > 0
                    && file.recipe.ingredient.valid()
                    && file.recipe.result.valid())
                .then_some(file.recipe)
            })
            .collect();
        cache.generation = generation;
        cache.recipes = loaded;
        cache.by_item.clear();
    }
    if let Some(&matched) = cache.by_item.get(item) {
        return matched.and_then(|index| cache.recipes.get(index).cloned());
    }
    let matched = cache.recipes.iter().position(|recipe| {
        recipe
            .ingredient
            .matches(item, &|id, tag| tags.contains("item", tag, id), &|_, _| {
                false
            })
    });
    if cache.by_item.len() >= MAX_CAMPFIRE_MATCH_CACHE {
        cache.by_item.clear();
    }
    cache.by_item.insert(item.to_owned(), matched);
    matched.and_then(|index| cache.recipes.get(index).cloned())
}

pub(super) fn register_foods(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, name, profile) in [
        ("baked_cod_stew", "Baked Cod Stew", "BAKED_COD_STEW"),
        ("beef_stew", "Beef Stew", "BEEF_STEW"),
        ("bone_broth", "Bone Broth", "BONE_BROTH"),
        ("chicken_soup", "Chicken Soup", "CHICKEN_SOUP"),
        ("cooked_rice", "Cooked Rice", "COOKED_RICE"),
        ("dog_food", "Dog Food", "DOG_FOOD"),
        ("fish_stew", "Fish Stew", "FISH_STEW"),
        ("fried_rice", "Fried Rice", "FRIED_RICE"),
        ("mushroom_rice", "Mushroom Rice", "MUSHROOM_RICE"),
        ("noodle_soup", "Noodle Soup", "NOODLE_SOUP"),
        ("onion_soup", "Onion Soup", "ONION_SOUP"),
        (
            "pasta_with_meatballs",
            "Pasta With Meatballs",
            "PASTA_WITH_MEATBALLS",
        ),
        (
            "pasta_with_mutton_chop",
            "Pasta With Mutton Chop",
            "PASTA_WITH_MUTTON_CHOP",
        ),
        ("pumpkin_soup", "Pumpkin Soup", "PUMPKIN_SOUP"),
        ("ratatouille", "Ratatouille", "RATATOUILLE"),
        ("squid_ink_pasta", "Squid Ink Pasta", "SQUID_INK_PASTA"),
        (
            "vegetable_noodles",
            "Vegetable Noodles",
            "VEGETABLE_NOODLES",
        ),
        ("vegetable_soup", "Vegetable Soup", "VEGETABLE_SOUP"),
    ] {
        crate::register_food(
            defaults,
            registry,
            id,
            name,
            profile,
            Some(("minecraft:bowl", 16)),
        )?;
    }
    for (id, name, profile, container) in [
        (
            "apple_cider",
            "Apple Cider",
            "APPLE_CIDER",
            Some(("minecraft:glass_bottle", 16)),
        ),
        ("cabbage_rolls", "Cabbage Rolls", "CABBAGE_ROLLS", None),
        ("dumplings", "Dumplings", "DUMPLINGS", None),
        (
            "glow_berry_custard",
            "Glow Berry Custard",
            "GLOW_BERRY_CUSTARD",
            Some(("minecraft:glass_bottle", 16)),
        ),
        (
            "tomato_sauce",
            "Tomato Sauce",
            "TOMATO_SAUCE",
            Some(("minecraft:bowl", 64)),
        ),
        ("wheat_dough", "Wheat Dough", "WHEAT_DOUGH", None),
    ] {
        crate::register_food(defaults, registry, id, name, profile, container)?;
    }
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RecipeBookTab {
    Meals,
    Drinks,
    #[default]
    Misc,
}

impl RecipeBookTab {
    pub(crate) const fn as_str(&self) -> &'static str {
        match self {
            Self::Meals => "meals",
            Self::Drinks => "drinks",
            Self::Misc => "misc",
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct CookingRecipe {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub recipe_book_tab: RecipeBookTab,
    ingredients: Vec<Ingredient>,
    pub result: ResultItem,
    pub container: Option<ResultItem>,
    #[serde(default)]
    pub experience: f32,
    #[serde(rename = "cookingtime", default = "default_cook_time")]
    pub cook_time: u32,
}

const fn default_cook_time() -> u32 {
    200
}

impl CookingRecipe {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let recipe: Self = serde_json::from_slice(bytes).ok()?;
        (recipe.kind == "farmersdelight:cooking"
            && (1..=INPUT_SLOTS).contains(&recipe.ingredients.len())
            && recipe.ingredients.iter().all(Ingredient::valid)
            && recipe.result.valid()
            && recipe.container.as_ref().is_none_or(ResultItem::valid)
            && recipe.experience.is_finite()
            && recipe.experience >= 0.0
            && recipe.cook_time > 0)
            .then_some(recipe)
    }

    pub(crate) fn ingredients(&self) -> &[Ingredient] {
        &self.ingredients
    }

    pub(crate) fn matches<S>(
        &self,
        input: &[S],
        matches: impl Fn(&Ingredient, &S) -> bool,
    ) -> bool {
        if input.len() != self.ingredients.len() {
            return false;
        }
        let mut candidates = [0u8; INPUT_SLOTS];
        for (ingredient, mask) in self.ingredients.iter().zip(&mut candidates) {
            for (slot, stack) in input.iter().enumerate() {
                if matches(ingredient, stack) {
                    *mask |= 1 << slot;
                }
            }
        }
        // Ingredient tags overlap. A broad tag must leave a slot for a narrower match.
        assign(&candidates[..input.len()], 0)
    }
}

fn assign(candidates: &[u8], used: u8) -> bool {
    let Some((&mask, rest)) = candidates.split_first() else {
        return true;
    };
    let mut available = mask & !used;
    while available != 0 {
        let option = 1 << available.trailing_zeros();
        if assign(rest, used | option) {
            return true;
        }
        available &= !option;
    }
    false
}

#[cfg(test)]
mod recipe_match_tests {
    use super::CookingRecipe;

    #[test]
    fn vegetable_noodles_does_not_double_spend_overlapping_ingredients() {
        let recipe = CookingRecipe::read(include_bytes!(
            "../resources/data/farmersdelight/recipe/cooking/vegetable_noodles.json"
        ))
        .expect("shipped vegetable noodles recipe");
        let has_tag = |item: &str, tag: &str| match tag {
            "c:crops/carrot" => item == "minecraft:carrot",
            "c:mushrooms" => item == "minecraft:brown_mushroom",
            "c:foods/pasta" => item == "farmersdelight:raw_pasta",
            "c:foods/leafy_green" => matches!(item, "demo:both_tags" | "demo:leaf_only"),
            "c:foods/vegetable" => matches!(item, "demo:both_tags" | "minecraft:melon_slice"),
            _ => false,
        };
        let attempt = |first, second| {
            recipe.matches(
                &[
                    first,
                    second,
                    "minecraft:carrot",
                    "minecraft:brown_mushroom",
                    "farmersdelight:raw_pasta",
                ],
                |ingredient, item| ingredient.matches(item, &has_tag, &|_, _| false),
            )
        };

        // The first slot can satisfy either tag; reserve it for the vegetable.
        assert!(attempt("demo:both_tags", "demo:leaf_only"));
        assert!(attempt("demo:leaf_only", "demo:both_tags"));
        assert!(!attempt("demo:both_tags", "minecraft:stone"));
        assert!(!attempt("minecraft:melon_slice", "demo:leaf_only"));
        assert_eq!(recipe.result.id, "farmersdelight:vegetable_noodles");
        assert_eq!(recipe.result.count, 1);
    }
}
