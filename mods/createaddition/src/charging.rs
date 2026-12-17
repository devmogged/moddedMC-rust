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
    sync::{Arc, OnceLock},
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

fn output(raw: &Json) -> Option<(Vec<u8>, f64)> {
    let (id, count, chance) = crate::release_machine_recipes::result_fields(raw)?;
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
    pub(crate) fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        valid: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Json = serde_json::from_slice(bytes).ok()?;
        let envelope = crate::release_machine_recipes::RecipeEnvelope::decode(&raw)?;
        let energy = envelope.energy()?;
        let rate = envelope.charge_rate()?;
        let input = envelope.input()?;
        let results = envelope.results()?;
        if energy <= 0 || rate <= 0 {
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
        for item in crate::release_machine_recipes::ingredient_items(input, &mut tags)? {
            self.by_item.entry(item).or_insert_with(|| recipe.clone());
        }
        Some(())
    }
    pub fn matching(&self, id: &str) -> Option<&Recipe> {
        self.by_item.get(id)
    }
}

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
    crate::release_machine_recipes::current(resources::require().ok()?)
}

#[cfg(test)]
mod ingredient_tests {
    use crate::release_machine_recipes::{RecipeEnvelope, ingredient_items, result_fields};

    #[test]
    fn reload_override_preserves_nested_choice_and_charging_result() {
        let mut book = super::Book::default();
        book.add(
            "createaddition:charging/electrify_gold_nugget".into(),
            include_bytes!(
                "../../../tests/fixtures/machine-recipe-reload/data/createaddition/recipe/charging/electrify_gold_nugget.json"
            ),
            |_| panic!("literal choices do not resolve tags"),
            |stack| !stack.is_empty(),
        )
        .unwrap();
        let recipe = book.matching("minecraft:gold_nugget").unwrap();
        assert_eq!((recipe.energy, recipe.rate), (4000, 360));
        let output = recipe.roll(|| panic!("certain output must not roll"));
        let [data] = output.as_slice() else {
            panic!("expected exactly one result");
        };
        let native: super::Tag = fastnbt::from_bytes(data).unwrap();
        assert_eq!(
            super::Value::Compound(native),
            fastnbt::nbt!({"id": "minecraft:iron_nugget", "count": 1i32})
        );
    }

    #[test]
    fn charging_envelope_requires_caller_energy_and_has_sixteen_result_ceiling() {
        let result = serde_json::json!({"id":"minecraft:iron_nugget"});
        let mut raw = serde_json::json!({
            "type": "createaddition:charging",
            "ingredients": [{"item":"minecraft:gold_nugget"}],
            "max_charge_rate": 360,
            "results": vec![result.clone(); 16]
        });
        let parsed = RecipeEnvelope::decode(&raw).unwrap();
        assert!(parsed.energy().is_none());
        assert_eq!(parsed.charge_rate(), Some(360));
        assert_eq!(parsed.results().unwrap().len(), 16);
        raw["results"].as_array_mut().unwrap().push(result);
        assert!(RecipeEnvelope::decode(&raw).unwrap().results().is_none());
    }

    #[test]
    fn result_fields_do_not_coerce_count_or_lose_double_precision() {
        let scalar = serde_json::json!({"id": "demo:item", "chance": 0.500_000_01});
        assert_eq!(result_fields(&scalar), Some(("demo:item", 1, 0.500_000_01)));
        for count in [serde_json::json!(1.0), serde_json::json!(2147483648_i64)] {
            let malformed = serde_json::json!({"id": "demo:item", "count": count});
            assert!(result_fields(&malformed).is_none());
        }
    }

    #[test]
    fn released_channeling_result_preserves_native_enchantment_shape() {
        let input = serde_json::json!({
            "id": "minecraft:enchanted_book",
            "components": {"minecraft:stored_enchantments": {"levels": {"minecraft:channeling": 1}}}
        });
        let (bytes, chance) = super::output(&input).unwrap();
        let decoded: super::Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(chance, 1.0);
        assert_eq!(
            super::Value::Compound(decoded),
            fastnbt::nbt!({
                "id": "minecraft:enchanted_book",
                "count": 1i32,
                "components": {"minecraft:stored_enchantments": {"minecraft:channeling": 1i32}}
            })
        );
    }

    #[test]
    fn strict_union_keeps_order_and_refuses_a_malformed_member() {
        let mut calls = Vec::new();
        let mut tags = |tag: &str| {
            calls.push(tag.to_owned());
            vec!["demo:tagged".to_owned(), "demo:duplicate".to_owned()]
        };
        let valid = serde_json::json!([
            [{"item": "iron_nugget", "tag": "demo:ignored"}],
            {"tag": "demo:ores"},
            {"item": "demo:duplicate"}
        ]);
        assert_eq!(
            ingredient_items(&valid, &mut tags).unwrap(),
            [
                "iron_nugget",
                "demo:tagged",
                "demo:duplicate",
                "demo:duplicate"
            ]
        );
        let broken = serde_json::json!([{"tag": "demo:first"}, null, {"tag": "demo:later"}]);
        assert!(ingredient_items(&broken, &mut tags).is_none());
        assert_eq!(calls, ["demo:ores", "demo:first"]);
    }
}
