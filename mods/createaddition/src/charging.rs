//! Tesla's released standalone charging recipes, indexed by merged datapack ingredient.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, resources,
    services::create_transport::{Offer, Proposal},
    stacks, tags,
};
use serde_json::Value as Json;
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

type Tag = HashMap<String, Value>;

#[derive(Clone, Debug)]
pub struct Recipe {
    pub id: String,
    pub energy: i32,
    pub rate: i32,
    pub outputs: Vec<(Vec<u8>, f64)>,
}

impl Recipe {
    pub fn debit(&self, paid: i32, available: i32) -> i32 {
        self.energy
            .saturating_sub(paid)
            .min(self.rate)
            .min(2000)
            .min(available)
            .max(0)
    }

    pub fn roll(&self, mut random: impl FnMut() -> f64) -> Vec<Vec<u8>> {
        self.outputs
            .iter()
            .filter(|(_, chance)| *chance >= 1.0 || random() < *chance)
            .map(|(stack, _)| stack.clone())
            .collect()
    }
}

#[derive(Default)]
pub struct Book {
    by_item: HashMap<String, Recipe>,
}

fn ingredients(raw: &Json, tags: &mut impl FnMut(&str) -> Vec<String>) -> Option<Vec<String>> {
    if let Some(list) = raw.as_array() {
        let mut result = Vec::new();
        for entry in list {
            result.extend(ingredients(entry, tags)?);
        }
        return Some(result);
    }
    if let Some(item) = raw.get("item").and_then(Json::as_str) {
        return Some(vec![item.to_owned()]);
    }
    raw.get("tag").and_then(Json::as_str).map(tags)
}

fn output(raw: &Json) -> Option<(Vec<u8>, f64)> {
    let id = raw.get("id")?.as_str()?;
    let count = match raw.get("count") {
        Some(v) => i32::try_from(v.as_i64()?).ok()?,
        None => 1,
    };
    let chance = match raw.get("chance") {
        Some(v) => v.as_f64()?,
        None => 1.0,
    };
    if !(1..=64).contains(&count)
        || !(0.0..=1.0).contains(&chance)
        || raw
            .as_object()?
            .keys()
            .any(|k| !matches!(k.as_str(), "id" | "count" | "chance" | "components"))
    {
        return None;
    }
    let mut stack = Tag::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ]);
    if let Some(components) = raw.get("components") {
        let mut result = Tag::new();
        // The released channeling recipe uses the 1.21.1 levels wrapper.
        // Minecraft 26.3 stores enchantments as a flat map.
        for (key, value) in components.as_object()? {
            if !matches!(
                key.as_str(),
                "minecraft:stored_enchantments" | "minecraft:enchantments"
            ) {
                return None;
            }
            let levels = value.get("levels").unwrap_or(value).as_object()?;
            let mut out = Tag::new();
            for (id, level) in levels {
                let level = i32::try_from(level.as_i64()?).ok()?;
                if !(1..=255).contains(&level) {
                    return None;
                }
                out.insert(id.clone(), Value::Int(level));
            }
            result.insert(key.clone(), Value::Compound(out));
        }
        stack.insert("components".into(), Value::Compound(result));
    }
    Some((fastnbt::to_bytes(&stack).ok()?, chance))
}

impl Book {
    fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        valid: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Json = serde_json::from_slice(bytes).ok()?;
        if raw["type"] != "createaddition:charging" {
            return None;
        }
        let energy = i32::try_from(raw.get("energy")?.as_i64()?).ok()?;
        let rate = i32::try_from(raw.get("max_charge_rate")?.as_i64()?).ok()?;
        let inputs = raw.get("ingredients")?.as_array()?;
        let results = raw.get("results")?.as_array()?;
        if energy <= 0 || rate <= 0 || inputs.len() != 1 || results.is_empty() || results.len() > 16
        {
            return None;
        }
        if let Some(conditions) = raw.get("neoforge:conditions") {
            // The released AE2 condition is accepted only with a registered
            // output in the specified namespace; other conditions fail closed.
            if !conditions.as_array()?.iter().all(|c| {
                c["type"] == "neoforge:mod_loaded"
                    && c["modid"].as_str().is_some_and(|ns| {
                        results.iter().all(|r| {
                            r["id"]
                                .as_str()
                                .and_then(|s| s.split_once(':'))
                                .is_some_and(|(n, _)| n == ns)
                        })
                    })
            }) {
                return None;
            }
        }
        let outputs = results.iter().map(output).collect::<Option<Vec<_>>>()?;
        if !outputs.iter().all(|(stack, _)| valid(stack)) {
            return None;
        }
        let recipe = Recipe {
            id,
            energy,
            rate,
            outputs,
        };
        for item in ingredients(&inputs[0], &mut tags)? {
            self.by_item.entry(item).or_insert_with(|| recipe.clone());
        }
        Some(())
    }
    pub fn matching(&self, id: &str) -> Option<&Recipe> {
        self.by_item.get(id)
    }
}

static CACHE: Mutex<Option<(u64, Arc<Book>)>> = Mutex::new(None);
static EPOCH: OnceLock<i64> = OnceLock::new();
const PROGRESS: &str = "ChargingProgress";

// The Java accumulator is transient. Keep the proposed progress in machine
// NBT to guard the energy debit, but discard it on a new process/incarnation.
pub fn process(offer: Offer<'_>, mut tag: Tag, mut stack: Tag, stored: i32) -> Proposal {
    let Some((generation, book)) = current() else {
        return Proposal::Pass;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return Proposal::Pass;
    };
    let Some(recipe) = book.matching(id) else {
        if tag.remove(PROGRESS).is_some() {
            return Proposal::Hold {
                entity: fastnbt::to_bytes(&tag).ok(),
            };
        }
        return Proposal::Pass;
    };
    stack.remove("count");
    let epoch = *EPOCH.get_or_init(|| RandomState::new().hash_one("charging") as i64);
    let identity = Value::Compound(stack);
    let mut progress = Tag::from([
        ("Epoch".into(), Value::Long(epoch)),
        ("Incarnation".into(), Value::Long(offer.incarnation as i64)),
        ("Generation".into(), Value::Long(generation as i64)),
        ("Recipe".into(), Value::String(recipe.id.clone())),
        ("Input".into(), identity),
    ]);
    let paid = match tag.get(PROGRESS) {
        Some(Value::Compound(old)) if progress.iter().all(|(k, v)| old.get(k) == Some(v)) => {
            match old.get("Paid") {
                Some(Value::Int(n)) => (*n).clamp(0, recipe.energy),
                _ => 0,
            }
        }
        _ => 0,
    };
    let debit = recipe.debit(paid, stored);
    if debit > 0 {
        tag.insert("energy".into(), Value::Int(stored - debit));
        tag.insert("ChargePulse".into(), Value::Byte(1));
    }
    let total = paid + debit;
    if total >= recipe.energy {
        progress.insert("Paid".into(), Value::Int(0));
        tag.insert(PROGRESS.into(), Value::Compound(progress));
        tag.insert("ChargeRecipeZap".into(), Value::Byte(1));
        let Ok(entity) = fastnbt::to_bytes(&tag) else {
            return Proposal::Pass;
        };
        let outputs = recipe.roll(|| {
            let bits = RandomState::new().hash_one(offer.position) >> 11;
            bits as f64 / (1u64 << 53) as f64
        });
        Proposal::Convert {
            entity,
            consumed: 1,
            outputs,
        }
    } else {
        progress.insert("Paid".into(), Value::Int(total));
        let progress = Value::Compound(progress);
        if debit == 0 && tag.get(PROGRESS) == Some(&progress) {
            return Proposal::Hold { entity: None };
        }
        tag.insert(PROGRESS.into(), progress);
        Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        }
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    resources::require()?;
    tags::require()?;
    stacks::require()?;
    Ok(())
}

pub fn current() -> Option<(u64, Arc<Book>)> {
    let resources = resources::require().ok()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((g, book)) = &*cache
        && *g == generation
    {
        return Some((generation, Arc::clone(book)));
    }
    let tags = tags::require().ok()?;
    let stacks = stacks::require().ok()?;
    let mut resolved = HashMap::new();
    let mut book = Book::default();
    for id in resources.list("recipe")? {
        if let Some(bytes) = resources.read(&id) {
            book.add(
                id,
                &bytes,
                |tag| {
                    resolved
                        .entry(tag.to_owned())
                        .or_insert_with(|| tags.values("item", tag).unwrap_or_default())
                        .clone()
                },
                |stack| stacks.info(stack).is_some_and(|i| i.max_count > 0),
            );
        }
    }
    if resources.generation() != generation {
        return None;
    }
    let book = Arc::new(book);
    *cache = Some((generation, Arc::clone(&book)));
    Some((generation, book))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_channeling_and_deoxidation_preserve_components_and_rate() {
        let mut book = Book::default();
        book.add(
            "channeling".into(),
            include_bytes!("../resources/data/createaddition/recipe/charging/channeling.json"),
            |_| vec![],
            |_| true,
        )
        .unwrap();
        let r = book.matching("minecraft:book").unwrap();
        assert_eq!((r.energy, r.rate), (1_000_000, 360));
        let output: Tag = fastnbt::from_bytes(&r.roll(|| unreachable!())[0]).unwrap();
        let Value::Compound(components) = &output["components"] else {
            panic!()
        };
        let Value::Compound(levels) = &components["minecraft:stored_enchantments"] else {
            panic!()
        };
        assert_eq!(levels["minecraft:channeling"], Value::Int(1));
        assert_eq!(r.debit(999_990, 1000), 10);
        assert_eq!(r.debit(0, 100), 100);
    }

    #[test]
    fn every_released_charging_recipe_parses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/createaddition/recipe");
        let mut book = Book::default();
        let mut paths = std::fs::read_dir(root.join("charging"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        paths.push(root.join("compat/ae2/charged_certus_quartz.json"));
        assert_eq!(paths.len(), 53);
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                book.add(path.display().to_string(), &bytes, |_| vec![], |_| true)
                    .is_some(),
                "{}",
                path.display()
            );
        }
        let copper = book.matching("minecraft:exposed_copper").unwrap();
        assert_eq!((copper.energy, copper.rate), (4000, 200));
        assert_eq!(copper.debit(3900, 1000), 100);
        let nugget = book.matching("minecraft:gold_nugget").unwrap();
        assert_eq!((nugget.energy, nugget.rate), (4000, 360));
        let mut disabled = Book::default();
        let bytes = std::fs::read(root.join("compat/ae2/charged_certus_quartz.json")).unwrap();
        assert!(
            disabled
                .add("ae2".into(), &bytes, |_| vec![], |_| false)
                .is_none()
        );
    }
}
