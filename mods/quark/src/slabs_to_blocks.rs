use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value as Nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{self, Crafting, Finished, NativeRecipe, RecipeKind},
    resources::{self, Resources},
};
use serde_json::Value;

const SERIALIZER: &str = "quark:slab_to_block";

struct Config {
    enabled: bool,
    banned_slabs: HashSet<String>,
}

impl Config {
    fn load() -> Self {
        let path = moddedmc_api::data_dir().join("slabs-to-blocks.json");
        let value = match fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(value) if value.is_object() => value,
                _ => {
                    moddedmc_api::error(
                        "quark: invalid slabs-to-blocks.json; using release defaults",
                    );
                    Value::Null
                }
            },
            Err(err) if err.kind() == ErrorKind::NotFound => Value::Null,
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read slabs-to-blocks.json: {err}; using release defaults"
                ));
                Value::Null
            }
        };
        Self {
            enabled: value
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            banned_slabs: value
                .get("bannedSlabs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        }
    }
}

struct Api {
    crafting: Crafting,
    resources: Resources,
    config: Config,
}

type Conversions = HashMap<String, String>;

static API: OnceLock<Api> = OnceLock::new();
static CONVERSIONS: Mutex<Option<(u64, Conversions)>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let crafting = crafting::require()?;
    crafting.require_fallback_serializer()?;
    let _ = API.set(Api {
        crafting,
        resources: resources::require()?,
        config: Config::load(),
    });
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    API.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .crafting
        .register_fallback_serializers(
            registry,
            &[
                (SERIALIZER, None),
                (crate::mixed_exclusion::SERIALIZER, None),
            ],
            assemble,
        )
}

fn conversions(api: &Api, generation: u64) -> Option<Conversions> {
    let content = crate::CONTENT.get().copied()?;
    let mut conversions = HashMap::new();
    for entry in api.crafting.recipe_catalog_with_outputs()? {
        let recipe = entry.recipe;
        if recipe.kind != RecipeKind::Crafting || recipe.shape != Some((3, 1)) {
            continue;
        }
        let (Some(slab), [Some(first), Some(second), Some(third)]) =
            (entry.output, recipe.ingredients.as_slice())
        else {
            continue;
        };
        let Some(base) = first.first() else {
            continue;
        };
        if base != "minecraft:air"
            && second.first() == Some(base)
            && third.first() == Some(base)
            && !api.config.banned_slabs.contains(&slab)
            && content
                .state(&format!("{slab}[type=double,waterlogged=false]"))
                .and_then(|state| content.describe_state(state))
                .is_some_and(|state| state.contains("type=double"))
        {
            conversions.insert(slab, base.clone());
        }
    }
    (api.resources.generation() == generation).then_some(conversions)
}

fn item_id(stack: &[u8]) -> Option<String> {
    let mut fields: HashMap<String, Nbt> = fastnbt::from_bytes(stack).ok()?;
    match fields.remove("id")? {
        Nbt::String(id) => Some(id),
        _ => None,
    }
}

fn assemble(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    if recipe.serializer == crate::mixed_exclusion::SERIALIZER {
        return crate::mixed_exclusion::assemble(recipe);
    }
    let api = API.get()?;
    if !api.config.enabled || recipe.serializer != SERIALIZER {
        return None;
    }
    let mut filled = recipe.grid.iter().filter(|stack| !stack.is_empty());
    let (Some(first), Some(second), None) = (filled.next(), filled.next(), filled.next()) else {
        return None;
    };
    let first = item_id(first)?;
    if first != item_id(second)? {
        return None;
    }
    let generation = api.resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cached = CONVERSIONS.lock().ok()?;
    if cached
        .as_ref()
        .is_none_or(|(previous, _)| *previous != generation)
    {
        *cached = Some((generation, conversions(api, generation)?));
    }
    let base = cached.as_ref()?.1.get(&first)?;
    let result = fastnbt::to_bytes(&HashMap::from([
        ("id", Nbt::String(base.clone())),
        ("count", Nbt::Int(1)),
    ]))
    .ok()?;
    Some(Finished {
        result,
        remainders: Vec::new(),
    })
}
