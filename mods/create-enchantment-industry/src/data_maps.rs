//! Ordered Fabric CEI 2.5.4 enchantment data maps. A higher-priority
//! resource replaces individual entries, not the entire lower-priority file.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    resources::{self, Resources},
    tags::{self, Tags},
};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::Value;

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    replace: bool,
    #[serde(default, deserialize_with = "ordered_values")]
    values: Vec<(String, Value)>,
    #[serde(default)]
    remove: Vec<String>,
}

// Gson preserves the input order. A tag and a specific key can overlap,
// so sorting this object would change which rule wins.
fn ordered_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(String, Value)>, D::Error> {
    struct Ordered;
    impl<'de> Visitor<'de> for Ordered {
        type Value = Vec<(String, Value)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a data-map values object")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut entries: Self::Value = Vec::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if let Some((_, previous)) = entries.iter_mut().find(|(id, _)| *id == key) {
                    *previous = value;
                } else {
                    entries.push((key, value));
                }
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(Ordered)
}

const BOOK_COSTS: &str =
    "create_enchantment_industry:data_maps/enchantment/printing/enchanted_book/custom_cost.json";
type BookCosts = HashMap<String, Vec<(i32, i32)>>;
static API: OnceLock<(Resources, Tags)> = OnceLock::new();
static CACHE: Mutex<Option<(u64, Arc<BookCosts>)>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let resources = resources::require()?;
    resources.require_resource_stack()?;
    let _ = API.set((resources, tags::require()?));
    Ok(())
}

fn canonical(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

fn ids(key: &str, tags: &impl Fn(&str) -> Vec<String>) -> Vec<String> {
    match key.strip_prefix('#') {
        Some(tag) => tags(&canonical(tag)),
        None => vec![canonical(key)],
    }
}

fn positive_int(value: &Value) -> Option<i32> {
    i32::try_from(value.as_i64()?).ok().filter(|n| *n > 0)
}

fn book_costs(value: &Value) -> Option<Vec<(i32, i32)>> {
    value
        .as_array()?
        .iter()
        .map(|entry| {
            Some((
                positive_int(&entry["level"])?,
                positive_int(&entry["value"])?,
            ))
        })
        .collect()
}

fn apply<T: Clone>(
    map: &mut HashMap<String, T>,
    file: &File,
    tags: &impl Fn(&str) -> Vec<String>,
    decode: impl Fn(&Value) -> Option<T>,
) -> Option<()> {
    if file.replace {
        map.clear();
    }
    for (key, value) in &file.values {
        // shortcut: conditional foreign mod entries need an authoritative
        // loaded-mod/condition API; never apply an unevaluated condition.
        if [
            "fabric:load_conditions",
            "forge:conditions",
            "neoforge:conditions",
            "conditions",
        ]
        .iter()
        .any(|field| {
            value
                .get(field)
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        }) {
            continue;
        }
        let unwrapped = value
            .get("neoforge:value")
            .or_else(|| value.get("forge:value"))
            .or_else(|| value.get("replace").and_then(|_| value.get("value")))
            .unwrap_or(value);
        let decoded = decode(unwrapped)?;
        for id in ids(key, tags) {
            map.insert(id, decoded.clone());
        }
    }
    for key in &file.remove {
        for id in ids(key, tags) {
            map.remove(&id);
        }
    }
    Some(())
}

pub fn printing_costs() -> Option<Arc<BookCosts>> {
    #[cfg(test)]
    if API.get().is_none() {
        return Some(Arc::new(HashMap::new()));
    }
    let (resources, tags) = *API.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((old, map)) = &*cache
        && *old == generation
    {
        return Some(Arc::clone(map));
    }
    let mut map = HashMap::new();
    for entry in resources
        .read_stack(BOOK_COSTS, generation)
        .unwrap_or_default()
    {
        let result = serde_json::from_slice(&entry.bytes).ok().and_then(|file| {
            apply(
                &mut map,
                &file,
                &|tag| tags.values("enchantment", tag).unwrap_or_default(),
                book_costs,
            )
        });
        if result.is_none() {
            moddedmc_api::warn(&format!(
                "Invalid CEI printer cost map in {}",
                entry.pack_id
            ));
            return None;
        }
    }
    if resources.generation() != generation {
        return None;
    }
    let map = Arc::new(map);
    *cache = Some((generation, Arc::clone(&map)));
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_tag_and_id_overrides_removals_and_replace() {
        let mut map = HashMap::new();
        let tags = |_: &str| vec!["minecraft:efficiency".into(), "minecraft:mending".into()];
        let first: File = serde_json::from_str(r##"{"values":{"efficiency":[{"level":2,"value":30}],"#all":[{"level":2,"value":70}]}}"##).unwrap();
        apply(&mut map, &first, &tags, book_costs).unwrap();
        assert_eq!(map["minecraft:efficiency"], vec![(2, 70)]);
        let second = serde_json::from_str(r#"{"values":{"efficiency":{"neoforge:value":[{"level":2,"value":40},{"level":2,"value":90}]}},"remove":["mending"]}"#).unwrap();
        apply(&mut map, &second, &tags, book_costs).unwrap();
        assert_eq!(map["minecraft:efficiency"], vec![(2, 40), (2, 90)]);
        assert!(!map.contains_key("minecraft:mending"));
        apply(
            &mut map,
            &serde_json::from_str(
                r#"{"replace":true,"values":{"mending":[{"level":1,"value":11}]}}"#,
            )
            .unwrap(),
            &tags,
            book_costs,
        )
        .unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map["minecraft:mending"], vec![(1, 11)]);
    }
}
