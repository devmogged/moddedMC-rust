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
    fn quote(&self) -> Option<Value> {
        let results = self
            .outputs
            .iter()
            .map(|(bytes, chance)| {
                let stack = fastnbt::from_bytes::<Tag>(bytes).ok()?;
                Some(Value::Compound(Tag::from([
                    ("Stack".into(), Value::Compound(stack)),
                    ("Chance".into(), Value::Double(*chance)),
                ])))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Value::Compound(Tag::from([
            ("Id".into(), Value::String(self.id.clone())),
            ("Energy".into(), Value::Int(self.energy)),
            ("Rate".into(), Value::Int(self.rate)),
            ("Results".into(), Value::List(results)),
        ])))
    }

    fn plan(&self) -> ChargePlan<'_> {
        ChargePlan {
            id: &self.id,
            energy: self.energy,
            rate: self.rate,
        }
    }

    pub fn roll(&self, mut random: impl FnMut() -> f32) -> Option<Vec<Vec<u8>>> {
        let mut outputs = Vec::new();
        for (bytes, chance) in &self.outputs {
            if *chance >= 1.0 {
                outputs.push(bytes.clone());
            } else {
                let stack = fastnbt::from_bytes::<Tag>(bytes).ok()?;
                append_rolled(&mut outputs, &stack, *chance, &mut random)?;
            }
        }
        Some(outputs)
    }
}

fn append_rolled(
    outputs: &mut Vec<Vec<u8>>,
    stack: &Tag,
    chance: f64,
    random: &mut impl FnMut() -> f32,
) -> Option<()> {
    let Value::Int(count) = stack.get("count")? else {
        return None;
    };
    let units =
        crate::release_machine_recipes::roll_processing_count(*count, chance as f32, random);
    if units == *count {
        outputs.push(fastnbt::to_bytes(stack).ok()?);
    } else if units != 0 {
        let mut stack = stack.clone();
        stack.insert("count".into(), Value::Int(units));
        outputs.push(fastnbt::to_bytes(&stack).ok()?);
    }
    Some(())
}

struct SavedQuote<'a> {
    id: &'a str,
    energy: i32,
    rate: i32,
    results: &'a [Value],
}

impl<'a> SavedQuote<'a> {
    fn decode(quote: &'a Value) -> Option<Self> {
        let Value::Compound(raw) = quote else {
            return None;
        };
        let Value::String(id) = raw.get("Id")? else {
            return None;
        };
        let Value::Int(energy) = raw.get("Energy")? else {
            return None;
        };
        let Value::Int(rate) = raw.get("Rate")? else {
            return None;
        };
        let Value::List(results) = raw.get("Results")? else {
            return None;
        };
        if id.is_empty() || *energy <= 0 || *rate <= 0 || !(1..=16).contains(&results.len()) {
            return None;
        }
        if results.iter().any(|result| Self::result(result).is_none()) {
            return None;
        }
        Some(Self {
            id,
            energy: *energy,
            rate: *rate,
            results,
        })
    }

    fn result(raw: &Value) -> Option<(&Tag, f64)> {
        let Value::Compound(result) = raw else {
            return None;
        };
        let Value::Compound(stack) = result.get("Stack")? else {
            return None;
        };
        let Value::Double(chance) = result.get("Chance")? else {
            return None;
        };
        ((0.0..=1.0).contains(chance)
            && matches!(stack.get("id"), Some(Value::String(id)) if !id.is_empty())
            && matches!(stack.get("count"), Some(Value::Int(n)) if (1..=64).contains(n)))
        .then_some((stack, *chance))
    }

    fn plan(&self) -> ChargePlan<'_> {
        ChargePlan {
            id: self.id,
            energy: self.energy,
            rate: self.rate,
        }
    }

    // Only an already-paid conversion using the fallback needs wire bytes.
    fn roll(&self, mut random: impl FnMut() -> f32) -> Option<Vec<Vec<u8>>> {
        let mut outputs = Vec::new();
        for result in self.results {
            let (stack, chance) = Self::result(result)?;
            append_rolled(&mut outputs, stack, chance, &mut random)?;
        }
        Some(outputs)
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
    by_item: moddedmc_processing_ingredients::Candidates<Recipe>,
}

use crate::release_machine_recipes::decode_item_result as output;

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
        let input = crate::release_machine_recipes::recipe_input(input, &mut tags)?;
        self.by_item.insert(input, recipe);
        Some(())
    }
    pub fn matching(&self, id: &str, saved: &[u8]) -> Option<&Recipe> {
        self.by_item.matching(id, || Some(saved.into())).next()
    }
}

static EPOCH: OnceLock<i64> = OnceLock::new();
static ASSEMBLIES: OnceLock<Assemblies> = OnceLock::new();
const PROGRESS: &str = "ChargingProgress";
const QUOTE: &str = "StandaloneQuote";
const PROCESSOR: &str = "createaddition:charging";

enum ChargeContract<'a> {
    LiveAssembly(u64),
    Standalone(&'a Value),
}

fn assembly_plan(metadata: &str) -> Option<ChargePlan<'_>> {
    let stage: Json = serde_json::from_str(metadata).ok()?;
    let parameters = crate::release_machine_recipes::RecipeEnvelope::assembly(&stage)?;
    let energy = parameters.energy()?;
    let rate = parameters.charge_rate()?;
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
    // Java retains the standalone fee/rate while the same input is in the
    // coil, then asks the current book for the output when payment finishes.
    let mut identity = stack.clone();
    identity.remove("count");
    if let Some(Value::Compound(old)) = tag.get(PROGRESS)
        && EPOCH
            .get()
            .is_some_and(|epoch| old.get("Epoch") == Some(&Value::Long(*epoch)))
        && old.get("Incarnation") == Some(&Value::Long(offer.incarnation as i64))
        && old.get("Input") == Some(&Value::Compound(identity))
        && let Some(quote) = old.get(QUOTE).cloned()
        && let Some(cached) = SavedQuote::decode(&quote)
    {
        let position = offer.position;
        let input = offer.stack;
        let item = id.clone();
        return paid_recipe(
            offer,
            tag,
            stack,
            stored,
            cached.plan(),
            ChargeContract::Standalone(&quote),
            || {
                if let Some(service) = ASSEMBLIES.get()
                    && let Some((expected, _)) = service.query(PROCESSOR, input, false)
                {
                    let (actual, completion) = service.finish(PROCESSOR, input)?;
                    return (actual == expected).then(|| completion.outputs());
                }
                finish_standalone(&book, &item, input, &cached, || charge_random(position))
            },
        );
    }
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
        return paid_recipe(
            offer,
            tag,
            stack,
            stored,
            plan,
            ChargeContract::LiveAssembly(generation),
            || {
                let (actual, completion) = service.finish(PROCESSOR, input)?;
                (actual == metadata).then(|| completion.outputs())
            },
        );
    }
    let Some(recipe) = book.matching(id, offer.stack) else {
        if tag.remove(PROGRESS).is_some() {
            return Proposal::Hold {
                entity: fastnbt::to_bytes(&tag).ok(),
            };
        }
        return Proposal::Pass;
    };
    let position = offer.position;
    let Some(quote) = recipe.quote() else {
        return Proposal::Pass;
    };
    paid_recipe(
        offer,
        tag,
        stack,
        stored,
        recipe.plan(),
        ChargeContract::Standalone(&quote),
        || recipe.roll(|| charge_random(position)),
    )
}

fn charge_random(position: moddedmc_api::Pos) -> f32 {
    let bits = RandomState::new().hash_one(position) >> 40;
    bits as f32 / (1u32 << 24) as f32
}

fn finish_standalone(
    book: &Book,
    item: &str,
    saved: &[u8],
    cached: &SavedQuote<'_>,
    roll: impl FnMut() -> f32,
) -> Option<Vec<Vec<u8>>> {
    if let Some(live) = book.matching(item, saved) {
        live.roll(roll)
    } else {
        cached.roll(roll)
    }
}

fn paid_recipe(
    offer: Offer<'_>,
    mut tag: Tag,
    mut stack: Tag,
    stored: i32,
    recipe: ChargePlan<'_>,
    contract: ChargeContract<'_>,
    finish: impl FnOnce() -> Option<Vec<Vec<u8>>>,
) -> Proposal {
    stack.remove("count");
    let epoch = *EPOCH.get_or_init(|| RandomState::new().hash_one("charging") as i64);
    let identity = Value::Compound(stack);
    let mut progress = Tag::from([
        ("Epoch".into(), Value::Long(epoch)),
        ("Incarnation".into(), Value::Long(offer.incarnation as i64)),
        ("Recipe".into(), Value::String(recipe.id.to_owned())),
        ("Input".into(), identity),
    ]);
    match contract {
        ChargeContract::Standalone(quote) => {
            progress.insert(QUOTE.into(), quote.clone());
        }
        ChargeContract::LiveAssembly(generation) => {
            progress.insert("Generation".into(), Value::Long(generation as i64));
        }
    }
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
/// process, live block incarnation and (for live assemblies) recipe generation.
pub(crate) fn display_remaining(tag: &Tag, incarnation: u64) -> Option<i32> {
    let Value::Compound(progress) = tag.get(PROGRESS)? else {
        return None;
    };
    if progress.get("Epoch") != Some(&Value::Long(*EPOCH.get()?))
        || progress.get("Incarnation") != Some(&Value::Long(incarnation as i64))
        || (progress.get(QUOTE).is_none()
            && progress.get("Generation")
                != Some(&Value::Long(resources::require().ok()?.generation() as i64)))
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
        .declare_with_empty_completion(PROCESSOR)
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
        let recipe = book.matching("minecraft:gold_nugget", &[]).unwrap();
        assert_eq!((recipe.energy, recipe.rate), (4000, 360));
        let output = recipe
            .roll(|| panic!("certain output must not roll"))
            .unwrap();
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
        let stage = serde_json::json!({"parameters":{"energy":1000,"max_charge_rate":0}});
        let parameters = RecipeEnvelope::assembly(&stage).unwrap();
        assert_eq!(
            (parameters.energy(), parameters.charge_rate()),
            (Some(1000), Some(0))
        );
        assert!(super::assembly_plan(r#"{"parameters":{"energy":1000}}"#).is_none());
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
    fn tesla_pays_partial_marked_stacks_from_live_or_saved_recipe() {
        let mut book = super::Book::default();
        let data = serde_json::json!({"type":"createaddition:charging","ingredients":[{"item":"minecraft:book"}],
            "energy":100,"max_charge_rate":50,"results":[{"id":"minecraft:iron_nugget","count":4,
            "chance":0.5,"components":{"minecraft:enchantments":{"levels":{"minecraft:unbreaking":1}}}}]});
        book.add(
            "test:mixed".into(),
            data.to_string().as_bytes(),
            |_| vec![],
            |_| true,
        )
        .unwrap();
        let quote = book
            .matching("minecraft:book", &[])
            .unwrap()
            .quote()
            .unwrap();
        let cached = super::SavedQuote::decode(&quote).unwrap();
        for current in [&book, &super::Book::default()] {
            let mut draws = [0.99, 0.5, 0.25, 0.75].into_iter();
            let out = super::finish_standalone(current, "minecraft:book", &[], &cached, || {
                draws.next().unwrap()
            })
            .unwrap();
            assert_eq!(draws.next(), None);
            assert_eq!(out.len(), 1);
            assert_eq!(
                fastnbt::from_bytes::<super::Value>(&out[0]).unwrap(),
                fastnbt::nbt!({
                "id":"minecraft:iron_nugget","count":2i32,
                "components":{"minecraft:enchantments":{"minecraft:unbreaking":1i32}}})
            );
            assert!(
                super::finish_standalone(current, "minecraft:book", &[], &cached, || 0.99)
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn standalone_quote_preserves_old_fee_and_uses_live_output_or_fallback() {
        let load = |energy, rate, result| {
            let mut book = super::Book::default();
            let recipe = serde_json::json!({
                "type": "createaddition:charging",
                "ingredients": [{"item":"minecraft:gold_nugget"}],
                "energy": energy,
                "max_charge_rate": rate,
                "results": [{"id": result, "count": 2, "chance": 0.500_000_01}],
            });
            book.add(
                "test:charged".into(),
                recipe.to_string().as_bytes(),
                |_| vec![],
                |_| true,
            )
            .unwrap();
            book
        };
        let input = "minecraft:gold_nugget";
        let old = load(1000, 50, "minecraft:iron_nugget");
        let replacement = load(300, 100, "minecraft:copper_ingot");
        let quote = old.matching(input, &[]).unwrap().quote().unwrap();
        let cached = super::SavedQuote::decode(&quote).unwrap();
        assert_eq!((cached.energy, cached.rate), (1000, 50));
        assert_eq!(
            super::SavedQuote::result(&cached.results[0]).unwrap().1,
            0.500_000_01
        );
        let removed = super::Book::default();
        for (book, expected) in [
            (&replacement, "minecraft:copper_ingot"),
            (&removed, "minecraft:iron_nugget"),
        ] {
            let [stack]: [Vec<u8>; 1] = super::finish_standalone(book, input, &[], &cached, || 0.5)
                .unwrap()
                .try_into()
                .unwrap();
            let stack: super::Tag = fastnbt::from_bytes(&stack).unwrap();
            assert_eq!(stack["id"], super::Value::String(expected.into()));
            assert_eq!(stack["count"], super::Value::Int(2));
        }
        let super::Value::Compound(mut invalid) = quote else {
            unreachable!()
        };
        invalid.insert("Rate".into(), super::Value::Int(0));
        assert!(super::SavedQuote::decode(&super::Value::Compound(invalid)).is_none());
    }

    #[test]
    fn held_proposal_can_only_finish_with_the_exact_paid_owner_and_input() {
        use super::{ChargeContract, Offer, PROGRESS, Proposal, Recipe, Tag, Value, paid_recipe};

        let recipe = Recipe {
            id: "test:payment".into(),
            energy: 100,
            rate: 50,
            outputs: vec![(
                fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:quartz", "count":2i32})).unwrap(),
                1.0,
            )],
        };
        let quote = recipe.quote().unwrap();
        let input = Tag::from([
            (
                "id".into(),
                Value::String("minecraft:amethyst_shard".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        let initial = Tag::from([("energy".into(), Value::Int(50))]);
        let propose = |incarnation, tag, input, stored, ready: bool| {
            paid_recipe(
                Offer {
                    world_id: 0,
                    position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
                    state: 0,
                    incarnation,
                    rpm: 0.,
                    held: true,
                    entity: &[],
                    stack: &[],
                },
                tag,
                input,
                stored,
                recipe.plan(),
                ChargeContract::Standalone(&quote),
                || ready.then(|| recipe.roll(|| 0.)).flatten(),
            )
        };
        let Proposal::Hold {
            entity: Some(saved),
        } = propose(41, initial, input.clone(), 50, true)
        else {
            panic!("expected the first partial debit")
        };
        let mut saved: Tag = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(saved["energy"], Value::Int(0));
        let Value::Compound(progress) = &saved[PROGRESS] else {
            panic!("progress missing")
        };
        assert_eq!(progress["Paid"], Value::Int(50));
        saved.insert("energy".into(), Value::Int(51));

        // A failed completion cannot publish the proposed final debit.
        assert!(matches!(
            propose(41, saved.clone(), input.clone(), 51, false),
            Proposal::Pass
        ));
        let mut changed_input = input.clone();
        changed_input.insert(
            "components".into(),
            fastnbt::nbt!({
                "minecraft:custom_data": {"Proof": 99i32}
            }),
        );
        assert!(matches!(
            propose(42, saved.clone(), input.clone(), 51, true),
            Proposal::Hold { .. }
        ));
        assert!(matches!(
            propose(41, saved.clone(), changed_input, 51, true),
            Proposal::Hold { .. }
        ));

        let Proposal::Convert {
            entity,
            consumed: 1,
            outputs,
        } = propose(41, saved, input, 51, true)
        else {
            panic!("expected the original owner to close the quote")
        };
        assert_eq!(outputs.len(), 1);
        let converted: Tag = fastnbt::from_bytes(&entity).unwrap();
        assert_eq!(converted["energy"], Value::Int(1));
        let Value::Compound(progress) = &converted[PROGRESS] else {
            panic!("progress missing")
        };
        assert_eq!(progress["Paid"], Value::Int(0));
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

#[cfg(test)]
mod generated_native_result_binding_tests {
    use super::*;

    fn previous(raw: &Json) -> Option<(Vec<u8>, f64)> {
        let (id, count, chance) = crate::release_machine_recipes::result_fields(raw)?;
        if !(1..=64).contains(&count)
            || !(0.0..=1.0).contains(&chance)
            || raw
                .as_object()?
                .keys()
                .any(|key| !matches!(key.as_str(), "id" | "count" | "chance" | "components"))
        {
            return None;
        }
        let stack = crate::release_machine_recipes::result_template(id, raw.get("components"))?;
        Some((
            moddedmc_processing_results::stack_bytes(stack, count)?,
            chance,
        ))
    }

    fn semantic(decoded: Option<(Vec<u8>, f64)>) -> Option<(Value, u64)> {
        let (bytes, chance) = decoded?;
        Some((fastnbt::from_bytes(&bytes).ok()?, chance.to_bits()))
    }

    #[test]
    fn generated_charging_result_preserves_flat_bounds_keys_and_double_chance() {
        for (raw, accepted) in [
            (serde_json::json!({"id":"demo:item"}), true),
            (
                serde_json::json!({"id":"demo:item","count":64,"chance":0.50000001,"components":{"minecraft:custom_data":{"Marker":7}}}),
                true,
            ),
            (serde_json::json!({"id":"demo:item","chance":0.0}), true),
            (serde_json::json!({"id":"demo:item","chance":1.0}), true),
            (
                serde_json::json!({"id":"demo:item","chance":1.00001}),
                false,
            ),
            (serde_json::json!({"id":"demo:item","chance":-0.1}), false),
            (serde_json::json!({"id":"demo:item","count":65}), false),
            (serde_json::json!({"id":"demo:item","count":1.5}), false),
            (serde_json::json!({"id":"demo:item","unknown":1}), false),
            (
                serde_json::json!({"id":"demo:item","components":null}),
                false,
            ),
            (serde_json::json!({"id":"minecraft:air"}), false),
        ] {
            let expected = semantic(previous(&raw));
            let actual = semantic(output(&raw));
            assert_eq!(actual, expected, "{raw}");
            assert_eq!(actual.is_some(), accepted, "{raw}");
        }
    }
}
