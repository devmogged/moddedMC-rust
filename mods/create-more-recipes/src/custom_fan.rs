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

use super::{processing_ingredient::ItemInput, processing_output::ProcessingOutput};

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

// Validate the authored identifier before a failed item-to-block lookup can
// erase it from an otherwise valid catalyst union.
fn catalyst_id(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    if namespace.is_empty()
        || path.is_empty()
        || !namespace
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
        || !path
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-/".contains(&c))
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

// An unfamiliar predicate is not an item wildcard. A custom catalyst wins
// over Create's built-in fan type, so reject the complete recipe before
// advertising its catalyst, even for an unsupported alternative.
fn item_ingredient(
    value: &Json,
    tags: &impl Fn(&str, &str) -> Option<Vec<String>>,
    out: &mut HashSet<String>,
) -> Option<()> {
    match value {
        Json::String(id) if !id.is_empty() => {
            if let Some(tag) = id.strip_prefix('#') {
                out.extend(tags("item", &catalyst_id(tag)?).unwrap_or_default());
            } else {
                out.insert(catalyst_id(id)?);
            }
        }
        Json::Array(values) if !values.is_empty() => {
            for value in values {
                item_ingredient(value, tags, out)?;
            }
        }
        Json::Object(value) if value.len() == 1 => {
            if let Some(id) = value.get("item").and_then(Json::as_str) {
                out.insert(catalyst_id(id)?);
            } else {
                let tag = catalyst_id(value.get("tag")?.as_str()?)?;
                out.extend(tags("item", &tag).unwrap_or_default());
            }
        }
        _ => return None,
    }
    Some(())
}

fn block_catalysts(
    value: &Json,
    tags: &impl Fn(&str, &str) -> Option<Vec<String>>,
    block_item: &impl Fn(&str) -> Option<String>,
) -> Option<HashSet<String>> {
    let mut items = HashSet::new();
    item_ingredient(value, tags, &mut items)?;
    Some(items.iter().filter_map(|id| block_item(id)).collect())
}

struct Recipe {
    inputs: ItemInput,
    blocks: HashSet<String>,
    fluids: HashSet<String>,
    results: Vec<u8>,
}

impl Recipe {
    fn parse(
        raw: &Json,
        tags: &impl Fn(&str, &str) -> Option<Vec<String>>,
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
                        tags("fluid", ingredient.get("tag")?.as_str()?).unwrap_or_default()
                    };
                    fluids.extend(ids.iter().map(|id| still_fluid(id)));
                }
                _ if input.is_none() => {
                    input = Some(ItemInput::parse(
                        ingredient,
                        &|tag| tags("item", tag),
                        stacks,
                    )?);
                }
                _ if !have_block => {
                    have_block = true;
                    blocks.extend(block_catalysts(ingredient, tags, block_item)?);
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
                recipe.matches_catalyst(block, fluid) && recipe.inputs.matches(input, stack, stacks)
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
                &|registry, tag| tags.values(registry, tag),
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
    fn malformed_catalyst_ids_refuse_the_complete_union_before_block_lookup() {
        let tags = |_: &str, _: &str| None;
        for invalid in [
            json!(""),
            json!("#"),
            json!("Upper"),
            json!("namespace:"),
            json!(":path"),
            json!("demo:a:b"),
            json!({"item":""}),
            json!({"item":"#demo:valid"}),
            json!({"item":"two words"}),
            json!({"tag":""}),
            json!({"tag":"#demo:valid"}),
            json!({"tag":"demo:Bad"}),
            json!([{"item":"stone"}, {"tag":"demo:"}]),
        ] {
            let union = json!(["stone", invalid]);
            assert!(
                block_catalysts(&union, &tags, &|_| panic!("malformed union reached lookup"))
                    .is_none(),
                "{union}"
            );
        }
    }

    #[test]
    fn valid_catalyst_union_keeps_aliases_tags_and_nonblock_filtering() {
        let tags = |registry: &str, tag: &str| {
            assert_eq!(registry, "item");
            match tag {
                "minecraft:sands" => Some(vec!["minecraft:sand".into()]),
                "demo.test:blocks/a-b" => Some(vec!["demo.test:path/a-b".into()]),
                "demo:absent" => None,
                _ => panic!("unexpected tag {tag}"),
            }
        };
        let block_item = |id: &str| match id {
            "minecraft:paper" => None,
            "minecraft:stone" | "minecraft:sand" | "demo.test:path/a-b" => Some(id.to_owned()),
            _ => panic!("unexpected item {id}"),
        };
        let union = json!(["stone", {"item":"minecraft:stone"}, "#sands",
            [{"tag":"demo.test:blocks/a-b"}, {"tag":"demo:absent"}, "paper"]]);
        assert_eq!(
            block_catalysts(&union, &tags, &block_item),
            Some(HashSet::from([
                "minecraft:stone".to_owned(),
                "minecraft:sand".to_owned(),
                "demo.test:path/a-b".to_owned()
            ]))
        );
    }

    #[test]
    fn unfamiliar_item_predicates_never_fall_back_to_an_id() {
        let tags = |_: &str, _: &str| Some(vec!["minecraft:sand".into()]);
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
}
