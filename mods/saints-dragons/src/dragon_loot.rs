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
        "saintsdragons:sylvestria" => "saintsdragons:gameplay/dragon_drops/sylvestria_female_death",
        "saintsdragons:hakuguma" => "saintsdragons:gameplay/dragon_drops/hakuguma_female_death",
        "saintsdragons:volitans" => "saintsdragons:gameplay/dragon_drops/volitans_female_death",
        _ => return None,
    })
}

fn release_death_rules(mob: moddedmc_api::entities::Entity<'_>) -> bool {
    let Some(kind) = crate::MOBS.get().and_then(|mobs| mobs.kind(mob)) else {
        return false;
    };
    let Ok(loot) = moddedmc_api::mobs::require_loot() else {
        return false;
    };

    if (crate::combat::is_dragon(kind)
        || matches!(kind, "saintsdragons:sylvestria" | "saintsdragons:hakuguma"))
        && crate::eggs::is_juvenile(mob)
    {
        loot.suppress(mob);
        return true;
    }
    false
}

pub(crate) fn select_death_loot(mob: moddedmc_api::entities::Entity<'_>) {
    if release_death_rules(mob) {
        return;
    }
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
