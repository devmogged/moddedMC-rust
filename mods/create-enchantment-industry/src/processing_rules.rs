//! Per-enchantment overrides. The legacy maps supply only fields omitted by the new rule.
use crate::{data_maps, effective_enchantments as registry};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

#[derive(Debug, Default, Clone)]
pub struct Rule {
    pub enchanter_extension: Option<i32>,
    pub forger_extension: Option<i32>,
    enchanter_heat: [Option<f32>; 2],
    forger_heat: [Option<f32>; 2],
    enchanter_mode: [Option<f32>; 2],
    forger_mode: [Option<f32>; 3],
}

fn extension(value: &Value) -> Option<i32> {
    value.as_u64()?.try_into().ok()
}

fn multiplier(value: &Value) -> Option<f32> {
    let value = value.as_f64()?;
    (0.0..=f64::from(f32::MAX))
        .contains(&value)
        .then_some(value as f32)
}

fn legacy(value: &Value) -> Option<f32> {
    multiplier(value).filter(|n| *n > 0.)
}

fn field<T>(value: &Value, key: &str, parse: fn(&Value) -> Option<T>) -> Option<Option<T>> {
    match value.get(key) {
        Some(v) => Some(Some(parse(v)?)),
        None => Some(None),
    }
}

impl Rule {
    fn decode(value: &Value) -> Option<Self> {
        value.as_object()?;
        let levels = &value["level_extension"];
        let cost = &value["cost_multiplier"];
        let enchanter = &cost["blaze_enchanter"];
        let forger = &cost["blaze_forger"];
        if [levels, cost, enchanter, forger]
            .iter()
            .any(|v| !v.is_null() && !v.is_object())
        {
            return None;
        }
        let heat = |v| {
            Some([
                field(v, "normal", multiplier)?,
                field(v, "super", multiplier)?,
            ])
        };
        Some(Self {
            enchanter_extension: field(levels, "blaze_enchanter", extension)?,
            forger_extension: field(levels, "blaze_forger", extension)?,
            enchanter_heat: heat(enchanter)?,
            forger_heat: heat(forger)?,
            enchanter_mode: [
                field(enchanter, "direct", multiplier)?,
                field(enchanter, "template", multiplier)?,
            ],
            forger_mode: [
                field(forger, "merge", multiplier)?,
                field(forger, "apply", multiplier)?,
                field(forger, "extract", multiplier)?,
            ],
        })
    }

    pub fn enchanter(&self, base: f32, special: bool, template: bool) -> f32 {
        base * self.enchanter_heat[usize::from(special)].unwrap_or(1.)
            * self.enchanter_mode[usize::from(template)].unwrap_or(1.)
    }

    pub fn forger(&self, base: f32, special: bool, index: usize) -> f32 {
        base * self.forger_heat[usize::from(special)].unwrap_or(1.)
            * self.forger_mode[index].unwrap_or(1.)
    }
}

pub type Rules = HashMap<String, Rule>;

fn load(generation: u64) -> Option<Rules> {
    let entries = registry::entries()?;
    let registered = |id: &str| registry::get(&entries, id).is_some();
    let mut rules = data_maps::load(
        generation,
        "enchantment",
        "enchantment_processing/rules",
        registered,
        Rule::decode,
    )?;
    for (id, n) in data_maps::load(
        generation,
        "enchantment",
        "super_enchanting/custom_level_extension",
        registered,
        extension,
    )? {
        let rule = rules.entry(id).or_default();
        rule.enchanter_extension.get_or_insert(n);
        rule.forger_extension.get_or_insert(n);
    }
    for (id, n) in data_maps::load(
        generation,
        "enchantment",
        "forging/cost_multiplier",
        registered,
        legacy,
    )? {
        let mode = &mut rules.entry(id).or_default().forger_mode;
        mode[0].get_or_insert(n);
        mode[1].get_or_insert(n);
    }
    for (id, n) in data_maps::load(
        generation,
        "enchantment",
        "forging/split_enchantment_cost_multiplier",
        registered,
        legacy,
    )? {
        rules.entry(id).or_default().forger_mode[2].get_or_insert(n);
    }
    Some(rules)
}

static CACHE: Mutex<Option<(u64, Arc<Rules>)>> = Mutex::new(None);

pub fn current() -> Arc<Rules> {
    let Some(generation) = data_maps::generation() else {
        return Arc::default();
    };
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((saved, rules)) = &*cache
        && *saved == generation
    {
        return Arc::clone(rules);
    }
    let loaded = load(generation);
    if data_maps::generation() != Some(generation) {
        return cache
            .as_ref()
            .map(|(_, previous)| Arc::clone(previous))
            .unwrap_or_default();
    }
    let rules = loaded.map(Arc::new).unwrap_or_else(|| {
        moddedmc_api::warn("Cannot load Blaze processing rules, keeping the previous rules");
        cache
            .take()
            .map(|(_, previous)| previous)
            .unwrap_or_default()
    });
    *cache = Some((generation, Arc::clone(&rules)));
    rules
}
