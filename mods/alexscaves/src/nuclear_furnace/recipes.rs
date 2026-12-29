//! Resolve exactly one released Nuclear Furnace recipe family per server.
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use moddedmc_api::{
    content::World,
    crafting::{self, CookingKind, CookingRecipe},
    resources, stacks,
};
use moddedmc_processing_ingredients::{Candidates, RecipeInput, legacy_cooking_items};
use moddedmc_processing_results::{legacy_cooking_stack, predicate_component, predicate_stack};
use serde_json::Value;

use crate::{discovery::startup_setting, release_machine_recipes, release_settings as release};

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

struct OrdinaryCooking;
impl moddedmc_api::services::machine_recipe_view::typed::Catalogue for OrdinaryCooking {
    fn visit(
        _: &mut dyn FnMut(moddedmc_api::services::machine_recipe_view::typed::Recipe<'_>) -> bool,
    ) -> bool {
        true
    }

    fn cooking() -> Option<moddedmc_api::services::machine_recipe_view::typed::Cooking<'static>> {
        let (kind, denominator) = match mode() {
            Mode::Blasting => (CookingKind::Blasting, 5),
            Mode::Smelting => (CookingKind::Smelting, 10),
            // The normal family must not appear in the exclusive custom mode.
            Mode::Custom => return None,
        };
        Some(
            moddedmc_api::services::machine_recipe_view::typed::Cooking {
                machine: super::CORE,
                kind,
                numerator: 1,
                denominator,
                minimum_ticks: 5,
            },
        )
    }
}

pub(super) fn publish_guide(
    registry: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    use moddedmc_api::services::machine_recipe_view::typed;
    typed::publish::<OrdinaryCooking>(registry, "alexscaves")
}

fn book() -> Option<Arc<Book>> {
    release_machine_recipes::current(resources::require().ok()?)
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
pub(crate) struct Book {
    recipes: Candidates<CookingRecipe>,
    experience: BTreeMap<String, f32>,
}

impl Book {
    pub(crate) fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        valid: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Value = serde_json::from_slice(bytes).ok()?;
        let envelope = release_machine_recipes::native_typed_cooking(&raw)?;
        let input = RecipeInput::compile(
            envelope.ingredient()?,
            &mut tags,
            legacy_cooking_items,
            |source, stacks| {
                predicate_stack(source, |bytes| {
                    let info = stacks.info(bytes)?;
                    (info.count <= info.max_count).then_some(info.count)
                })
            },
            predicate_component,
        )?;
        let result = encode_result(envelope.result()?)?;
        if !valid(&result) {
            return None;
        }
        let (ticks, experience) = envelope.timing()?;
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

fn encode_result(src: &Value) -> Option<Vec<u8>> {
    let bytes = legacy_cooking_stack(src)?;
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
    use fastnbt::Value as Nbt;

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

    #[test]
    fn generated_native_recipe_envelope_preserves_cooking_admission() {
        let raw = serde_json::json!({
            "type": "alexscaves:nuclear_furnace",
            "ingredient": {"item": "minecraft:raw_iron"},
            "result": "minecraft:iron_ingot",
            "conditions": []
        });
        let envelope = release_machine_recipes::native_typed_cooking(&raw).unwrap();
        assert_eq!(envelope.ingredient(), raw.get("ingredient"));
        assert_eq!(envelope.result(), raw.get("result"));
        assert_eq!(envelope.timing(), Some((100, 0.0)));
        let mut explicit = raw.clone();
        explicit["cookingtime"] = serde_json::json!(0);
        explicit["experience"] = serde_json::json!(-0.5);
        assert_eq!(
            release_machine_recipes::native_typed_cooking(&explicit)
                .unwrap()
                .timing(),
            Some((0, -0.5))
        );
        for time in [
            serde_json::json!(-1),
            serde_json::json!(4_294_967_296_u64),
            serde_json::json!(0.5),
        ] {
            let mut bad = raw.clone();
            bad["cookingtime"] = time;
            assert!(
                release_machine_recipes::native_typed_cooking(&bad)
                    .unwrap()
                    .timing()
                    .is_none()
            );
        }
        let mut bad = raw.clone();
        bad["experience"] = serde_json::json!(1e100);
        assert!(
            release_machine_recipes::native_typed_cooking(&bad)
                .unwrap()
                .timing()
                .is_none()
        );
        let mut partial = raw;
        partial.as_object_mut().unwrap().remove("result");
        assert!(
            release_machine_recipes::native_typed_cooking(&partial)
                .unwrap()
                .result()
                .is_none()
        );
        partial["type"] = serde_json::json!("minecraft:smelting");
        assert!(release_machine_recipes::native_typed_cooking(&partial).is_none());
    }
}
