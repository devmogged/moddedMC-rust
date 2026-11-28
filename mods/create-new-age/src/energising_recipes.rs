//! Reload-aware standalone energising recipes; transport integration is separate.
use moddedmc_api::{resources, tags};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

#[derive(Debug, Clone)]
pub struct Recipe {
    pub id: String,
    pub energy: i32,
    pub results: Vec<Value>,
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
        if results.is_empty()
            || results.len() > 4
            || results
                .iter()
                .any(|r| r.get("id").and_then(Value::as_str).is_none())
        {
            return None;
        }
        let recipe = Arc::new(Recipe {
            id,
            energy,
            results: results.clone(),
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
    let mut book = Book::default();
    let mut resolved = HashMap::new();
    for id in resources.list("recipe")? {
        if let Some(bytes) = resources.read(&id) {
            book.add(id, &bytes, |tag| {
                resolved
                    .entry(tag.to_owned())
                    .or_insert_with(|| tags.values("item", tag).unwrap_or_default())
                    .clone()
            });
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
    fn released_costs_and_tag_matching() {
        let mut book = Book::default();
        for (name, bytes, item, energy) in [
            ("iron", include_bytes!("../resources/data/create_new_age/recipe/energising/overcharged_iron.json").as_slice(), "minecraft:iron_ingot", 1000),
            ("gold_sheet", include_bytes!("../resources/data/create_new_age/recipe/energising/overcharged_golden_sheet.json").as_slice(), "create:golden_sheet", 2000),
            ("bottle", include_bytes!("../resources/data/create_new_age/recipe/energising/experience_bottle.json").as_slice(), "minecraft:glass_bottle", 50000),
        ] {
            book.add(name.into(), bytes, |_| vec![item.into()]).unwrap();
            assert_eq!(book.matching(item).unwrap().energy, energy);
        }
        assert!(book.matching("minecraft:dirt").is_none());
    }
}
