//! Species death loot and DragonChestLootReloadListener data merging.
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

fn female_death_table(kind: &str, female: bool) -> Option<&'static str> {
    if !female {
        return None;
    }
    Some(match kind {
        "saintsdragons:atroxiia" => "saintsdragons:entities/atroxiia_female",
        "saintsdragons:cindervane" => "saintsdragons:entities/cindervane_female",
        "saintsdragons:ignivorus" => "saintsdragons:entities/ignivorus_female",
        "saintsdragons:raevyx" => "saintsdragons:entities/raevyx_female",
        "saintsdragons:stegonaut" => "saintsdragons:entities/stegonaut_female",
        "saintsdragons:varasuchus" => "saintsdragons:entities/varasuchus_female",
        "saintsdragons:volitans" => "saintsdragons:entities/volitans_female",
        _ => return None,
    })
}

pub(crate) fn select_death_loot(mob: moddedmc_api::entities::Entity<'_>) {
    if let Some(kind) = crate::MOBS.get().and_then(|mobs| mobs.kind(mob))
        && let Some(table) = female_death_table(kind, crate::appearance::Appearance::is_female(mob))
        && let Ok(loot) = moddedmc_api::mobs::require_loot()
    {
        loot.select_default(mob, table);
    }
}

pub(crate) fn id(value: &Value) -> Option<String> {
    let value = value.as_str()?;
    let (namespace, path) = value.split_once(':').unwrap_or(("minecraft", value));
    let namespace = if namespace.is_empty() {
        "minecraft"
    } else {
        namespace
    };
    let valid =
        |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.');
    (!path.is_empty()
        && namespace.bytes().all(valid)
        && path.bytes().all(|c| valid(c) || c == b'/'))
    .then(|| format!("{namespace}:{path}"))
}

pub(crate) fn known_item(item: &str) -> bool {
    let Some(stacks) = crate::STACKS.get() else {
        return false;
    };
    let stack = fastnbt::Value::Compound(
        [
            ("id".to_owned(), fastnbt::Value::String(item.to_owned())),
            ("count".to_owned(), fastnbt::Value::Int(1)),
        ]
        .into(),
    );
    fastnbt::to_bytes(&stack)
        .ok()
        .is_some_and(|bytes| stacks.info(&bytes).is_some())
}

/// GsonHelper's numeric getters accept JSON numbers, including fractional integers.
pub(crate) fn integer(value: &Value) -> Option<i32> {
    if let Some(value) = value.as_i64() {
        return Some(value as i32);
    }
    if let Some(value) = value.as_u64() {
        return Some(value as i32);
    }
    Some(value.as_f64()?.trunc().rem_euclid(4_294_967_296.0) as u32 as i32)
}

fn entry(value: &Value) -> Option<Entry> {
    let table = id(value.get("loot_table")?)?;
    let item = id(value.get("item")?)?;
    let count = match value.get("count") {
        Some(value) => integer(value)?.max(1) as u32,
        None => 1,
    };
    let chance = match value.get("chance") {
        Some(value) => value.as_f64()?.clamp(0.0, 1.0),
        None => 1.0,
    };
    let dragon = match value.get("dragon_id") {
        Some(value) => Some(id(value)?),
        None => None,
    };
    let key = match value.get("config_key") {
        Some(value) => Some(value.as_str()?.to_owned()),
        None => None,
    };
    let config = dragon.zip(key);
    Some(Entry {
        table,
        item,
        count,
        chance,
        config,
    })
}

fn merge(
    mut sources: Vec<(String, Value)>,
    item_exists: impl Fn(&str) -> bool,
) -> BTreeMap<String, Vec<Entry>> {
    // Java sorts reload IDs after removing the .json extension.
    sources.sort_by(|(a, _), (b, _)| {
        a.strip_suffix(".json")
            .unwrap_or(a)
            .cmp(b.strip_suffix(".json").unwrap_or(b))
    });
    let replace = sources.iter().any(|(_, root)| {
        root.get("replace")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                root.get("replace")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            })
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
            #[cfg(not(test))]
            moddedmc_api::warn(&format!("Saint's Dragons: invalid chest loot file {name}"));
            continue;
        };
        if entries.iter().any(|entry| !item_exists(&entry.item)) {
            #[cfg(not(test))]
            moddedmc_api::warn(&format!(
                "Saint's Dragons: unknown item in chest loot file {name}"
            ));
            continue;
        }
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
            let Some(ids) = resources.list("dragon_chest_loot") else {
                return Vec::new();
            };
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
            *cache = (generation, merge(sources, known_item));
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
    fn female_death_tables_reference_released_datapack_paths() {
        macro_rules! verify {
            ($($species:literal),+ $(,)?) => {
                $(
                    let kind = concat!("saintsdragons:", $species);
                    assert_eq!(female_death_table(kind, false), None);
                    assert_eq!(female_death_table(kind, true), Some(concat!("saintsdragons:entities/", $species, "_female")));
                    let wrapper: Value = serde_json::from_str(include_str!(concat!(
                        "../resources/data/saintsdragons/loot_table/entities/", $species, "_female.json"
                    ))).unwrap();
                    assert_eq!(wrapper["pools"][0]["entries"][0]["value"], concat!("saintsdragons:entities/", $species));
                    assert_eq!(wrapper["pools"][1]["entries"][0]["value"], concat!("saintsdragons:gameplay/dragon_drops/", $species, "_female_death"));
                    let source: Value = serde_json::from_str(include_str!(concat!(
                        "../resources/data/saintsdragons/loot_table/gameplay/dragon_drops/", $species, "_female_death.json"
                    ))).unwrap();
                    assert_eq!(source["pools"][0]["entries"][0]["name"], concat!("saintsdragons:", $species, "_egg"));
                    assert_eq!(source["pools"][0]["conditions"][0]["chance"], 0.12);
                )+
            };
        }
        verify!(
            "atroxiia",
            "cindervane",
            "ignivorus",
            "raevyx",
            "stegonaut",
            "varasuchus",
            "volitans"
        );
        assert_eq!(female_death_table("saintsdragons:nulljaw", true), None);
        assert_eq!(female_death_table("minecraft:cow", true), None);
    }
    #[test]
    fn count_uses_java_integer_conversion() {
        let mut value = serde_json::json!({
            "loot_table": "minecraft:test", "item": "minecraft:coal",
            "count": 4.9, "chance": 0.5
        });
        assert_eq!(entry(&value).unwrap().count, 4);
        value["count"] = serde_json::json!(4_294_967_298_u64);
        assert_eq!(entry(&value).unwrap().count, 2);
        value["count"] = serde_json::json!("4");
        assert!(entry(&value).is_none());
    }
    #[test]
    fn chest_loot_sources_follow_reload_id_order() {
        let source = |name: &str, item: &str| {
            (
                format!("saintsdragons:dragon_chest_loot/{name}.json"),
                serde_json::json!({"entries":[{"loot_table":"minecraft:test", "item":item}]}),
            )
        };
        let pools = merge(
            vec![
                source("bonus-extra", "minecraft:salmon"),
                source("bonus", "minecraft:cod"),
            ],
            |_| true,
        );
        assert_eq!(
            pools["minecraft:test"]
                .iter()
                .map(|entry| entry.item.as_str())
                .collect::<Vec<_>>(),
            ["minecraft:cod", "minecraft:salmon"]
        );
    }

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
        let pools = merge(
            vec![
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
            ],
            |_| true,
        );
        assert_eq!(
            pools["minecraft:test"]
                .iter()
                .map(|entry| entry.item.as_str())
                .collect::<Vec<_>>(),
            ["minecraft:salmon", "minecraft:stone"]
        );
    }

    #[test]
    fn invalid_item_or_identifier_rejects_whole_source() {
        let source = |name: &str, item: &str| {
            (
                name.to_owned(),
                serde_json::json!({"entries":[
                    {"loot_table":"minecraft:test", "item":"minecraft:cod"},
                    {"loot_table":"minecraft:test", "item":item}
                ]}),
            )
        };
        let pools = merge(
            vec![
                source("bad_id", "minecraft:BAD"),
                source("unknown", "minecraft:missing"),
                source("valid", "minecraft:salmon"),
            ],
            |item| item != "minecraft:missing",
        );
        assert_eq!(pools["minecraft:test"].len(), 2);
    }

    #[test]
    fn crucible_drops_itself_subject_to_explosion_survival() {
        let table: Value = serde_json::from_str(include_str!(
            "../resources/data/saintsdragons/loot_table/blocks/draconic_crucible.json"
        ))
        .unwrap();
        let pool = &table["pools"][0];
        assert_eq!(table["type"], "minecraft:block");
        assert_eq!(pool["rolls"], 1);
        assert_eq!(
            pool["entries"][0]["name"],
            "saintsdragons:draconic_crucible"
        );
        assert_eq!(
            pool["conditions"][0]["condition"],
            "minecraft:survives_explosion"
        );
    }
}
