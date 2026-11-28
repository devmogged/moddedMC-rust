//! DragonChestLootReloadListener: merge data sources and append independent pools.
use moddedmc_api::container_loot::LootPool;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

#[derive(Clone)]
struct Entry {
    table: String,
    item: String,
    count: u32,
    chance: f64,
    config: Option<(String, String)>,
}
static CACHE: Mutex<(u64, BTreeMap<String, Vec<Entry>>)> = Mutex::new((0, BTreeMap::new()));
const DEFAULTS: &str = "saintsdragons:dragon_chest_loot/defaults.json";

fn id(value: &Value) -> Option<String> {
    let value = value.as_str()?;
    let (namespace, path) = value.split_once(':').unwrap_or(("minecraft", value));
    (!namespace.is_empty() && !path.is_empty()).then(|| format!("{namespace}:{path}"))
}

fn entry(value: &Value) -> Option<Entry> {
    let table = id(value.get("loot_table")?)?;
    let item = id(value.get("item")?)?;
    let count = match value.get("count") {
        Some(value) => value.as_i64()?.clamp(1, 4096) as u32,
        None => 1,
    };
    let chance = match value.get("chance") {
        Some(value) => value.as_f64()?.clamp(0.0, 1.0),
        None => 1.0,
    };
    let config = value.get("dragon_id").and_then(id).zip(
        value
            .get("config_key")
            .and_then(Value::as_str)
            .map(str::to_owned),
    );
    Some(Entry {
        table,
        item,
        count,
        chance,
        config,
    })
}

fn merge(sources: Vec<(String, Value)>) -> BTreeMap<String, Vec<Entry>> {
    let replace = sources.iter().any(|(_, root)| {
        root.get("replace")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    let mut result = BTreeMap::<String, Vec<Entry>>::new();
    for (name, root) in sources {
        if replace && name == DEFAULTS {
            continue;
        }
        let Some(entries) = root
            .get("entries")
            .and_then(Value::as_array)
            .and_then(|entries| entries.iter().map(entry).collect::<Option<Vec<_>>>())
        else {
            continue;
        };
        for entry in entries {
            result.entry(entry.table.clone()).or_default().push(entry);
        }
    }
    result
}

pub fn pools(table: &str) -> Vec<LootPool> {
    let Some(resources) = crate::RESOURCES.get() else {
        return Vec::new();
    };
    let generation = resources.generation();
    if generation == 0 {
        return Vec::new();
    }
    let entries = {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.0 != generation {
            let Some(mut ids) = resources.list("dragon_chest_loot") else {
                return Vec::new();
            };
            ids.sort_unstable();
            let sources = ids
                .into_iter()
                .filter(|id| id.ends_with(".json"))
                .filter_map(|id| {
                    let root = resources
                        .read(&id)
                        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())?;
                    Some((id, root))
                })
                .collect();
            *cache = (generation, merge(sources));
        }
        cache.1.get(table).cloned().unwrap_or_default()
    };
    entries
        .into_iter()
        .map(|entry| {
            let chance = entry.config.as_ref().map_or(entry.chance, |(dragon, key)| {
                crate::dragon_config::extra(dragon, key, entry.chance).clamp(0.0, 1.0)
            });
            LootPool {
                item: entry.item,
                count: entry.count,
                chance,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_only_suppresses_default_file() {
        let source = |name: &str, item: &str, replace: bool| {
            (
                name.to_owned(),
                serde_json::json!({
                    "replace": replace, "entries": [{"loot_table":"minecraft:test", "item":item}]
                }),
            )
        };
        let pools = merge(vec![
            source(DEFAULTS, "minecraft:cod", false),
            source(
                "other:dragon_chest_loot/extra.json",
                "minecraft:salmon",
                true,
            ),
            source(
                "saintsdragons:dragon_chest_loot/seal.json",
                "minecraft:stone",
                false,
            ),
        ]);
        assert_eq!(
            pools["minecraft:test"]
                .iter()
                .map(|entry| entry.item.as_str())
                .collect::<Vec<_>>(),
            ["minecraft:salmon", "minecraft:stone"]
        );
    }
}
