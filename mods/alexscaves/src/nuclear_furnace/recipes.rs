//! Resolve exactly one released Nuclear Furnace recipe family per server.
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use fastnbt::Value as Nbt;
use moddedmc_api::{
    content::World,
    crafting::{self, CookingKind, CookingRecipe},
    resources::{self, RecipeCache},
    stacks::{self, ItemStacks},
};
use moddedmc_processing_ingredients::{Candidates, RecipeInput};
use moddedmc_processing_results::{item_template, predicate_component};
use serde_json::Value;

use crate::{discovery::startup_setting, release_settings as release};

const TYPE: &str = "alexscaves:nuclear_furnace";
static CUSTOM: RecipeCache<Book> = RecipeCache::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Custom,
    Blasting,
    Smelting,
}

static MODE: LazyLock<Mode> = LazyLock::new(|| {
    Mode::configure(
        startup_setting(release::NUCLEAR_FURNACE_CUSTOM_TYPE),
        startup_setting(release::NUCLEAR_FURNACE_BLASTING_ONLY),
    )
});

pub(super) fn mode() -> Mode {
    *MODE
}

impl Mode {
    const fn configure(custom: bool, blasting_only: bool) -> Self {
        if custom {
            Self::Custom
        } else if blasting_only {
            Self::Blasting
        } else {
            Self::Smelting
        }
    }

    pub(super) const fn custom(self) -> bool {
        matches!(self, Self::Custom)
    }

    const fn multiplier(self) -> f32 {
        if matches!(self, Self::Smelting) {
            0.1
        } else {
            0.2
        }
    }

    pub(super) fn fission_ticks(self) -> i32 {
        (6400. * self.multiplier()).ceil() as i32
    }

    pub(super) fn cook_ticks(self, released: u32) -> u32 {
        ((released as f32 * self.multiplier()).ceil() as u32).max(5)
    }

    pub(super) fn find(self, world: World<'_>, id: &str, input: &[u8]) -> Option<CookingRecipe> {
        let kind = match self {
            Self::Blasting => CookingKind::Blasting,
            Self::Smelting => CookingKind::Smelting,
            Self::Custom => {
                return book()?
                    .recipes
                    .matching(id, || Some(Cow::Borrowed(input)))
                    .next()
                    .cloned();
            }
        };
        crafting::require().ok()?.cooking_recipe(world, kind, input)
    }
}

fn book() -> Option<Arc<Book>> {
    let resources = resources::require().ok()?;
    let (_, book) = CUSTOM.current(resources, |active| {
        active.item_recipe_book(|book: &mut Book, resource, bytes, tags, valid| {
            let _ = book.add(resource, bytes, tags, valid);
        })
    })?;
    Some(book)
}

pub(super) fn experience(world: World<'_>, id: &str) -> Option<f32> {
    // The active custom serializer is owned by this mod, not the vanilla manager.
    // Look up saved IDs across both, even if the operator changed its startup mode.
    crafting::require()
        .ok()?
        .cooking_experience_by_id(world, id)
        .or_else(|| book()?.experience.get(id).copied())
}

fn recipe_id(resource: &str) -> Option<String> {
    let (namespace, path) = resource.split_once(':')?;
    let path = path
        .strip_prefix("recipe/")
        .or_else(|| path.strip_prefix("recipes/"))?
        .strip_suffix(".json")?;
    (!namespace.is_empty() && !path.is_empty()).then(|| format!("{namespace}:{path}"))
}

#[derive(Default)]
struct Book {
    recipes: Candidates<CookingRecipe>,
    experience: BTreeMap<String, f32>,
}

impl Book {
    fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        valid: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Value = serde_json::from_slice(bytes).ok()?;
        if raw.get("type")?.as_str()? != TYPE {
            return None;
        }
        let input = RecipeInput::compile(
            raw.get("ingredient")?,
            &mut tags,
            ingredients,
            encode,
            predicate_component,
        )?;
        let result = encode_result(raw.get("result")?)?;
        if !valid(&result) {
            return None;
        }
        let ticks = match raw.get("cookingtime") {
            Some(value) => u32::try_from(value.as_i64()?).ok()?,
            None => 100, // ACRecipeRegistry's SimpleCookingSerializer
        };
        let experience = match raw.get("experience") {
            Some(value) => value.as_f64()? as f32,
            None => 0.0,
        };
        if !experience.is_finite() {
            return None;
        }
        let id = recipe_id(&id)?;
        self.experience.insert(id.clone(), experience);
        // An otherwise active recipe with an empty item tag can still pay an
        // earlier completion. It must not be considered as a match today.
        if input.is_empty() {
            return Some(());
        }
        self.recipes.insert(
            input,
            CookingRecipe {
                result,
                id,
                ticks,
                experience,
            },
        );
        Some(())
    }
}

fn ingredients(raw: &Value, tags: &mut impl FnMut(&str) -> Vec<String>) -> Option<Vec<String>> {
    if let Some(list) = raw.as_array() {
        let mut items = Vec::new();
        for leaf in list {
            if leaf.is_array() {
                return None;
            }
            items.extend(ingredients(leaf, tags)?);
        }
        return Some(items);
    }
    let leaf = if let Some(text) = raw.as_str() {
        text
    } else if let Some(tag) = raw.get("tag").and_then(Value::as_str) {
        return Some(tags(tag));
    } else {
        raw.get("item")?.as_str()?
    };
    if let Some(tag) = leaf.strip_prefix('#') {
        return Some(tags(tag));
    }
    let Nbt::String(id) = item_template(leaf, None)?.remove("id")? else {
        return None;
    };
    Some(vec![id])
}

fn encode(src: &Value, stacks: ItemStacks) -> Option<Vec<u8>> {
    let bytes = encode_result(src)?;
    (stacks.info(&bytes)?.count == 1).then_some(bytes)
}

fn encode_result(src: &Value) -> Option<Vec<u8>> {
    let id = src
        .as_str()
        .or_else(|| src.get("id").or_else(|| src.get("item"))?.as_str())?;
    let count = match src.get("count") {
        Some(value) => i32::try_from(value.as_i64()?).ok()?,
        None => 1,
    };
    let mut stack = item_template(id, src.get("components"))?;
    if count <= 0 {
        return None;
    }
    stack.insert("count".into(), Nbt::Int(count));
    let bytes = fastnbt::to_bytes(&stack).ok()?;
    // Validate on the host when a book is live. Offline unit tests supply a pure decoder.
    if let Ok(api) = stacks::require() {
        let info = api.info(&bytes)?;
        if info.count > info.max_count {
            return None;
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_mode_keeps_custom_priority_and_released_duration() {
        assert_eq!(Mode::configure(true, true), Mode::Custom);
        assert_eq!(Mode::configure(true, false), Mode::Custom);
        assert_eq!(Mode::configure(false, true), Mode::Blasting);
        assert_eq!(Mode::configure(false, false), Mode::Smelting);
        assert_eq!(Mode::Custom.fission_ticks(), 1280);
        assert_eq!(Mode::Blasting.fission_ticks(), 1280);
        assert_eq!(Mode::Smelting.fission_ticks(), 640);
        assert_eq!(Mode::Smelting.cook_ticks(201), 21);
        assert_eq!(Mode::Custom.cook_ticks(100), 20);
        assert_eq!(Mode::Smelting.cook_ticks(4), 5);
    }

    #[test]
    fn custom_book_resolves_the_drawn_type_and_original_default_ticks() {
        let mut book = Book::default();
        let bytes = br#"{"type":"alexscaves:nuclear_furnace","ingredient":{"tag":"demo:metals"},
                       "result":"minecraft:gold_ingot","experience":0.5}"#;
        book.add(
            "demo:recipe/gold.json".into(),
            bytes,
            |tag| {
                assert_eq!(tag, "demo:metals");
                vec!["minecraft:raw_iron".into()]
            },
            |stack| !stack.is_empty(),
        )
        .unwrap();
        assert!(
            book.recipes
                .matching("minecraft:raw_gold", || None)
                .next()
                .is_none()
        );
        let recipe = book
            .recipes
            .matching("minecraft:raw_iron", || None)
            .next()
            .unwrap();
        assert_eq!(recipe.ticks, 100);
        assert_eq!(recipe.experience, 0.5);
        assert_eq!(recipe.id, "demo:gold");
        assert_eq!(book.experience.get("demo:gold"), Some(&0.5));
        assert_eq!(
            fastnbt::from_bytes::<Nbt>(&recipe.result).unwrap(),
            fastnbt::nbt!({"id":"minecraft:gold_ingot","count":1})
        );
    }
}
