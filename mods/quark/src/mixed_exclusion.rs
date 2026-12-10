//! MixedExclusionRecipe (Quark 4.1-489): eight items in a ring, all in one tag.
//! The host fallback registration ensures any ordinary matching recipe wins.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value as Nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{Finished, NativeRecipe},
    resources::{self, Resources},
    tags::{self, Tags},
};
use serde_json::Value;

pub(crate) const SERIALIZER: &str = "quark:mixed_exclusion";

struct Definition {
    tag: String,
    output: Vec<u8>,
}

struct Api {
    resources: Resources,
    tags: Tags,
}

type Definitions = HashMap<String, Option<Definition>>;
static API: OnceLock<Api> = OnceLock::new();
static DEFINITIONS: Mutex<(u64, Option<Definitions>)> = Mutex::new((0, None));

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = API.set(Api {
        resources: resources::require()?,
        tags: tags::require()?,
    });
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
    // The release's mixed_furnace definition intentionally uses variant_chests.
    let variants = crate::module_enabled("variant-chests.json");
    for (path, enabled) in [
        ("chests/mixed_chest", variants),
        ("chests/mixed_chest_wood", variants),
        ("chests/mixed_chest_wood_but_without_exclusions", !variants),
        ("furnaces/mixed_furnace", variants),
    ] {
        if !enabled {
            api.resources.disable_pack_resource(
                registry,
                &format!("quark:recipe/building/crafting/{path}.json"),
            )?;
        }
    }
    // UtilityRecipesModule's logsToChests gate is applied by utility_items.
    Ok(())
}

fn definition(raw: &[u8]) -> Option<Definition> {
    let json: Value = serde_json::from_slice(raw).ok()?;
    if json.get("type")?.as_str()? != SERIALIZER {
        return None;
    }
    let tag = json.get("tag")?.as_str()?.to_owned();
    let output = json.get("output")?.as_object()?;
    let id = output.get("id")?.as_str()?.to_owned();
    let count = match output.get("count") {
        Some(value) => i32::try_from(value.as_u64()?).ok()?,
        None => 1,
    };
    // All four shipped definitions use plain item stacks. Reject an unsupported
    // component-bearing custom definition rather than returning a different stack.
    if count <= 0 || output.contains_key("components") {
        return None;
    }
    let output = fastnbt::to_bytes(&HashMap::from([
        ("id", Nbt::String(id)),
        ("count", Nbt::Int(count)),
    ]))
    .ok()?;
    Some(Definition { tag, output })
}

fn ring_matches(recipe: &NativeRecipe<'_>, mut in_tag: impl FnMut(&[u8]) -> bool) -> bool {
    recipe.width == 3
        && recipe.height == 3
        && recipe.grid.len() == 9
        && recipe.grid[4].is_empty()
        && recipe
            .grid
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != 4)
            .all(|(_, stack)| !stack.is_empty() && in_tag(stack))
}

pub(crate) fn assemble(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    // Reject most grids before consulting resources or taking the cache lock.
    if recipe.serializer != SERIALIZER || !ring_matches(recipe, |_| true) {
        return None;
    }
    let api = API.get()?;
    let generation = api.resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cached = DEFINITIONS.lock().ok()?;
    if cached.0 != generation {
        *cached = (generation, Some(HashMap::new()));
    }
    let definitions = cached.1.as_mut()?;
    let entry = definitions
        .entry(recipe.recipe.to_owned())
        .or_insert_with(|| {
            let (namespace, path) = recipe.recipe.split_once(':')?;
            definition(
                &api.resources
                    .read(&format!("{namespace}:recipe/{path}.json"))?,
            )
        });
    let entry = entry.as_ref()?;
    // The Java release tests the tag on each item. It returns the result of
    // the competing-recipe check on the last cell, even for uniform rings.
    let matched = ring_matches(recipe, |stack| {
        let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Nbt>>(stack) else {
            return false;
        };
        matches!(fields.get("id"), Some(Nbt::String(id)) if api.tags.contains("item", &entry.tag, id))
    });
    (matched && api.resources.generation() == generation).then(|| Finished {
        result: entry.output.clone(),
        remainders: Vec::new(),
    })
}
