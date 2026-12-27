//! Standalone Fabric 2.5.4 printing recipes from the effective datapack.
//! The source matches two ordered item ingredients and one fluid ingredient,
//! consumes one base, never consumes the template, and returns the first
//! ProcessingOutput stack (not a chance roll). Fabric amounts are droplets.
//! Sequenced assembly and legacy nonempty SNBT require separate interfaces.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    fluid_world::{self, FluidRegistration},
    resources::{self, Resources},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use serde_json::Value as Json;

type Tag = HashMap<String, Value>;
use crate::{
    recipe_data::{Ingredient, UNITS_PER_MB, canonical},
    release_machine_recipes,
};
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static FLUIDS: OnceLock<FluidRegistration> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = RESOURCES.set(resources::require()?);
    let _ = STACKS.set(stacks::require()?);
    let _ = TAGS.set(tags::require()?);
    let _ = FLUIDS.set(fluid_world::require_registration()?);
    Ok(())
}

impl Ingredient {
    fn matches_fluid(&self, id: &str, tags: &impl Fn(&str, &str, &str) -> bool) -> bool {
        if self.matches("fluid", id, tags) {
            return true;
        }
        match id {
            "minecraft:water" => self.matches("fluid", "minecraft:flowing_water", tags),
            "minecraft:flowing_water" => self.matches("fluid", "minecraft:water", tags),
            "minecraft:lava" => self.matches("fluid", "minecraft:flowing_lava", tags),
            "minecraft:flowing_lava" => self.matches("fluid", "minecraft:lava", tags),
            _ => FLUIDS
                .get()
                .and_then(|registry| registry.by_fluid(id))
                .is_some_and(|family| {
                    let other = if id == family.source {
                        &family.flowing
                    } else {
                        &family.source
                    };
                    self.matches("fluid", other, tags)
                }),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Recipe {
    base: Ingredient,
    template: Ingredient,
    fluid: Ingredient,
    cost: i32,
    result: Tag,
    sound: PrintSound,
}

#[derive(Clone, Debug)]
pub(super) struct PrintSound {
    pub id: String,
    pub volume: f32,
    pub minimum_pitch: f32,
    pub maximum_pitch: f32,
}

impl PrintSound {
    fn parse(sound: Option<&Json>) -> Self {
        let id = sound
            .and_then(|sound| sound.as_str().or_else(|| sound.get("sound")?.as_str()))
            .map_or_else(|| "minecraft:block.enchantment_table.use".into(), canonical);
        let param = |key, default| {
            sound
                .and_then(|sound| sound.get(key))
                .and_then(Json::as_f64)
                .map_or(default, |value| value as f32)
        };
        Self {
            id,
            volume: param("volume", 1.),
            minimum_pitch: param("minimum_pitch", 0.9),
            maximum_pitch: param("maximum_pitch", 1.1),
        }
    }
}

fn id(stack: &Tag) -> Option<&str> {
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    Some(id)
}

impl Recipe {
    fn parse(value: &Json) -> Option<Self> {
        let envelope = release_machine_recipes::native_legacy_printing(value)?;
        let mut items = Vec::new();
        let mut fluid = None;
        for ingredient in envelope.ingredients()? {
            if ingredient.get("fluid").is_some() || ingredient.get("fluidTag").is_some() {
                if fluid.is_some()
                    || !release_machine_recipes::native_legacy_nbt_empty(ingredient.get("nbt"))
                {
                    return None;
                }
                let amount = ingredient.get("amount")?.as_u64()?;
                if amount % UNITS_PER_MB != 0
                    || !(1..=crate::fluid_config::capacity() as u64)
                        .contains(&(amount / UNITS_PER_MB))
                {
                    return None;
                }
                let entry = match (ingredient.get("fluid"), ingredient.get("fluidTag")) {
                    (Some(id), None) => Ingredient::Item(canonical(id.as_str()?)),
                    (None, Some(tag)) => Ingredient::Tag(canonical(tag.as_str()?)),
                    _ => return None,
                };
                fluid = Some((entry, (amount / UNITS_PER_MB) as i32));
            } else {
                items.push(Ingredient::parse(ingredient)?);
            }
        }
        let [base, template] = <[Ingredient; 2]>::try_from(items).ok()?;
        let (fluid, cost) = fluid?;
        let (result_id, count) = envelope.result()?;
        let result_id = canonical(result_id);
        if result_id == "minecraft:air" {
            return None;
        }
        Some(Self {
            base,
            template,
            fluid,
            cost,
            result: Tag::from([
                ("id".into(), Value::String(result_id)),
                ("count".into(), Value::Int(count)),
            ]),
            sound: PrintSound::parse(value.get("sound")),
        })
    }

    fn matches(
        &self,
        template: &Tag,
        base: &Tag,
        fluid: Option<&str>,
        tags: &impl Fn(&str, &str, &str) -> bool,
    ) -> bool {
        id(template).is_some_and(|id| self.template.matches("item", id, tags))
            && id(base).is_some_and(|id| self.base.matches("item", id, tags))
            && fluid.is_none_or(|id| self.fluid.matches_fluid(id, tags))
    }
}

pub(crate) type Book = Vec<Recipe>;

pub(crate) fn add_recipe(book: &mut Book, raw: &Json) {
    if let Some(recipe) = Recipe::parse(raw) {
        book.push(recipe);
    }
}

pub(super) fn find(
    template: &Tag,
    base: &Tag,
    fluid: Option<&str>,
) -> Option<(i32, Tag, PrintSound)> {
    let recipes = release_machine_recipes::current(*RESOURCES.get()?)?;
    let tags = TAGS.get()?;
    let stacks = STACKS.get()?;
    let recipe = recipes.iter().find(|recipe| {
        recipe.matches(template, base, fluid, &|reg, tag, id| {
            tags.contains(reg, tag, id)
        }) && fastnbt::to_bytes(&recipe.result)
            .ok()
            .and_then(|bytes| stacks.info(&bytes))
            .is_some_and(|info| info.count > 0)
    })?;
    Some((recipe.cost, recipe.result.clone(), recipe.sound.clone()))
}

#[cfg(test)]
mod native_envelope_tests {
    use super::*;

    #[test]
    fn generated_native_recipe_envelopes_preserve_legacy_admission() {
        let printing = serde_json::json!({
            "type": "create_enchantment_industry:printing",
            "ingredients": [{"item": "paper"}, {"item": "book"},
                {"fluid": "minecraft:water", "amount": 81}],
            "results": [{"item": "book", "nbt": " {} "}]
        });
        let envelope = release_machine_recipes::native_legacy_printing(&printing).unwrap();
        assert_eq!(
            envelope.ingredients().unwrap(),
            printing["ingredients"].as_array().unwrap().as_slice()
        );
        assert_eq!(envelope.result(), Some(("book", 1)));
        for key in [
            "fabric:load_conditions",
            "neoforge:conditions",
            "conditions",
        ] {
            let mut rejected = printing.clone();
            rejected[key] = Json::Null;
            assert!(release_machine_recipes::native_legacy_printing(&rejected).is_none());
        }
        for changed in [
            serde_json::json!({"item": "book", "nbt": {"marked": 1}}),
            serde_json::json!({"item": "book", "components": {}}),
            serde_json::json!({"item": "book", "count": 100}),
            serde_json::json!({"item": "book", "count": 0}),
            serde_json::json!({"item": "book", "count": 1.5}),
        ] {
            let mut rejected = printing.clone();
            rejected["results"] = serde_json::json!([changed]);
            assert!(
                release_machine_recipes::native_legacy_printing(&rejected)
                    .unwrap()
                    .result()
                    .is_none()
            );
        }
        assert!(release_machine_recipes::native_legacy_nbt_empty(None));
        assert!(release_machine_recipes::native_legacy_nbt_empty(Some(
            &serde_json::json!({})
        )));
        assert!(!release_machine_recipes::native_legacy_nbt_empty(Some(
            &Json::Null
        )));

        let grinding = serde_json::json!({
            "type": "create_enchantment_industry:grinding",
            "ingredients": [{"tag": "minecraft:logs"}],
            "results": [{"fluid": "create_enchantment_industry:experience", "amount": 162}],
            "processingTime": 20,
            "neoforge:conditions": []
        });
        let envelope = release_machine_recipes::native_legacy_fluid_recipe(&grinding).unwrap();
        assert_eq!(envelope.input, &grinding["ingredients"][0]);
        assert_eq!(envelope.droplets, 162);
        assert_eq!(envelope.duration(), Some(20));
        let mut bad = grinding.clone();
        bad["fabric:load_conditions"] = Json::Null;
        assert!(release_machine_recipes::native_legacy_fluid_recipe(&bad).is_none());
        let mut bad = grinding.clone();
        bad["processingTime"] = serde_json::json!(-1);
        assert_eq!(
            release_machine_recipes::native_legacy_fluid_recipe(&bad)
                .unwrap()
                .duration(),
            None
        );
        let mut bad = grinding;
        bad["results"][0]["nbt"] = serde_json::json!({});
        assert!(release_machine_recipes::native_legacy_fluid_recipe(&bad).is_none());
    }
}
