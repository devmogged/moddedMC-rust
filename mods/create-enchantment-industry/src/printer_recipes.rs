//! Standalone Fabric 2.5.4 printing recipes from the effective datapack.
//! The source matches two ordered item ingredients and one fluid ingredient,
//! consumes one base, never consumes the template, and returns the first
//! ProcessingOutput stack (not a chance roll). Fabric amounts are droplets.
//! Sequenced assembly and legacy nonempty SNBT require separate interfaces.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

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
const TYPE: &str = "create_enchantment_industry:printing";
const UNITS_PER_MB: u64 = 81;
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static FLUIDS: OnceLock<FluidRegistration> = OnceLock::new();
static RECIPES: Mutex<Option<(u64, Vec<Recipe>)>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = RESOURCES.set(resources::require()?);
    let _ = STACKS.set(stacks::require()?);
    let _ = TAGS.set(tags::require()?);
    let _ = FLUIDS.set(fluid_world::require_registration()?);
    Ok(())
}

#[derive(Debug)]
enum Ingredient {
    Item(String),
    Tag(String),
    Alternatives(Vec<Ingredient>),
}

fn canonical(id: &str) -> String {
    if id.contains(':') {
        id.into()
    } else {
        format!("minecraft:{id}")
    }
}

impl Ingredient {
    fn parse(value: &Json) -> Option<Self> {
        if let Some(items) = value.as_array() {
            return (!items.is_empty()).then_some(Self::Alternatives(
                items.iter().map(Self::parse).collect::<Option<Vec<_>>>()?,
            ));
        }
        let object = value.as_object()?;
        if object.len() != 1 {
            return None;
        }
        if let Some(id) = object.get("item").and_then(Json::as_str) {
            return Some(Self::Item(canonical(id)));
        }
        Some(Self::Tag(canonical(object.get("tag")?.as_str()?)))
    }

    fn matches(&self, registry: &str, id: &str, tags: &impl Fn(&str, &str, &str) -> bool) -> bool {
        match self {
            Self::Item(item) => item == id,
            Self::Tag(tag) => tags(registry, tag, id),
            Self::Alternatives(items) => items.iter().any(|item| item.matches(registry, id, tags)),
        }
    }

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
struct Recipe {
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

fn empty_nbt(value: Option<&Json>) -> bool {
    value.is_none_or(|value| {
        value.as_object().is_some_and(|obj| obj.is_empty())
            || value.as_str().is_some_and(|s| s.trim() == "{}")
    })
}

fn id(stack: &Tag) -> Option<&str> {
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    Some(id)
}

impl Recipe {
    fn parse(value: &Json) -> Option<Self> {
        if value.get("type")?.as_str()? != TYPE
            || value.get("fabric:load_conditions").is_some()
            || value.get("neoforge:conditions").is_some()
            || value.get("conditions").is_some()
        {
            return None;
        }
        let mut items = Vec::new();
        let mut fluid = None;
        for ingredient in value.get("ingredients")?.as_array()? {
            if ingredient.get("fluid").is_some() || ingredient.get("fluidTag").is_some() {
                if fluid.is_some() || !empty_nbt(ingredient.get("nbt")) {
                    return None;
                }
                let amount = ingredient.get("amount")?.as_u64()?;
                if amount % UNITS_PER_MB != 0
                    || !(1..=crate::printer_config::capacity() as u64)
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
        let [result] = value.get("results")?.as_array()?.as_slice() else {
            return None;
        };
        if !empty_nbt(result.get("nbt")) || result.get("components").is_some() {
            return None;
        }
        let result_id = canonical(result.get("item")?.as_str()?);
        let count = match result.get("count") {
            Some(value) => i32::try_from(value.as_i64()?).ok()?,
            None => 1,
        };
        if !(1..=99).contains(&count) || result_id == "minecraft:air" {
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

pub(super) fn find(
    template: &Tag,
    base: &Tag,
    fluid: Option<&str>,
) -> Option<(i32, Tag, PrintSound)> {
    let resources = RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut recipes = RECIPES.lock().unwrap_or_else(PoisonError::into_inner);
    if recipes.as_ref().is_none_or(|(old, _)| *old != generation) {
        // The native server uses singular recipe directories. Accept the legacy
        // Fabric plural directory too, without loading the same id twice.
        let mut paths = std::collections::BTreeMap::new();
        for directory in ["recipes", "recipe"] {
            for path in resources.list(directory).unwrap_or_default() {
                let Some((namespace, rest)) = path.split_once(':') else {
                    continue;
                };
                let Some(rest) = rest.strip_prefix(&format!("{directory}/")) else {
                    continue;
                };
                paths.insert(format!("{namespace}:{rest}"), path);
            }
        }
        let parsed = paths
            .values()
            .filter_map(|path| {
                let value = serde_json::from_slice(&resources.read(path)?).ok()?;
                Recipe::parse(&value)
            })
            .collect();
        *recipes = Some((generation, parsed));
    }
    let tags = TAGS.get()?;
    let stacks = STACKS.get()?;
    let (_, recipes) = recipes.as_ref()?;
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
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> Json {
        json!({
            "type": TYPE,
            "ingredients": [
                [{"item":"minecraft:paper"}, {"tag":"c:boards"}],
                {"item":"minecraft:stick"},
                {"fluidTag":"c:inks", "amount":2025}
            ],
            "results": [{"item":"minecraft:book", "count":2, "chance":0.25}]
        })
    }

    fn stack(id: &str) -> Tag {
        Tag::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ])
    }

    #[test]
    fn ordered_inputs_fluid_tag_and_raw_units() {
        let recipe = Recipe::parse(&example()).unwrap();
        let tags = |reg: &str, tag: &str, id: &str| {
            matches!(
                (reg, tag, id),
                ("item", "c:boards", "minecraft:oak_planks")
                    | ("fluid", "c:inks", "minecraft:water")
            )
        };
        let stick = stack("minecraft:stick");
        let paper = stack("minecraft:paper");
        assert!(recipe.matches(&stick, &paper, None, &tags));
        assert!(recipe.matches(&stick, &paper, Some("minecraft:water"), &tags));
        assert!(recipe.matches(
            &stick,
            &stack("minecraft:oak_planks"),
            Some("minecraft:water"),
            &tags
        ));
        assert!(!recipe.matches(&paper, &stick, None, &tags));
        assert!(!recipe.matches(&stick, &paper, Some("minecraft:lava"), &tags));
        assert_eq!(recipe.cost, 25);
        assert_eq!(recipe.result["count"], Value::Int(2));
    }

    #[test]
    fn rejects_unrepresentable_amounts_and_legacy_nbt_instead_of_guessing() {
        let mut data = example();
        data["ingredients"][2]["amount"] = json!(82);
        assert!(Recipe::parse(&data).is_none());
        data["ingredients"][2]["amount"] = json!(81);
        data["ingredients"][2]["nbt"] = json!({"Marker":1});
        assert!(Recipe::parse(&data).is_none());
        data["ingredients"][2]["nbt"] = json!({});
        data["results"][0]["nbt"] = json!("{Marker:1b}");
        assert!(Recipe::parse(&data).is_none());
        data["results"][0]["nbt"] = json!({});
        assert!(Recipe::parse(&data).is_some());
    }
}
