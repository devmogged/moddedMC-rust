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

impl Entry {
    fn pool(self, resolve: impl FnOnce(&str, &str, f64) -> f64) -> Option<LootPool> {
        let chance = self.config.as_ref().map_or(self.chance, |(dragon, key)| {
            resolve(dragon, key, self.chance).clamp(0.0, 1.0)
        });
        // FabricLootTableModifier omits disabled pools entirely.
        (chance > 0.0).then_some(LootPool {
            item: self.item,
            count: self.count,
            chance,
        })
    }
}

static CACHE: Mutex<(u64, BTreeMap<String, Vec<Entry>>)> = Mutex::new((0, BTreeMap::new()));
const DEFAULTS: &str = "saintsdragons:dragon_chest_loot/defaults.json";

fn female_death_table(kind: &str, female: bool) -> Option<&'static str> {
    if !female {
        return None;
    }
    Some(match kind {
        "saintsdragons:atroxiia" => "saintsdragons:gameplay/dragon_drops/atroxiia_female_death",
        "saintsdragons:cindervane" => "saintsdragons:gameplay/dragon_drops/cindervane_female_death",
        "saintsdragons:ignivorus" => "saintsdragons:gameplay/dragon_drops/ignivorus_female_death",
        "saintsdragons:raevyx" => "saintsdragons:gameplay/dragon_drops/raevyx_female_death",
        "saintsdragons:stegonaut" => "saintsdragons:gameplay/dragon_drops/stegonaut_female_death",
        "saintsdragons:varasuchus" => "saintsdragons:gameplay/dragon_drops/varasuchus_female_death",
        "saintsdragons:volitans" => "saintsdragons:gameplay/dragon_drops/volitans_female_death",
        _ => return None,
    })
}

pub(crate) fn select_death_loot(mob: moddedmc_api::entities::Entity<'_>) {
    if let Some(kind) = crate::MOBS.get().and_then(|mobs| mobs.kind(mob))
        && let Some(table) = female_death_table(kind, crate::appearance::Appearance::is_female(mob))
        && let Ok(loot) = moddedmc_api::mobs::require_loot()
    {
        loot.append_death(mob, table);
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

/// Read integer fields as raw JSON numbers before any floating-point conversion.
pub(crate) fn parse_datapack(bytes: &[u8]) -> Option<Value> {
    fn parse(raw: &serde_json::value::RawValue, integer_field: bool, depth: u8) -> Option<Value> {
        use serde_json::value::RawValue;
        if depth >= 128 {
            return None;
        }
        let text = raw.get();
        match text.as_bytes().first()? {
            b'{' => {
                let fields: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
                fields
                    .into_iter()
                    .map(|(key, raw)| {
                        let integer_field = matches!(
                            key.as_str(),
                            "count" | "min" | "max" | "max_uses" | "rolls" | "weight" | "level"
                        );
                        Some((key, parse(raw, integer_field, depth + 1)?))
                    })
                    .collect::<Option<serde_json::Map<_, _>>>()
                    .map(Value::Object)
            }
            b'[' => {
                let values: Vec<&RawValue> = serde_json::from_str(text).ok()?;
                values
                    .into_iter()
                    .map(|raw| parse(raw, false, depth + 1))
                    .collect::<Option<Vec<_>>>()
                    .map(Value::Array)
            }
            b'-' | b'0'..=b'9' if integer_field => decimal_int_value(text).map(Value::from),
            _ => serde_json::from_str(text).ok(),
        }
    }
    parse(serde_json::from_slice(bytes).ok()?, false, 0)
}

// Gson's LazilyParsedNumber falls back to BigDecimal.intValue. Keep the
// decimal digits until after truncation and retain only the low 32 bits.
fn decimal_int_value(number: &str) -> Option<i32> {
    let (negative, digits) = number
        .strip_prefix('-')
        .map_or((false, number), |digits| (true, digits));
    let (digits, exponent) = match digits.split_once(['e', 'E']) {
        Some((digits, exponent)) => (digits, exponent.parse::<i32>().ok()?),
        None => (digits, 0),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let scale = i32::try_from(fraction.len()).ok()?.checked_sub(exponent)?;
    let keep = (i64::try_from(whole.len()).ok()? + i64::from(exponent)).max(0);
    let value = whole
        .bytes()
        .chain(fraction.bytes())
        .take(usize::try_from(keep).ok()?)
        .fold(0u32, |value, digit| {
            value.wrapping_mul(10).wrapping_add(u32::from(digit - b'0'))
        });
    let value = value.wrapping_mul(10u32.wrapping_pow(scale.min(0).unsigned_abs()));
    Some(if negative {
        value.wrapping_neg()
    } else {
        value
    } as i32)
}

#[test]
fn gson_integer_conversion_preserves_decimal_and_exponent_precision() {
    let parse = |text: &str| {
        let doc = format!(r#"{{"pools":[{{"entries":[{{"weight":{text},"chance":0.12}}]}}]}}"#);
        let parsed = parse_datapack(doc.as_bytes())?;
        let entry = &parsed["pools"][0]["entries"][0];
        assert_eq!(entry["chance"].as_f64(), Some(0.12));
        integer(&entry["weight"])
    };
    assert_eq!(parse("9007199254740993.9"), Some(1));
    assert_eq!(parse("-9007199254740993.9"), Some(-1));
    assert_eq!(parse("4.294967297e9"), Some(1));
    assert_eq!(parse("429496729.7e1"), Some(1));
    assert_eq!(parse("2.9e-1"), Some(0));
    assert_eq!(parse("1e100000"), Some(0));
    assert_eq!(parse("1e2147483648"), None);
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
                        .and_then(|bytes| parse_datapack(&bytes))?;
                    Some((id, root))
                })
                .collect();
            *cache = (generation, merge(sources, known_item));
        }
        cache.1.get(table).cloned().unwrap_or_default()
    };
    entries
        .into_iter()
        .filter_map(|entry| entry.pool(crate::dragon_config::extra))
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
                    assert_eq!(female_death_table(kind, true), Some(concat!("saintsdragons:gameplay/dragon_drops/", $species, "_female_death")));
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
    fn zero_chance_entries_do_not_add_a_pool() {
        let mut value = serde_json::json!({
            "loot_table": "minecraft:test", "item": "minecraft:coal", "chance": 0.0
        });
        assert!(entry(&value).unwrap().pool(|_, _, _| 1.0).is_none());
        value["dragon_id"] = serde_json::json!("saintsdragons:volitans");
        value["config_key"] = serde_json::json!("egg_chance");
        let configured = entry(&value).unwrap();
        assert!(configured.clone().pool(|_, _, _| -0.25).is_none());
        let pool = configured
            .pool(|dragon, key, fallback| {
                assert_eq!(
                    (dragon, key, fallback),
                    ("saintsdragons:volitans", "egg_chance", 0.0)
                );
                0.25
            })
            .unwrap();
        assert_eq!(
            (pool.item.as_str(), pool.count, pool.chance),
            ("minecraft:coal", 1, 0.25)
        );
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
