//! Tesla charging recipes and Create sequenced assembly stages.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, resources,
    services::{
        create_assembly::{self, Assemblies},
        create_transport::{Offer, Proposal},
    },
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
    fn plan(&self) -> ChargePlan<'_> {
        ChargePlan {
            id: &self.id,
            energy: self.energy,
            rate: self.rate,
        }
    }

    pub fn roll(&self, mut random: impl FnMut() -> f64) -> Vec<Vec<u8>> {
        self.outputs
            .iter()
            .filter(|(_, chance)| *chance >= 1.0 || random() < *chance)
            .map(|(stack, _)| stack.clone())
            .collect()
    }
}

struct ChargePlan<'a> {
    id: &'a str,
    energy: i32,
    rate: i32,
}

impl ChargePlan<'_> {
    fn debit(&self, paid: i32, available: i32) -> i32 {
        self.energy
            .saturating_sub(paid)
            .min(self.rate)
            .min(crate::config::get().tesla_recipe_rate)
            .min(available)
            .max(0)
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
static ASSEMBLIES: OnceLock<Assemblies> = OnceLock::new();
const PROGRESS: &str = "ChargingProgress";
const PROCESSOR: &str = "createaddition:charging";

fn assembly_plan(metadata: &str) -> Option<ChargePlan<'_>> {
    let stage: Json = serde_json::from_str(metadata).ok()?;
    let parameters = stage.get("parameters")?;
    let energy = i32::try_from(parameters.get("energy")?.as_i64()?).ok()?;
    let rate = i32::try_from(parameters.get("max_charge_rate")?.as_i64()?).ok()?;
    if energy < 0 || rate < 0 {
        return None;
    }
    Some(ChargePlan {
        id: metadata,
        energy,
        rate,
    })
}

// The Java accumulator is transient. Keep the proposed progress in machine
// NBT to guard the energy debit, but discard it on a new process/incarnation.
pub fn process(offer: Offer<'_>, mut tag: Tag, stack: Tag, stored: i32) -> Proposal {
    let Some((generation, book)) = current() else {
        return Proposal::Pass;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return Proposal::Pass;
    };
    // The released find() checks a matching sequenced assembly before
    // searching ordinary charging recipes. Re-query at completion so Create
    // owns the exact next result, including the terminal weighted output.
    if let Some(service) = ASSEMBLIES.get()
        && let Some((metadata, _)) = service.query(PROCESSOR, offer.stack, false)
    {
        let Some(plan) = assembly_plan(&metadata) else {
            return Proposal::Pass;
        };
        let input = offer.stack;
        return paid_recipe(offer, tag, stack, stored, generation, plan, || {
            let (actual, output) = service.query(PROCESSOR, input, true)?;
            (actual == metadata).then_some(vec![output?])
        });
    }
    let Some(recipe) = book.matching(id) else {
        if tag.remove(PROGRESS).is_some() {
            return Proposal::Hold {
                entity: fastnbt::to_bytes(&tag).ok(),
            };
        }
        return Proposal::Pass;
    };
    let position = offer.position;
    paid_recipe(offer, tag, stack, stored, generation, recipe.plan(), || {
        Some(recipe.roll(|| {
            let bits = RandomState::new().hash_one(position) >> 11;
            bits as f64 / (1u64 << 53) as f64
        }))
    })
}

fn paid_recipe(
    offer: Offer<'_>,
    mut tag: Tag,
    mut stack: Tag,
    stored: i32,
    generation: u64,
    recipe: ChargePlan<'_>,
    finish: impl FnOnce() -> Option<Vec<Vec<u8>>>,
) -> Proposal {
    stack.remove("count");
    let epoch = *EPOCH.get_or_init(|| RandomState::new().hash_one("charging") as i64);
    let identity = Value::Compound(stack);
    let mut progress = Tag::from([
        ("Epoch".into(), Value::Long(epoch)),
        ("Incarnation".into(), Value::Long(offer.incarnation as i64)),
        ("Generation".into(), Value::Long(generation as i64)),
        ("Recipe".into(), Value::String(recipe.id.to_owned())),
        ("Input".into(), identity),
    ]);
    let old = match tag.get(PROGRESS) {
        Some(Value::Compound(old)) if progress.iter().all(|(k, v)| old.get(k) == Some(v)) => {
            Some(old)
        }
        _ => None,
    };
    let paid = match old.and_then(|old| old.get("Paid")) {
        Some(Value::Int(n)) => (*n).clamp(0, recipe.energy),
        _ => 0,
    };
    let debit = recipe.debit(paid, stored);
    // The release averages the last twenty actual recipe debits, including
    // zero-rate samples. Store the sample alongside the proposed debit so
    // rejected transport transactions cannot advance the readout.
    let mut rates = match old.and_then(|old| old.get("RateHistory")) {
        Some(Value::IntArray(values)) if values.len() <= 20 => values.to_vec(),
        _ => Vec::new(),
    };
    if rates.len() == 20 {
        rates.remove(0);
    }
    rates.push(debit);
    progress.insert(
        "RateHistory".into(),
        Value::IntArray(fastnbt::IntArray::new(rates)),
    );
    progress.insert("Required".into(), Value::Int(recipe.energy));
    if debit > 0 {
        tag.insert("energy".into(), Value::Int(stored - debit));
        tag.insert("ChargePulse".into(), Value::Byte(1));
    }
    let total = paid + debit;
    if total >= recipe.energy {
        let Some(outputs) = finish() else {
            // The reserved stage changed or disappeared. Do not consume
            // input or commit the proposed final debit on a stale query.
            return Proposal::Pass;
        };
        progress.insert("Paid".into(), Value::Int(0));
        tag.insert(PROGRESS.into(), Value::Compound(progress));
        tag.insert("ChargeRecipeZap".into(), Value::Byte(1));
        let Ok(entity) = fastnbt::to_bytes(&tag) else {
            return Proposal::Pass;
        };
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

/// Release observation clock, derived only from committed progress for this
/// process, live block incarnation and current recipe generation.
pub(crate) fn display_remaining(tag: &Tag, incarnation: u64) -> Option<i32> {
    let Value::Compound(progress) = tag.get(PROGRESS)? else {
        return None;
    };
    if progress.get("Epoch") != Some(&Value::Long(*EPOCH.get()?))
        || progress.get("Incarnation") != Some(&Value::Long(incarnation as i64))
        || progress.get("Generation")
            != Some(&Value::Long(resources::require().ok()?.generation() as i64))
    {
        return None;
    }
    remaining_ticks(progress)
}

fn remaining_ticks(progress: &Tag) -> Option<i32> {
    let (Some(Value::Int(required)), Some(Value::Int(paid)), Some(Value::IntArray(rates))) = (
        progress.get("Required"),
        progress.get("Paid"),
        progress.get("RateHistory"),
    ) else {
        return None;
    };
    if *required < 0
        || *paid < 0
        || *paid > *required
        || rates.is_empty()
        || rates.len() > 20
        || rates.iter().any(|rate| *rate < 0)
    {
        return None;
    }
    let average = rates.iter().map(|&rate| i64::from(rate)).sum::<i64>() / rates.len() as i64;
    if average == 0 {
        return Some(-1);
    }
    let ticks = (i64::from(*required - *paid) / average) as i32;
    (ticks > 20).then_some(ticks)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ASSEMBLIES.set(create_assembly::require()?);
    resources::require()?;
    tags::require()?;
    stacks::require()?;
    Ok(())
}

pub fn register() -> Result<(), RegistrationError> {
    if !ASSEMBLIES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .declare(PROCESSOR)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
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
    fn release_remaining_uses_actual_twenty_sample_integer_average() {
        let progress = |required: i32, paid: i32, rates: Vec<i32>| {
            Tag::from([
                ("Required".into(), Value::Int(required)),
                ("Paid".into(), Value::Int(paid)),
                (
                    "RateHistory".into(),
                    Value::IntArray(fastnbt::IntArray::new(rates)),
                ),
            ])
        };
        assert_eq!(remaining_ticks(&progress(1_000_000, 0, vec![])), None);
        assert_eq!(
            remaining_ticks(&progress(1_000_000, 0, vec![0; 20])),
            Some(-1)
        );
        assert_eq!(
            remaining_ticks(&progress(1_000_000, 7200, vec![360; 20])),
            Some(2757)
        );
        let mut mixed = vec![0; 10];
        mixed.extend([360; 10]);
        assert_eq!(
            remaining_ticks(&progress(1_000_000, 3600, mixed)),
            Some(5535)
        );
        assert_eq!(remaining_ticks(&progress(100, 80, vec![1])), None);
        assert_eq!(remaining_ticks(&progress(100, 79, vec![1])), Some(21));
        assert_eq!(remaining_ticks(&progress(100, 101, vec![1])), None);
    }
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
        assert_eq!(r.plan().debit(999_990, 1000), 10);
        assert_eq!(r.plan().debit(0, 100), 100);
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
        assert_eq!(copper.plan().debit(3900, 1000), 100);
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

    #[test]
    fn assembly_stage_uses_released_cost_and_per_stage_identity() {
        let metadata =
            r#"{"id":"test:assembly","step":1,"parameters":{"energy":1000,"max_charge_rate":100}}"#;
        let plan = assembly_plan(metadata).unwrap();
        assert_eq!(plan.id, metadata);
        assert_eq!(plan.debit(0, 1000), 100);
        assert_eq!(plan.debit(950, 1000), 50);
        assert_eq!(plan.debit(0, 10), 10);
        assert!(assembly_plan(r#"{"parameters":{"energy":-1,"max_charge_rate":100}}"#).is_none());
        assert!(assembly_plan(r#"{"parameters":{"energy":100}}"#).is_none());
    }

    #[test]
    fn stage_replacement_cannot_inherit_partial_payment_or_commit_stale_finish() {
        let offer = || Offer {
            world_id: 1,
            position: moddedmc_api::Pos::default(),
            state: 1,
            incarnation: 1,
            rpm: 0.0,
            held: true,
            entity: &[],
            stack: &[],
        };
        let stack = Tag::from([
            (
                "id".into(),
                Value::String("createaddition:electrum_ingot".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        let plan = |id| ChargePlan {
            id,
            energy: 200,
            rate: 100,
        };
        let tag = Tag::from([("energy".into(), Value::Int(100))]);
        let Proposal::Hold {
            entity: Some(bytes),
        } = paid_recipe(
            offer(),
            tag,
            stack.clone(),
            100,
            1,
            plan("step1"),
            || unreachable!(),
        )
        else {
            panic!("partial stage must remain held");
        };
        let mut tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        tag.insert("energy".into(), Value::Int(100));
        let Proposal::Hold {
            entity: Some(bytes),
        } = paid_recipe(
            offer(),
            tag,
            stack.clone(),
            100,
            1,
            plan("step2"),
            || unreachable!(),
        )
        else {
            panic!("a different stage must start from zero");
        };
        let tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        let Value::Compound(progress) = &tag[PROGRESS] else {
            panic!()
        };
        assert_eq!(progress["Paid"], Value::Int(100));
        assert_eq!(tag["energy"], Value::Int(0));
        assert!(matches!(
            paid_recipe(
                offer(),
                tag.clone(),
                stack.clone(),
                100,
                1,
                plan("step2"),
                || None
            ),
            Proposal::Pass
        ));
        let Proposal::Convert {
            entity,
            consumed,
            outputs,
        } = paid_recipe(offer(), tag, stack, 100, 1, plan("step2"), || {
            Some(vec![vec![1]])
        })
        else {
            panic!("matching stage should complete")
        };
        let after: Tag = fastnbt::from_bytes(&entity).unwrap();
        assert_eq!(after["energy"], Value::Int(0));
        assert_eq!(consumed, 1);
        assert_eq!(outputs, vec![vec![1]]);
    }
}
