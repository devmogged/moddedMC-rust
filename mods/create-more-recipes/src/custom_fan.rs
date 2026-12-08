//! CMR 1.2.1-fix1 CustomFanRecipe and CustomizableFanType.
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, abi,
    container_loot::{self, ContainerLoot},
    fluid_world::{self, FluidRegistration},
    resources::{self, Resources},
    services::create_fan,
    stacks::{self, ItemStacks},
};
use serde_json::Value as Json;

static RESOURCES: OnceLock<Resources> = OnceLock::new();
static BLOCK_ITEMS: OnceLock<ContainerLoot> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static FLUIDS: OnceLock<FluidRegistration> = OnceLock::new();
static BOOK: Mutex<Option<(u64, Book)>> = Mutex::new(None);

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let Ok(service) = create_fan::require() else {
        moddedmc_api::warn("CMR custom fan processing requires Create's fan processing service");
        return Ok(());
    };
    let _ = RESOURCES.set(resources::require()?);
    let _ = BLOCK_ITEMS.set(container_loot::require()?);
    let _ = STACKS.set(stacks::require()?);
    if let Ok(fluids) = fluid_world::require_registration() {
        let _ = FLUIDS.set(fluids);
    }
    crate::CONTENT
        .get()
        .ok_or(InterfaceUnavailable {
            name: "moddedmc:content",
            version: 1,
        })?
        .require_extension(moddedmc_api::content::WorldExtension::DescribeState)?;
    // SAFETY: both callback functions live for the duration of the loaded mod.
    if !unsafe {
        (service.declare)(
            abi::Str::from("cmr:custom"),
            2000,
            create_fan::DOUBLE_TICK | create_fan::RETRY_TRANSPORT,
            valid,
            recipe,
        )
    } {
        return Err(InterfaceUnavailable {
            name: create_fan::NAME,
            version: create_fan::VERSION,
        });
    }
    Ok(())
}

fn canonical(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

fn still_fluid(id: &str) -> String {
    let id = canonical(id);
    match id.as_str() {
        "minecraft:flowing_water" => "minecraft:water".into(),
        "minecraft:flowing_lava" => "minecraft:lava".into(),
        _ => FLUIDS
            .get()
            .and_then(|fluids| fluids.by_fluid(&id))
            .map_or(id, |fluid| fluid.source),
    }
}

fn item_ingredient(
    value: &Json,
    tags: &impl Fn(&str, &str) -> Vec<String>,
    out: &mut HashSet<String>,
) {
    match value {
        Json::String(id) => {
            if let Some(tag) = id.strip_prefix('#') {
                out.extend(tags("item", tag));
            } else {
                out.insert(canonical(id));
            }
        }
        Json::Array(values) => {
            for value in values {
                item_ingredient(value, tags, out);
            }
        }
        Json::Object(value) => {
            if let Some(id) = value.get("item").and_then(Json::as_str) {
                out.insert(canonical(id));
            } else if let Some(tag) = value.get("tag").and_then(Json::as_str) {
                out.extend(tags("item", tag));
            }
        }
        _ => {}
    }
}

struct Recipe {
    inputs: HashSet<String>,
    blocks: HashSet<String>,
    fluids: HashSet<String>,
    results: Vec<u8>,
}

impl Recipe {
    fn parse(
        raw: &Json,
        tags: &impl Fn(&str, &str) -> Vec<String>,
        block_item: &impl Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        if raw.get("type")?.as_str()? != "cmr:custom_fan" {
            return None;
        }
        let mut item_inputs = Vec::new();
        let mut fluids = HashSet::new();
        let mut fluid_count = 0;
        for ingredient in raw.get("ingredients")?.as_array()? {
            match ingredient.get("type").and_then(Json::as_str) {
                Some("neoforge:single" | "neoforge:tag") => {
                    fluid_count += 1;
                    if fluid_count > 1 || ingredient.get("amount")?.as_u64()? == 0 {
                        return None;
                    }
                    let ids = if ingredient.get("type")?.as_str()? == "neoforge:single" {
                        vec![canonical(ingredient.get("fluid")?.as_str()?)]
                    } else {
                        tags("fluid", ingredient.get("tag")?.as_str()?)
                    };
                    fluids.extend(ids.iter().map(|id| still_fluid(id)));
                }
                _ => {
                    let mut items = HashSet::new();
                    item_ingredient(ingredient, tags, &mut items);
                    if items.is_empty() {
                        return None;
                    }
                    item_inputs.push(items);
                }
            }
        }
        if !(1..=2).contains(&item_inputs.len()) {
            return None;
        }
        let blocks: HashSet<_> = item_inputs
            .get(1)
            .into_iter()
            .flatten()
            .filter_map(|id| block_item(id))
            .collect();
        if blocks.is_empty() && fluids.is_empty() {
            return None;
        }
        let results = raw.get("results")?.as_array()?;
        if !(1..=12).contains(&results.len()) {
            return None;
        }
        let mut outputs = Vec::with_capacity(results.len());
        for result in results {
            let mut output = result.as_object()?.clone();
            if output.get("id").and_then(Json::as_str).is_none() {
                // ProcessingOutput accepts a wrapped stack as well as a flat item.
                let item = output.remove("item")?;
                let id = item
                    .as_str()
                    .or_else(|| item.get("id").and_then(Json::as_str))?;
                output.insert("id".into(), Json::String(id.to_owned()));
                for field in ["components", "count"] {
                    if let Some(value) = item.get(field) {
                        output.entry(field).or_insert_with(|| value.clone());
                    }
                }
            }
            let count = output.get("count").map_or(Some(1), Json::as_u64)?;
            let chance = result.get("chance").map_or(Some(1.0), Json::as_f64)?;
            if !(1..=99).contains(&count)
                || !(0.0..=1.0).contains(&chance)
                || result.get("amount").is_some()
                || output
                    .get("components")
                    .is_some_and(|value| !value.is_object())
            {
                return None;
            }
            outputs.push(Json::Object(output));
        }
        Some(Self {
            inputs: item_inputs.remove(0),
            blocks,
            fluids,
            results: serde_json::to_vec(&outputs).ok()?,
        })
    }

    fn matches_catalyst(&self, block: &str, fluid: &str) -> bool {
        self.blocks.contains(block) || (!fluid.is_empty() && self.fluids.contains(fluid))
    }
}

#[derive(Default)]
struct Book {
    recipes: Vec<Recipe>,
    blocks: HashSet<String>,
    fluids: HashSet<String>,
}

impl Book {
    fn insert(&mut self, recipe: Recipe) {
        self.blocks.extend(recipe.blocks.iter().cloned());
        self.fluids.extend(recipe.fluids.iter().cloned());
        self.recipes.push(recipe);
    }

    fn valid(&self, block: &str, fluid: &str) -> bool {
        self.blocks.contains(block) || (!fluid.is_empty() && self.fluids.contains(fluid))
    }

    fn recipe(&self, block: &str, fluid: &str, input: &str) -> Option<&[u8]> {
        self.recipes
            .iter()
            .find(|recipe| recipe.matches_catalyst(block, fluid) && recipe.inputs.contains(input))
            .map(|recipe| recipe.results.as_slice())
    }
}

fn block_item(id: &str) -> Option<String> {
    let content = crate::CONTENT.get()?;
    let state = BLOCK_ITEMS.get()?.item_block_state(id).or_else(|| {
        // Host item->block lookup covers vanilla. A modded BlockItem with
        // the same registry identifier can also resolve through content.
        if id.starts_with("minecraft:") {
            return None;
        }
        let stack = Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.to_owned())),
            ("count".into(), Value::Int(1)),
        ]));
        let bytes = fastnbt::to_bytes(&stack).ok()?;
        STACKS.get()?.info(&bytes)?.block.then_some(())?;
        content.state(id)
    })?;
    Some(content.describe_state(state)?.split('[').next()?.to_owned())
}

fn with_book<R>(f: impl FnOnce(&Book) -> R) -> Option<R> {
    let resources = *RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cached = BOOK.lock().unwrap_or_else(PoisonError::into_inner);
    if cached.as_ref().is_none_or(|(old, _)| *old != generation) {
        let mut book = Book::default();
        let tags = crate::TAGS.get()?;
        for path in resources.list("recipe")? {
            let Some(bytes) = resources.read(&path) else {
                continue;
            };
            let Ok(raw) = serde_json::from_slice::<Json>(&bytes) else {
                continue;
            };
            if let Some(recipe) = Recipe::parse(
                &raw,
                &|registry, tag| tags.values(registry, tag).unwrap_or_default(),
                &block_item,
            ) {
                book.insert(recipe);
            }
        }
        *cached = Some((generation, book));
    }
    cached.as_ref().map(|(_, book)| f(book))
}

unsafe extern "C" fn valid(block: abi::Str, fluid: abi::Str) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: Create lends the strings for the duration of the query.
        with_book(|book| book.valid(unsafe { block.str() }, unsafe { fluid.str() }))
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn recipe(
    block: abi::Str,
    fluid: abi::Str,
    stack: abi::Str,
    sink: abi::Sink,
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: Create lends the saved stack and strings for this query.
        let Ok(Value::Compound(input)) = fastnbt::from_bytes::<Value>(unsafe { stack.bytes() })
        else {
            return false;
        };
        let Some(Value::String(input)) = input.get("id") else {
            return false;
        };
        with_book(|book| {
            let Some(results) = book.recipe(unsafe { block.str() }, unsafe { fluid.str() }, input)
            else {
                return false;
            };
            // SAFETY: the sink copies the results during this call.
            unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(results)) };
            true
        })
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_recipes_select_first_matching_input_and_catalyst() {
        let tags = |registry: &str, tag: &str| match (registry, tag) {
            ("item", "test:inputs") => vec!["minecraft:sand".into()],
            ("item", "test:catalysts") => vec!["minecraft:glass".into(), "minecraft:stick".into()],
            ("fluid", "test:liquid") => vec!["minecraft:flowing_water".into()],
            _ => vec![],
        };
        let blocks = |id: &str| (id != "minecraft:stick").then(|| id.to_owned());
        let raw = json!({
            "type": "cmr:custom_fan",
            "ingredients": [{"tag":"test:inputs"},{"tag":"test:catalysts"},{"type":"neoforge:tag","tag":"test:liquid","amount":1}],
            "results":[{"id":"minecraft:diamond","count":2},{"id":"minecraft:emerald","chance":0.25}]
        });
        let mut book = Book::default();
        book.insert(Recipe::parse(&raw, &tags, &blocks).unwrap());
        assert!(book.valid("minecraft:glass", ""));
        assert!(book.valid("minecraft:water", "minecraft:water"));
        assert!(!book.valid("minecraft:stick", ""));
        assert!(!book.valid("minecraft:oak_fence", ""));
        assert!(
            book.recipe("minecraft:glass", "", "minecraft:gravel")
                .is_none()
        );
        let first = book
            .recipe("minecraft:water", "minecraft:water", "minecraft:sand")
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Json>(first).unwrap(),
            raw["results"]
        );
        let mut second = raw.clone();
        second["results"] = json!([{"id":"minecraft:gold_ingot"}]);
        book.insert(Recipe::parse(&second, &tags, &blocks).unwrap());
        assert_eq!(
            serde_json::from_slice::<Json>(
                book.recipe("minecraft:glass", "", "minecraft:sand")
                    .unwrap()
            )
            .unwrap(),
            raw["results"]
        );
    }

    #[test]
    fn legacy_item_stack_output_keeps_the_outer_count_and_chance() {
        let raw = json!({
            "type": "cmr:custom_fan",
            "ingredients": ["minecraft:sand", "minecraft:glass"],
            "results": [{"item": {"id": "minecraft:diamond"}, "count": 3, "chance": 0.25}]
        });
        let recipe = Recipe::parse(&raw, &|_, _| vec![], &|id| Some(id.to_owned())).unwrap();
        let outputs: Json = serde_json::from_slice(&recipe.results).unwrap();
        assert_eq!(
            outputs,
            json!([{"id": "minecraft:diamond", "count": 3, "chance": 0.25}])
        );
    }

    #[test]
    fn malformed_or_nonblock_catalyst_is_not_a_processing_type() {
        let tags = |_: &str, _: &str| vec![];
        let block = |_: &str| None;
        let raw = json!({"type":"cmr:custom_fan","ingredients":[{"item":"minecraft:sand"},{"item":"minecraft:stick"}],"results":[{"id":"minecraft:diamond"}]});
        assert!(Recipe::parse(&raw, &tags, &block).is_none());
        let mut bad = raw.clone();
        bad["ingredients"] = json!([{"item":"minecraft:sand"},{"type":"neoforge:single","fluid":"minecraft:water","amount":0}]);
        assert!(Recipe::parse(&bad, &tags, &block).is_none());
    }
}
