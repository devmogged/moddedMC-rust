//! Reload-aware standalone energising recipes; transport integration is separate.
use fastnbt::Value as Nbt;
use moddedmc_api::resources;
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone)]
pub struct Recipe {
    pub id: String,
    pub energy: i32,
    results: Vec<Output>,
}

#[derive(Debug, Clone)]
struct Output {
    stack: HashMap<String, Nbt>,
    count: i32,
    chance: f32,
}

impl Output {
    fn decode(result: &Value) -> Option<Self> {
        let (stack, count, chance) = crate::release_machine_recipes::decode_item_result(result)?;
        Some(Self {
            stack,
            count,
            chance,
        })
    }

    fn encode(&self, count: i32) -> Option<Vec<u8>> {
        moddedmc_processing_results::stack_bytes(self.stack.clone(), count)
    }
}

pub fn required_energy(energy: i32, count: i32) -> i64 {
    i64::from(energy) * i64::from(count)
}

impl Recipe {
    /// Snapshot the effective standalone recipe, not its reloadable resource id.
    /// Create's Java behaviour retains the selected recipe while the item is held.
    pub(crate) fn reservation(&self) -> Nbt {
        let results = self
            .results
            .iter()
            .map(|result| {
                Nbt::Compound(HashMap::from([
                    ("Stack".into(), Nbt::Compound(result.stack.clone())),
                    ("Count".into(), Nbt::Int(result.count)),
                    ("Chance".into(), Nbt::Float(result.chance)),
                ]))
            })
            .collect();
        Nbt::Compound(HashMap::from([
            ("Version".into(), Nbt::Byte(1)),
            ("Id".into(), Nbt::String(self.id.clone())),
            ("Energy".into(), Nbt::Int(self.energy)),
            ("Results".into(), Nbt::List(results)),
        ]))
    }

    pub(crate) fn from_reservation(reservation: &Nbt) -> Option<Self> {
        let Nbt::Compound(quote) = reservation else {
            return None;
        };
        if quote.get("Version") != Some(&Nbt::Byte(1)) {
            return None;
        }
        let Nbt::String(id) = quote.get("Id")? else {
            return None;
        };
        let Nbt::Int(energy) = quote.get("Energy")? else {
            return None;
        };
        let Nbt::List(results) = quote.get("Results")? else {
            return None;
        };
        if id.is_empty() || *energy < 0 || !(1..=4).contains(&results.len()) {
            return None;
        }
        let results = results.iter().map(|raw| {
            let Nbt::Compound(raw) = raw else { return None };
            let Nbt::Compound(stack) = raw.get("Stack")? else { return None };
            let Nbt::Int(count) = raw.get("Count")? else { return None };
            let Nbt::Float(chance) = raw.get("Chance")? else { return None };
            if !matches!(stack.get("id"), Some(Nbt::String(id)) if id.contains(':') && id != "minecraft:air")
                || stack.keys().any(|key| key != "id" && key != "components")
                || stack.get("components").is_some_and(|v| !matches!(v, Nbt::Compound(_)))
                || !(1..=99).contains(count) || !chance.is_finite() || *chance <= 0.
            { return None }
            Some(Output { stack: stack.clone(), count: *count, chance: *chance })
        }).collect::<Option<_>>()?;
        Some(Self {
            id: id.clone(),
            energy: *energy,
            results,
        })
    }

    /// Roll one recipe's result units, then multiply the winnings (not the number
    /// of trials) by the entire paid input stack, as the released energiser does.
    pub fn roll_stack(&self, count: i32, mut roll: impl FnMut() -> f32) -> Option<Vec<Vec<u8>>> {
        if count <= 0 {
            return None;
        }
        let mut outputs = Vec::new();
        for result in &self.results {
            let units = crate::release_machine_recipes::roll_processing_count(
                result.count,
                result.chance,
                &mut roll,
            );
            if units != 0 {
                outputs.push(result.encode(units.checked_mul(count)?)?);
            }
        }
        Some(outputs)
    }
}

#[derive(Default)]
pub struct Book(moddedmc_processing_ingredients::Candidates<Recipe>);

impl Book {
    pub fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        validate_stack: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Value = serde_json::from_slice(bytes).ok()?;
        let envelope = crate::release_machine_recipes::RecipeEnvelope::decode(&raw)?;
        let energy = envelope.energy()?;
        let input = crate::release_machine_recipes::recipe_input(envelope.input()?, &mut tags)?;
        let results = envelope.results()?;
        let results = results
            .iter()
            .map(|result| {
                let result = Output::decode(result)?;
                // Validate even chance-based outputs before a machine can reserve FE.
                validate_stack(&result.encode(result.count)?).then_some(result)
            })
            .collect::<Option<_>>()?;
        self.0.insert(
            input,
            Recipe {
                id,
                energy,
                results,
            },
        );
        Some(())
    }

    pub fn matching(&self, item: &str, saved: &[u8]) -> Option<&Recipe> {
        self.0.matching(item, || Some(saved.into())).next()
    }
}

pub fn current() -> Option<Arc<Book>> {
    crate::release_machine_recipes::current(resources::require().ok()?)
}

#[cfg(test)]
mod result_tests {
    use super::*;

    #[test]
    fn reload_override_resolves_nested_tag_and_scales_its_result() {
        let mut book = Book::default();
        book.add(
            "create_new_age:energising/overcharged_diamond".into(),
            include_bytes!(
                "../../../tests/fixtures/machine-recipe-reload/data/create_new_age/recipe/energising/overcharged_diamond.json"
            ),
            |tag| {
                assert_eq!(tag, "c:gems/diamond");
                vec!["minecraft:diamond".into()]
            },
            |stack| !stack.is_empty(),
        )
        .unwrap();
        let recipe = book.matching("minecraft:diamond", &[]).unwrap();
        assert_eq!(required_energy(recipe.energy, 3), 30_000);
        let output = recipe
            .roll_stack(3, || panic!("certain output must not roll"))
            .unwrap();
        let [data] = output.as_slice() else {
            panic!("expected exactly one result");
        };
        let native: HashMap<String, Nbt> = fastnbt::from_bytes(data).unwrap();
        assert_eq!(
            Nbt::Compound(native),
            fastnbt::nbt!({"id": "minecraft:lapis_lazuli", "count": 3i32})
        );
    }

    #[test]
    fn energising_envelope_defaults_energy_and_keeps_four_result_ceiling() {
        use crate::release_machine_recipes::RecipeEnvelope;

        let result = serde_json::json!({"id":"create_new_age:overcharged_diamond"});
        let mut raw = serde_json::json!({
            "type": "create_new_age:energising",
            "ingredients": [{"item":"minecraft:diamond"}],
            "results": vec![result.clone(); 4]
        });
        let stage = serde_json::json!({"parameters":{}});
        assert_eq!(RecipeEnvelope::assembly(&stage).unwrap().energy(), Some(0));
        let malformed = serde_json::json!({"parameters":{"energy_needed":"500"}});
        assert!(
            RecipeEnvelope::assembly(&malformed)
                .unwrap()
                .energy()
                .is_none()
        );
        let parsed = RecipeEnvelope::decode(&raw).unwrap();
        assert_eq!(parsed.energy(), Some(0));
        assert_eq!(parsed.results().unwrap().len(), 4);
        raw["results"].as_array_mut().unwrap().push(result);
        assert!(RecipeEnvelope::decode(&raw).unwrap().results().is_none());
        raw["energy_needed"] = serde_json::Value::Null;
        assert!(RecipeEnvelope::decode(&raw).unwrap().energy().is_none());
    }

    #[test]
    fn energiser_scales_only_the_rolled_units_including_after_reservation() {
        let mut book = Book::default();
        let data = serde_json::json!({"type":"create_new_age:energising","ingredients":[{"item":"minecraft:diamond"}],
            "energy_needed":250,"results":[{"id":"minecraft:quartz","count":4,"chance":0.5,
            "components":{"minecraft:custom_data":{"Marker":17}}}]});
        book.add(
            "test:mixed".into(),
            data.to_string().as_bytes(),
            |_| vec![],
            |_| true,
        )
        .unwrap();
        let live = book.matching("minecraft:diamond", &[]).unwrap();
        let recovered = Recipe::from_reservation(&live.reservation()).unwrap();
        for recipe in [live, &recovered] {
            let mut draws = [0.9, 0.5, 0.1, 0.8].into_iter();
            let out = recipe.roll_stack(3, || draws.next().unwrap()).unwrap();
            assert_eq!(draws.next(), None);
            assert_eq!(required_energy(recipe.energy, 3), 750);
            assert_eq!(out.len(), 1);
            assert_eq!(
                fastnbt::from_bytes::<Nbt>(&out[0]).unwrap(),
                fastnbt::nbt!({
                "id":"minecraft:quartz","count":6i32,"components":{"minecraft:custom_data":{"Marker":17i32}}})
            );
            assert!(recipe.roll_stack(3, || 0.99).unwrap().is_empty());
        }
    }

    #[test]
    fn released_diamond_consumes_exact_energy_and_scales_one_default_output() {
        let mut book = Book::default();
        let source = br#"{
            "type":"create_new_age:energising",
            "energy_needed":10000,
            "ingredients":[{"tag":"c:gems/diamond"}],
            "results":[{"id":"create_new_age:overcharged_diamond"}]
        }"#;
        book.add(
            "create_new_age:energising/overcharged_diamond".into(),
            source,
            |tag| {
                assert_eq!(tag, "c:gems/diamond");
                vec!["minecraft:diamond".into(), "minecraft:diamond".into()]
            },
            |encoded| !encoded.is_empty(),
        )
        .unwrap();
        let recipe = book.matching("minecraft:diamond", &[]).unwrap();
        assert_eq!(required_energy(recipe.energy, 3), 30_000);
        let outputs = recipe
            .roll_stack(3, || panic!("certain result must not roll"))
            .unwrap();
        let [bytes] = outputs.as_slice() else {
            panic!("expected one output stack");
        };
        let output: HashMap<String, Nbt> = fastnbt::from_bytes(bytes).unwrap();
        assert_eq!(
            Nbt::Compound(output),
            fastnbt::nbt!({"id": "create_new_age:overcharged_diamond", "count": 3i32})
        );
    }
}

#[cfg(test)]
mod reservation_tests {
    use super::*;

    #[test]
    fn same_resource_id_can_have_two_distinct_paid_contracts() {
        let load = |energy, id: &str, marker| {
            let mut book = Book::default();
            let json = serde_json::json!({
                "type": "create_new_age:energising", "energy_needed": energy,
                "ingredients": [{ "item": "minecraft:amethyst_shard" }],
                "results": [{ "id": id, "count": 2, "chance": 1.,
                    "components": { "minecraft:custom_data": { "Proof": marker } } }]
            });
            book.add(
                "test:same_id".into(),
                json.to_string().as_bytes(),
                |_| Vec::new(),
                |_| true,
            )
            .unwrap();
            book.matching("minecraft:amethyst_shard", &[])
                .unwrap()
                .reservation()
        };
        let old = load(2000, "minecraft:quartz", 181);
        let new = load(500, "minecraft:lapis_lazuli", 282);
        assert_ne!(old, new);
        let quote = Recipe::from_reservation(&old).unwrap();
        assert_eq!(quote.energy, 2000);
        let [stack]: [Vec<u8>; 1] = quote.roll_stack(2, || 0.).unwrap().try_into().unwrap();
        let decoded: HashMap<String, Nbt> = fastnbt::from_bytes(&stack).unwrap();
        assert_eq!(decoded["id"], Nbt::String("minecraft:quartz".into()));
        assert_eq!(decoded["count"], Nbt::Int(4));
        let Nbt::Compound(components) = &decoded["components"] else {
            panic!("components lost")
        };
        let Nbt::Compound(custom) = &components["minecraft:custom_data"] else {
            panic!("custom data lost")
        };
        assert_eq!(custom["Proof"], Nbt::Int(181));
        let Nbt::Compound(mut damaged) = new else {
            unreachable!()
        };
        damaged.insert("Version".into(), Nbt::Byte(99));
        assert!(Recipe::from_reservation(&Nbt::Compound(damaged)).is_none());
    }
}

#[cfg(test)]
mod generated_native_result_binding_tests {
    use super::*;

    fn previous(raw: &Value) -> Option<(HashMap<String, Nbt>, i32, u32)> {
        let (id, count, chance) = crate::release_machine_recipes::result_fields(raw)?;
        if !(1..=99).contains(&count) || !chance.is_finite() || chance <= 0. {
            return None;
        }
        let stack = crate::release_machine_recipes::result_template(id, raw.get("components"))?;
        Some((stack, count, chance.to_bits()))
    }

    #[test]
    fn generated_energising_result_preserves_float_admission_and_components() {
        for (raw, accepted) in [
            (serde_json::json!({"id":"demo:item"}), true),
            (
                serde_json::json!({"id":"demo:item","count":99,"chance":0.50000001,"components":{"minecraft:custom_data":{"Marker":7}}}),
                true,
            ),
            (
                serde_json::json!({"id":"demo:item","chance":1.5,"unknown":2}),
                true,
            ),
            (serde_json::json!({"id":"demo:item","chance":0.0}), false),
            (serde_json::json!({"id":"demo:item","chance":-0.1}), false),
            (serde_json::json!({"id":"demo:item","chance":1e40}), false),
            (serde_json::json!({"id":"demo:item","chance":1e-50}), false),
            (serde_json::json!({"id":"demo:item","count":100}), false),
            (serde_json::json!({"id":"demo:item","count":1.5}), false),
            (
                serde_json::json!({"id":"demo:item","components":null}),
                false,
            ),
            (serde_json::json!({"id":"minecraft:air"}), false),
        ] {
            let expected = previous(&raw);
            let actual = Output::decode(&raw)
                .map(|output| (output.stack, output.count, output.chance.to_bits()));
            assert_eq!(actual, expected, "{raw}");
            assert_eq!(actual.is_some(), accepted, "{raw}");
        }
    }
}
