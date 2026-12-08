//! Reload-aware standalone energising recipes; transport integration is separate.
use fastnbt::Value as Nbt;
use moddedmc_api::{resources, stacks, tags};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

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
        let id = result.get("id")?.as_str()?;
        let id = if id.contains(':') {
            id.to_owned()
        } else {
            format!("minecraft:{id}")
        };
        if id == "minecraft:air" {
            return None;
        }
        let count = match result.get("count") {
            Some(value) => i32::try_from(value.as_i64()?).ok()?,
            None => 1,
        };
        let chance = match result.get("chance") {
            Some(value) => value.as_f64()? as f32,
            None => 1.,
        };
        // Create's ProcessingOutput codec uses intRange(1, 99) and POSITIVE_FLOAT.
        if !(1..=99).contains(&count) || !chance.is_finite() || chance <= 0. {
            return None;
        }
        let mut stack = HashMap::from([("id".into(), Nbt::String(id))]);
        if let Some(patch) = result.get("components") {
            patch.as_object()?;
            stack.insert("components".into(), json_nbt(patch)?);
        }
        Some(Self {
            stack,
            count,
            chance,
        })
    }

    fn encode(&self, input_count: i32) -> Option<Vec<u8>> {
        let mut stack = self.stack.clone();
        stack.insert(
            "count".into(),
            Nbt::Int(self.count.checked_mul(input_count)?),
        );
        fastnbt::to_bytes(&stack).ok()
    }
}

fn json_nbt(value: &Value) -> Option<Nbt> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(value) => Nbt::Byte(i8::from(*value)),
        Value::Number(value) if value.is_f64() => Nbt::Double(value.as_f64()?),
        Value::Number(value) => {
            let number = value.as_i64()?;
            i32::try_from(number).map_or(Nbt::Long(number), Nbt::Int)
        }
        Value::String(value) => Nbt::String(value.clone()),
        Value::Array(values) => Nbt::List(values.iter().map(json_nbt).collect::<Option<_>>()?),
        Value::Object(values) => Nbt::Compound(
            values
                .iter()
                .map(|(key, value)| Some((key.clone(), json_nbt(value)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

pub fn required_energy(energy: i32, count: i32) -> i64 {
    i64::from(energy) * i64::from(count)
}

impl Recipe {
    /// The released energiser rolls each result once, then multiplies its
    /// count by the entire transported input stack. Preserve components.
    pub fn roll_stack(&self, count: i32, mut roll: impl FnMut() -> f32) -> Option<Vec<Vec<u8>>> {
        if count <= 0 {
            return None;
        }
        let mut outputs = Vec::new();
        for result in &self.results {
            if result.chance >= 1. || roll() < result.chance {
                outputs.push(result.encode(count)?);
            }
        }
        Some(outputs)
    }
}

#[derive(Default)]
pub struct Book(HashMap<String, Vec<Arc<Recipe>>>);

fn ingredient(value: &Value, tags: &mut impl FnMut(&str) -> Vec<String>) -> Option<Vec<String>> {
    if let Some(list) = value.as_array() {
        let mut items = Vec::new();
        for value in list {
            items.extend(ingredient(value, tags)?);
        }
        return Some(items);
    }
    if let Some(item) = value.get("item").and_then(Value::as_str) {
        return Some(vec![item.to_owned()]);
    }
    value.get("tag").and_then(Value::as_str).map(tags)
}

impl Book {
    pub fn add(
        &mut self,
        id: String,
        bytes: &[u8],
        mut tags: impl FnMut(&str) -> Vec<String>,
        validate_stack: impl Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Value = serde_json::from_slice(bytes).ok()?;
        if raw.get("type")?.as_str()? != "create_new_age:energising" {
            return None;
        }
        let energy = match raw.get("energy_needed") {
            Some(v) => i32::try_from(v.as_i64()?).ok()?,
            None => 0,
        };
        let inputs = raw.get("ingredients")?.as_array()?;
        if inputs.len() != 1 {
            return None;
        }
        let mut items = ingredient(&inputs[0], &mut tags)?;
        items.sort_unstable();
        items.dedup();
        let results = raw.get("results")?.as_array()?;
        if results.is_empty() || results.len() > 4 {
            return None;
        }
        let results = results
            .iter()
            .map(|result| {
                let result = Output::decode(result)?;
                // Validate even chance-based outputs before a machine can reserve FE.
                validate_stack(&result.encode(1)?).then_some(result)
            })
            .collect::<Option<_>>()?;
        let recipe = Arc::new(Recipe {
            id,
            energy,
            results,
        });
        for item in items {
            self.0.entry(item).or_default().push(Arc::clone(&recipe));
        }
        Some(())
    }

    pub fn matching(&self, item: &str) -> Option<&Recipe> {
        self.0.get(item)?.first().map(Arc::as_ref)
    }
}

static CACHE: Mutex<Option<(u64, Arc<Book>)>> = Mutex::new(None);

pub fn current() -> Option<Arc<Book>> {
    let resources = resources::require().ok()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((previous, book)) = cache.as_ref()
        && *previous == generation
    {
        return Some(Arc::clone(book));
    }
    let tags = tags::require().ok()?;
    let stacks = stacks::require().ok()?;
    let mut book = Book::default();
    let mut resolved = HashMap::new();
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
                |stack| stacks.info(stack).is_some_and(|info| info.max_count > 0),
            );
        }
    }
    if resources.generation() != generation {
        return None;
    }
    let book = Arc::new(book);
    *cache = Some((generation, Arc::clone(&book)));
    Some(book)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolls_once_per_result_and_scales_whole_stack() {
        let recipe = Recipe {
            id: "test:recipe".into(),
            energy: 1000,
            results: [
                serde_json::json!({"id":"minecraft:iron_ingot","count":2,"chance":0.5,"components":{"minecraft:custom_data":{"Marker":173}}}),
                serde_json::json!({"id":"minecraft:gold_ingot","chance":0.5}),
            ]
            .iter()
            .map(|result| Output::decode(result).unwrap())
            .collect(),
        };
        let mut rolls = [0.1, 0.9].into_iter();
        assert_eq!(required_energy(recipe.energy, 8), 8000);
        let stacks = recipe.roll_stack(8, || rolls.next().unwrap()).unwrap();
        assert_eq!(stacks.len(), 1);
        assert_eq!(
            fastnbt::from_bytes::<Nbt>(&stacks[0]).unwrap(),
            fastnbt::nbt!({
                "id": "minecraft:iron_ingot",
                "count": 16i32,
                "components": {"minecraft:custom_data": {"Marker": 173i32}}
            })
        );
        assert!(rolls.next().is_none());
        assert!(recipe.roll_stack(8, || 0.9).unwrap().is_empty());
    }
    #[test]
    fn released_costs_and_tag_matching() {
        let mut book = Book::default();
        for (name, bytes, item, energy) in [
            ("iron", include_bytes!("../resources/data/create_new_age/recipe/energising/overcharged_iron.json").as_slice(), "minecraft:iron_ingot", 1000),
            ("gold_sheet", include_bytes!("../resources/data/create_new_age/recipe/energising/overcharged_golden_sheet.json").as_slice(), "create:golden_sheet", 2000),
            ("bottle", include_bytes!("../resources/data/create_new_age/recipe/energising/experience_bottle.json").as_slice(), "minecraft:glass_bottle", 50000),
        ] {
            book.add(name.into(), bytes, |_| vec![item.into()], |_| true).unwrap();
            assert_eq!(book.matching(item).unwrap().energy, energy);
        }
        assert!(book.matching("minecraft:dirt").is_none());
    }
}
