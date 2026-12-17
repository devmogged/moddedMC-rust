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

use super::processing_output::ProcessingOutput;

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

// An unfamiliar predicate is not an item wildcard. A custom catalyst wins
// over Create's built-in fan type, so reject the complete recipe before
// advertising its catalyst, even for an unsupported alternative.
fn item_ingredient(
    value: &Json,
    tags: &impl Fn(&str, &str) -> Vec<String>,
    out: &mut HashSet<String>,
) -> Option<()> {
    match value {
        Json::String(id) if !id.is_empty() => {
            if let Some(tag) = id.strip_prefix('#') {
                out.extend(tags("item", &canonical(tag)));
            } else {
                out.insert(canonical(id));
            }
        }
        Json::Array(values) if !values.is_empty() => {
            for value in values {
                item_ingredient(value, tags, out)?;
            }
        }
        Json::Object(value) if value.len() == 1 => {
            if let Some(id) = value.get("item").and_then(Json::as_str) {
                out.insert(canonical(id));
            } else {
                out.extend(tags("item", &canonical(value.get("tag")?.as_str()?)));
            }
        }
        _ => return None,
    }
    Some(())
}

enum Predicate {
    Item,
    Strict(Vec<u8>),
    Selected(Vec<(String, Vec<u8>)>),
}

impl Predicate {
    fn matches(&self, actual: &[u8], stacks: ItemStacks) -> bool {
        match self {
            Self::Item => true,
            Self::Strict(template) => {
                stacks.matches_components(actual, template, true, true) == Some(true)
            }
            Self::Selected(components) => components
                .iter()
                .all(|(key, value)| stacks.component(actual, key).as_ref() == Some(value)),
        }
    }
}

fn component_items(
    raw: &Json,
    tags: &impl Fn(&str, &str) -> Vec<String>,
) -> Option<HashSet<String>> {
    let mut ids = HashSet::new();
    match raw {
        Json::String(_) => item_ingredient(raw, tags, &mut ids)?,
        Json::Array(values) => {
            for value in values {
                let id = value.as_str()?;
                if id.is_empty() || id.starts_with('#') {
                    return None;
                }
                ids.insert(canonical(id));
            }
        }
        _ => return None,
    }
    (!ids.is_empty()).then_some(ids)
}

fn parse_input(
    raw: &Json,
    tags: &impl Fn(&str, &str) -> Vec<String>,
    stacks: ItemStacks,
) -> Option<HashMap<String, Predicate>> {
    if raw.get("type").is_none() {
        let mut ids = HashSet::new();
        item_ingredient(raw, tags, &mut ids)?;
        ids.retain(|id| stacks.registry_id(id).is_some());
        return (!ids.is_empty())
            .then(|| ids.into_iter().map(|id| (id, Predicate::Item)).collect());
    }
    // NeoForge DataComponentIngredient: partial means equality of each
    // named component, not a subset match inside a custom-data compound.
    if raw.get("type")?.as_str()? != "neoforge:components"
        || raw
            .as_object()?
            .keys()
            .any(|key| !matches!(key.as_str(), "type" | "items" | "components" | "strict"))
    {
        return None;
    }
    let ids = component_items(raw.get("items")?, tags)?;
    let components = raw.get("components")?.as_object()?;
    let strict = raw.get("strict").map_or(Some(false), Json::as_bool)?;
    let mut inputs = HashMap::new();
    for id in ids {
        let output =
            ProcessingOutput::parse(&serde_json::json!({"id":id,"components":components}))?;
        let template = output.encode(stacks)?;
        let mut selected = Vec::new();
        for (key, expected) in components {
            let actual = stacks.component(&template, key)?;
            let saved: HashMap<String, Value> = fastnbt::from_bytes(&actual).ok()?;
            // A malformed patch must not silently turn into a default.
            if saved.get("value")? != &crate::processing_output::json_to_nbt(expected)? {
                return None;
            }
            selected.push((key.clone(), actual));
        }
        inputs.insert(
            id,
            if strict {
                Predicate::Strict(template)
            } else {
                Predicate::Selected(selected)
            },
        );
    }
    Some(inputs)
}

struct Recipe {
    inputs: HashMap<String, Predicate>,
    blocks: HashSet<String>,
    fluids: HashSet<String>,
    results: Vec<u8>,
}

impl Recipe {
    fn parse(
        raw: &Json,
        tags: &impl Fn(&str, &str) -> Vec<String>,
        block_item: &impl Fn(&str) -> Option<String>,
        stacks: ItemStacks,
    ) -> Option<Self> {
        if raw.get("type")?.as_str()? != "cmr:custom_fan" {
            return None;
        }
        let mut input = None;
        let mut blocks = HashSet::new();
        let mut fluids = HashSet::new();
        let mut have_block = false;
        let mut have_fluid = false;
        for ingredient in raw.get("ingredients")?.as_array()? {
            match ingredient.get("type").and_then(Json::as_str) {
                Some("neoforge:single" | "neoforge:tag") => {
                    if have_fluid
                        || ingredient.as_object()?.len() != 3
                        || ingredient.get("amount")?.as_u64()? == 0
                    {
                        return None;
                    }
                    have_fluid = true;
                    let ids = if ingredient.get("type")?.as_str()? == "neoforge:single" {
                        vec![canonical(ingredient.get("fluid")?.as_str()?)]
                    } else {
                        tags("fluid", ingredient.get("tag")?.as_str()?)
                    };
                    fluids.extend(ids.iter().map(|id| still_fluid(id)));
                }
                _ if input.is_none() => input = Some(parse_input(ingredient, tags, stacks)?),
                _ if !have_block => {
                    have_block = true;
                    let mut items = HashSet::new();
                    item_ingredient(ingredient, tags, &mut items)?;
                    blocks.extend(items.iter().filter_map(|id| block_item(id)));
                }
                _ => return None,
            }
        }
        if blocks.is_empty() && fluids.is_empty() {
            return None;
        }
        let results = raw.get("results")?.as_array()?;
        if !(1..=12).contains(&results.len()) {
            return None;
        }
        let outputs = results
            .iter()
            .map(ProcessingOutput::parse)
            .collect::<Option<Vec<_>>>()?;
        for output in &outputs {
            output.encode(stacks)?;
        }
        Some(Self {
            inputs: input?,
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

    fn recipe(&self, block: &str, fluid: &str, input: &str, stack: &[u8]) -> Option<&[u8]> {
        let stacks = *STACKS.get()?;
        self.recipes
            .iter()
            .find(|recipe| {
                recipe.matches_catalyst(block, fluid)
                    && recipe
                        .inputs
                        .get(input)
                        .is_some_and(|rule| rule.matches(stack, stacks))
            })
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
                *STACKS.get()?,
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
        let raw = unsafe { stack.bytes() };
        let Ok(Value::Compound(input)) = fastnbt::from_bytes::<Value>(raw) else {
            return false;
        };
        let Some(Value::String(input)) = input.get("id") else {
            return false;
        };
        with_book(|book| {
            // SAFETY: Create keeps both string views live through this callback.
            let Some(results) =
                book.recipe(unsafe { block.str() }, unsafe { fluid.str() }, input, raw)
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
    fn unfamiliar_item_predicates_never_fall_back_to_an_id() {
        let tags = |_: &str, _: &str| vec!["minecraft:sand".into()];
        for invalid in [
            json!({"item":"sand","type":"example:requires_mark"}),
            json!({"item":"sand","components":{"minecraft:custom_data":{}}}),
            json!({"item":"sand","tag":"c:sands"}),
            json!(["sand",{"type":"example:unhandled","tag":"c:sands"}]),
            json!([]),
        ] {
            assert!(
                item_ingredient(&invalid, &tags, &mut HashSet::new()).is_none(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn component_holder_sets_resolve_ids_or_a_tag_but_not_mixed_forms() {
        let tags = |kind: &str, tag: &str| {
            assert_eq!((kind, tag), ("item", "example:stones"));
            vec!["minecraft:stone".into(), "minecraft:tuff".into()]
        };
        let expected = HashSet::from(["minecraft:stone".into(), "minecraft:tuff".into()]);
        for source in [json!(["stone", "minecraft:tuff"]), json!("#example:stones")] {
            assert_eq!(component_items(&source, &tags).as_ref(), Some(&expected));
        }
        for invalid in [
            json!([]),
            json!({"item":"stone"}),
            json!(["stone", "#example:stones"]),
        ] {
            assert!(component_items(&invalid, &tags).is_none());
        }
    }
}
