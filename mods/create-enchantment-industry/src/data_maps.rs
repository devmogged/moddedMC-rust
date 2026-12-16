//! CEIDataMaps.load and applyResource, in datapack and declaration order.
use moddedmc_api::{
    InterfaceUnavailable,
    resources::{self, Resources},
    tags::{self, Tags},
};
use serde::{Deserialize, Deserializer, de};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

static API: OnceLock<(Resources, Tags)> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let resources = resources::require()?;
    resources.require_packaged_mod_presence()?;
    let _ = API.set((resources, tags::require()?));
    Ok(())
}

pub fn generation() -> Option<u64> {
    Some(API.get()?.0.generation()).filter(|g| *g != 0)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Layer {
    replace: bool,
    #[serde(deserialize_with = "ordered")]
    values: Vec<(String, Value)>,
    remove: Vec<String>,
}

// A direct assignment and a tag can address the same key. Sorting changes the winner.
fn ordered<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, Value)>, D::Error> {
    struct Entries;
    impl<'de> de::Visitor<'de> for Entries {
        type Value = Vec<(String, Value)>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a registry map")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut values = Vec::new();
            while let Some(entry) = map.next_entry()? {
                values.push(entry);
            }
            Ok(values)
        }
    }
    d.deserialize_map(Entries)
}

fn enabled(value: &Value, resources: Resources) -> Option<bool> {
    let loaded = |id: &str| match id {
        "minecraft" => Some(true),
        _ => resources.packaged_mod_present(id),
    };
    let kind = value
        .get("type")
        .or_else(|| value.get("condition"))?
        .as_str()?;
    match kind {
        "forge:mod_loaded" | "neoforge:mod_loaded" => loaded(value.get("modid")?.as_str()?),
        "fabric:all_mods_loaded" | "forge:all_mods_loaded" | "neoforge:all_mods_loaded" => {
            let ids = value
                .get("values")
                .or_else(|| value.get("modids"))
                .or_else(|| value.get("mods"))?;
            for id in ids.as_array()? {
                if !loaded(id.as_str()?)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        "forge:not" | "neoforge:not" => Some(!enabled(
            value.get("value").or_else(|| value.get("condition"))?,
            resources,
        )?),
        _ => None,
    }
}

fn active(value: &Value, resources: Resources) -> Option<bool> {
    let forge = ["forge:conditions", "neoforge:conditions", "conditions"]
        .iter()
        .find_map(|key| value.get(key));
    for conditions in [value.get("fabric:load_conditions"), forge]
        .into_iter()
        .flatten()
    {
        for condition in conditions.as_array()? {
            if !enabled(condition, resources)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

fn payload(value: &Value) -> &Value {
    value
        .get("neoforge:value")
        .or_else(|| value.get("forge:value"))
        .or_else(|| {
            value
                .get("value")
                .filter(|_| value.get("replace").is_some())
        })
        .unwrap_or(value)
}

pub fn load<T: Clone>(
    generation: u64,
    registry: &str,
    path: &str,
    registered: impl Fn(&str) -> bool,
    decode: impl Fn(&Value) -> Option<T>,
) -> Option<HashMap<String, T>> {
    let &(resources, tags) = API.get()?;
    let resource = format!("create_enchantment_industry:data_maps/{registry}/{path}.json");
    let resolve = |key: &str| {
        let id = key.strip_prefix('#').unwrap_or(key);
        let id = if id.contains(':') {
            id.to_owned()
        } else {
            format!("minecraft:{id}")
        };
        if key.starts_with('#') {
            tags.values(registry, &id).unwrap_or_default()
        } else {
            vec![id]
        }
    };
    let mut entries = HashMap::new();
    for file in resources.read_stack(&resource, generation)? {
        let layer: Layer = serde_json::from_slice(&file.bytes).ok()?;
        if layer.replace {
            entries.clear();
        }
        for (key, raw) in layer.values {
            if active(&raw, resources)? {
                let decoded = decode(payload(&raw))?;
                for id in resolve(&key) {
                    if !registered(&id) {
                        return None;
                    }
                    entries.insert(id, decoded.clone());
                }
            }
        }
        for key in layer.remove {
            for id in resolve(&key) {
                entries.remove(&id);
            }
        }
    }
    Some(entries)
}

/// One consistent set of maps per reload, retaining the last valid generation.
pub struct Cache<T>(Mutex<Option<(u64, Arc<T>)>>);

impl<T: Default> Cache<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn current(&self, load: fn(u64) -> Option<T>, message: &str) -> Arc<T> {
        let Some(revision) = generation() else {
            return Arc::default();
        };
        let mut cache = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((saved, rules)) = &*cache
            && *saved == revision
        {
            return Arc::clone(rules);
        }
        let loaded = load(revision);
        if generation() != Some(revision) {
            return cache
                .as_ref()
                .map(|(_, previous)| Arc::clone(previous))
                .unwrap_or_default();
        }
        let rules = loaded.map(Arc::new).unwrap_or_else(|| {
            moddedmc_api::warn(message);
            cache
                .take()
                .map(|(_, previous)| previous)
                .unwrap_or_default()
        });
        *cache = Some((revision, Arc::clone(&rules)));
        rules
    }
}
