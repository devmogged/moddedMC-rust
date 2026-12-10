//! Effective Blaze Enchanter candidate and curse pools. The SDK tag
//! membership API returns sorted sets, so preserve the shipped tag order
//! for known entries and append other members deterministically.
use crate::{
    effective_enchantments as registry,
    enchanting::{self, Candidate},
};
use moddedmc_api::{
    InterfaceUnavailable,
    enchantments::Entry,
    resources::{self, Resources},
    tags::{self, Tags},
};
use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError},
};

const TAG_PREFIX: &str = "create_enchantment_industry:blaze_enchanter/";
const NORMAL_JSON: &str = include_str!(
    "../resources/data/create_enchantment_industry/tags/enchantment/blaze_enchanter/enchanting.json"
);
const SUPER_JSON: &str = include_str!(
    "../resources/data/create_enchantment_industry/tags/enchantment/blaze_enchanter/super_enchanting_exclusive.json"
);
const CURSE_JSON: &str = include_str!(
    "../resources/data/create_enchantment_industry/tags/enchantment/blaze_enchanter/penalty_curses.json"
);

fn shipped_order(json: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(json).expect("bundled CEI tag");
    value["values"]
        .as_array()
        .expect("bundled tag values")
        .iter()
        .map(|value| {
            value
                .as_str()
                .or_else(|| value["id"].as_str())
                .expect("bundled tag id")
                .to_owned()
        })
        .collect()
}

static SHIPPED: LazyLock<[Vec<String>; 3]> = LazyLock::new(|| {
    let normal = shipped_order(NORMAL_JSON);
    let mut special = normal.clone();
    special.extend(shipped_order(SUPER_JSON));
    [normal, special, shipped_order(CURSE_JSON)]
});

fn ordered(members: Option<Vec<String>>, shipped: &[String]) -> Option<Vec<String>> {
    let mut members: HashSet<_> = members?.into_iter().collect();
    let mut result: Vec<_> = shipped
        .iter()
        .filter(|id| members.remove(*id))
        .cloned()
        .collect();
    let mut remaining: Vec<_> = members.into_iter().collect();
    remaining.sort_unstable();
    result.extend(remaining);
    Some(result)
}

struct Policies {
    normal: Option<Vec<String>>,
    special: Option<Vec<String>>,
    special_deny: HashSet<String>,
    curses: Option<Vec<String>>,
    curse_deny: HashSet<String>,
}

static API: OnceLock<(Tags, Resources)> = OnceLock::new();
static CACHE: Mutex<Option<(u64, Arc<Policies>)>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = API.set((tags::require()?, resources::require()?));
    Ok(())
}

fn policies(generation: u64) -> Option<Arc<Policies>> {
    let (tags, resources) = *API.get()?;
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((cached_generation, policies)) = &*cache
        && *cached_generation == generation
    {
        return Some(Arc::clone(policies));
    }
    let values = |name: &str| tags.values("enchantment", &format!("{TAG_PREFIX}{name}"));
    let policies = Arc::new(Policies {
        normal: ordered(values("enchanting"), &SHIPPED[0]),
        special: ordered(values("super_enchanting"), &SHIPPED[1]),
        special_deny: values("enchanting_exclusive")
            .unwrap_or_default()
            .into_iter()
            .collect(),
        curses: ordered(values("penalty_curses"), &SHIPPED[2]),
        curse_deny: values("penalty_curses_deny")
            .unwrap_or_default()
            .into_iter()
            .collect(),
    });
    if resources.generation() != generation {
        return None;
    }
    *cache = Some((generation, Arc::clone(&policies)));
    Some(policies)
}

pub struct Pool {
    entries: Arc<[Entry]>,
    policies: Arc<Policies>,
    enchantability: i32,
}

pub fn for_item(item: &str, enchantability: i32) -> Option<Pool> {
    #[cfg(test)]
    if API.get().is_none() {
        return Some(Pool {
            entries: registry::for_item(item)?,
            policies: Arc::new(Policies {
                normal: Some(SHIPPED[0].clone()),
                special: Some(SHIPPED[1].clone()),
                special_deny: HashSet::new(),
                curses: Some(SHIPPED[2].clone()),
                curse_deny: HashSet::new(),
            }),
            enchantability,
        });
    }
    let resources = API.get()?.1;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let pool = Pool {
        entries: registry::for_item(item)?,
        policies: policies(generation)?,
        enchantability,
    };
    (resources.generation() == generation).then_some(pool)
}

fn members<'a>(entries: &'a [Entry], members: Option<&[String]>) -> Vec<&'a Entry> {
    match members {
        Some(ids) => ids
            .iter()
            .filter_map(|id| registry::get(entries, id))
            .collect(),
        None => Vec::new(),
    }
}

fn candidate(entry: &Entry, level: i32) -> Candidate<'_> {
    Candidate {
        id: &entry.id,
        level,
        weight: entry.metadata.weight,
        anvil_cost: entry.metadata.anvil_cost,
    }
}

impl Pool {
    pub fn available(&self, level: i32, special: bool) -> (i32, Vec<Candidate<'_>>) {
        let adjusted = enchanting::adjusted_level(level, self.enchantability);
        let settings = crate::processing_config::settings();
        let tag = if special {
            &self.policies.special
        } else {
            &self.policies.normal
        };
        let candidates = members(&self.entries, tag.as_deref())
            .into_iter()
            .filter(|entry| {
                entry.primary() && (!special || !self.policies.special_deny.contains(&entry.id))
            })
            .filter_map(|entry| {
                let meta = entry.metadata;
                let extension = if special {
                    settings
                        .extension(&entry.id, false)
                        .min(255 - meta.max_level)
                } else {
                    0
                };
                let level = enchanting::available_level(
                    adjusted,
                    meta.min_level,
                    meta.max_level,
                    extension,
                    |level| {
                        let offset = level - 1;
                        (
                            meta.min_cost_base
                                .wrapping_add(meta.min_cost_per_level.wrapping_mul(offset)),
                            meta.max_cost_base
                                .wrapping_add(meta.max_cost_per_level.wrapping_mul(offset)),
                        )
                    },
                )?;
                Some(candidate(entry, level))
            })
            .collect();
        (adjusted, candidates)
    }

    pub fn penalty_curses(&self) -> Vec<Candidate<'_>> {
        let maximum = crate::processing_config::settings().curse_max;
        members(&self.entries, self.policies.curses.as_deref())
            .into_iter()
            .filter(|entry| {
                entry.curse() && entry.supported() && !self.policies.curse_deny.contains(&entry.id)
            })
            .filter_map(|entry| {
                let level = entry.metadata.max_level.min(maximum);
                (level >= entry.metadata.min_level).then(|| candidate(entry, level))
            })
            .collect()
    }

    pub fn compatible(&self, first: &str, second: &str) -> bool {
        let Some(first) = registry::get(&self.entries, first) else {
            return false;
        };
        let Some(second) = registry::get(&self.entries, second) else {
            return false;
        };
        first.id != second.id
            && !first.exclusive.contains(&second.id)
            && !second.exclusive.contains(&first.id)
    }
}
