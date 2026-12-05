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
static PROCESSING: Mutex<Option<(u64, Arc<ProcessingRules>)>> = Mutex::new(None);

#[derive(Clone, Default)]
pub(crate) struct ProcessingRules {
    rules: HashMap<String, Rule>,
    extension: HashMap<String, i32>,
    forging: HashMap<String, f32>,
    splitting: HashMap<String, f32>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Rule {
    level_extension: LevelExtension,
    cost_multiplier: CostMultiplier,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct LevelExtension {
    blaze_enchanter: Option<i32>,
    blaze_forger: Option<i32>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct CostMultiplier {
    blaze_enchanter: EnchanterCost,
    blaze_forger: ForgerCost,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct EnchanterCost {
    normal: Option<f32>,
    #[serde(rename = "super")]
    special: Option<f32>,
    direct: Option<f32>,
    template: Option<f32>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct ForgerCost {
    normal: Option<f32>,
    #[serde(rename = "super")]
    special: Option<f32>,
    merge: Option<f32>,
    apply: Option<f32>,
    extract: Option<f32>,
}

fn processing_rule(value: &Value) -> Option<Rule> {
    let rule: Rule = serde_json::from_value(value.clone()).ok()?;
    let e = &rule.level_extension;
    if [e.blaze_enchanter, e.blaze_forger]
        .into_iter()
        .flatten()
        .any(|n| n < 0)
    {
        return None;
    }
    let e = &rule.cost_multiplier.blaze_enchanter;
    let f = &rule.cost_multiplier.blaze_forger;
    if [
        e.normal, e.special, e.direct, e.template, f.normal, f.special, f.merge, f.apply, f.extract,
    ]
    .into_iter()
    .flatten()
    .any(|n| !n.is_finite() || n < 0.)
    {
        return None;
    }
    Some(rule)
}

impl ProcessingRules {
    pub fn extension(&self, id: &str, forger: bool, default: i32) -> i32 {
        let id = canonical(id);
        self.rules
            .get(&id)
            .and_then(|r| {
                if forger {
                    r.level_extension.blaze_forger
                } else {
                    r.level_extension.blaze_enchanter
                }
            })
            .or_else(|| self.extension.get(&id).copied())
            .unwrap_or(default)
    }

    pub fn enchanter_multiplier(&self, id: &str, special: bool, template: bool, base: f32) -> f32 {
        let Some(r) = self.rules.get(id) else {
            return base;
        };
        let m = &r.cost_multiplier.blaze_enchanter;
        base * (if special { m.special } else { m.normal }).unwrap_or(1.)
            * (if template { m.template } else { m.direct }).unwrap_or(1.)
    }

    pub fn forger_multiplier(
        &self,
        id: &str,
        special: bool,
        mode: crate::blaze_forger::Mode,
        base: f32,
    ) -> f32 {
        use crate::blaze_forger::Mode;
        let mut multiplier = base;
        if let Some(r) = self.rules.get(id) {
            let m = &r.cost_multiplier.blaze_forger;
            multiplier *= (if special { m.special } else { m.normal }).unwrap_or(1.);
            if let Some(operation) = match mode {
                Mode::Merge => m.merge,
                Mode::Apply => m.apply,
                Mode::Extract => m.extract,
            } {
                return multiplier * operation;
            }
        }
        let legacy = if mode == Mode::Extract {
            &self.splitting
        } else {
            &self.forging
        };
        multiplier * legacy.get(id).copied().unwrap_or(1.)
    }
}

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

fn read_map<T: Clone>(
    resources: Resources,
    tags: Tags,
    generation: u64,
    id: &str,
    decode: impl Fn(&Value) -> Option<T> + Copy,
) -> Option<HashMap<String, T>> {
    let mut map = HashMap::new();
    for entry in resources.read_stack(id, generation).unwrap_or_default() {
        let result = serde_json::from_slice(&entry.bytes).ok().and_then(|file| {
            apply(
                &mut map,
                &file,
                &|tag| tags.values("enchantment", tag).unwrap_or_default(),
                decode,
            )
        });
        if result.is_none() {
            moddedmc_api::warn(&format!("Invalid CEI data map {id} in {}", entry.pack_id));
            return None;
        }
    }
    Some(map)
}

pub fn processing_rules() -> Option<Arc<ProcessingRules>> {
    #[cfg(test)]
    if API.get().is_none() {
        let mut rules = ProcessingRules::default();
        let file: File = serde_json::from_str(include_str!("../resources/data/create_enchantment_industry/data_maps/enchantment/enchantment_processing/rules.json")).ok()?;
        apply(&mut rules.rules, &file, &|_| Vec::new(), processing_rule)?;
        return Some(Arc::new(rules));
    }
    let (resources, tags) = *API.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = PROCESSING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((old, rules)) = &*cache
        && *old == generation
    {
        return Some(Arc::clone(rules));
    }
    let positive_float = |value: &Value| {
        let n = value.as_f64()? as f32;
        (n.is_finite() && n > 0.).then_some(n)
    };
    let rules = ProcessingRules {
        rules: read_map(
            resources,
            tags,
            generation,
            "create_enchantment_industry:data_maps/enchantment/enchantment_processing/rules.json",
            processing_rule,
        )?,
        extension: read_map(
            resources,
            tags,
            generation,
            "create_enchantment_industry:data_maps/enchantment/super_enchanting/custom_level_extension.json",
            |v| i32::try_from(v.as_i64()?).ok().filter(|n| *n >= 0),
        )?,
        forging: read_map(
            resources,
            tags,
            generation,
            "create_enchantment_industry:data_maps/enchantment/forging/cost_multiplier.json",
            positive_float,
        )?,
        splitting: read_map(
            resources,
            tags,
            generation,
            "create_enchantment_industry:data_maps/enchantment/forging/split_enchantment_cost_multiplier.json",
            positive_float,
        )?,
    };
    if resources.generation() != generation {
        return None;
    }
    let rules = Arc::new(rules);
    *cache = Some((generation, Arc::clone(&rules)));
    Some(rules)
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
    let map = read_map(resources, tags, generation, BOOK_COSTS, book_costs)?;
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
    fn processing_rules_precede_legacy_fields_independently() {
        use crate::blaze_forger::Mode;
        let mut rules = ProcessingRules::default();
        let id = "minecraft:efficiency";
        rules.extension.insert(id.into(), 3);
        rules.forging.insert(id.into(), 2.);
        rules.splitting.insert(id.into(), 4.);
        rules.rules.insert(
            id.into(),
            processing_rule(&serde_json::json!({
                "level_extension":{"blaze_enchanter":0},
                "cost_multiplier":{
                    "blaze_enchanter":{"super":2.0,"template":0.5},
                    "blaze_forger":{"super":3.0,"apply":0.5}
                }
            }))
            .unwrap(),
        );
        assert_eq!(rules.extension(id, false, 1), 0);
        assert_eq!(rules.extension(id, true, 1), 3);
        assert_eq!(rules.enchanter_multiplier(id, true, true, 2.), 2.);
        assert_eq!(rules.enchanter_multiplier(id, false, true, 2.), 1.);
        assert_eq!(rules.forger_multiplier(id, true, Mode::Apply, 2.), 3.);
        assert_eq!(rules.forger_multiplier(id, true, Mode::Merge, 2.), 12.);
        assert_eq!(rules.forger_multiplier(id, false, Mode::Extract, 2.), 8.);
        assert!(
            processing_rule(&serde_json::json!({"level_extension":{"blaze_forger":-1}})).is_none()
        );
        assert!(
            processing_rule(
                &serde_json::json!({"cost_multiplier":{"blaze_enchanter":{"normal":-1}}})
            )
            .is_none()
        );
    }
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
