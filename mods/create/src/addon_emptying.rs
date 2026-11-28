//! Datapack item-drain recipes, including recipes supplied by independent add-ons.

use super::{
    FluidStack, HashSet, RawRecipe, RecipeBook, Value, canonical_id, item_id, read_ingredient,
};

pub(super) struct EmptyingRecipe {
    items: HashSet<String>,
    fluid: FluidStack,
    output: Value,
}

impl EmptyingRecipe {
    pub(super) fn has_registered_output(&self) -> bool {
        super::is_registered_output(&self.output)
    }

    pub(super) fn parse(
        raw: RawRecipe,
        tags: &mut impl FnMut(&str) -> Vec<String>,
    ) -> Option<Self> {
        let [ingredient] = raw.ingredients.as_slice() else {
            return None;
        };
        let mut items = HashSet::new();
        read_ingredient(ingredient, tags, &mut items);
        if items.is_empty() {
            return None;
        }
        let mut fluid = None;
        let mut output = None;
        for result in raw.results {
            if result.chance != 1.0 || result.components.is_some() || result.count != 1 {
                return None;
            }
            if let Some(amount) = result.amount {
                if amount == 0 || fluid.is_some() {
                    return None;
                }
                fluid = Some(FluidStack {
                    id: canonical_id(&result.id),
                    amount,
                    components: None,
                });
            } else {
                if output.is_some() {
                    return None;
                }
                output = result.into_nbt();
            }
        }
        Some(Self {
            items,
            fluid: fluid?,
            output: output?,
        })
    }
}

impl RecipeBook {
    pub(crate) fn empty_item(&self, item: &Value) -> Option<(FluidStack, Value)> {
        let id = item_id(item)?;
        self.emptying.iter().find_map(|recipe| {
            recipe
                .items
                .contains(id)
                .then(|| (recipe.fluid.clone(), recipe.output.clone()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_experience_bottle_empties_to_glass_and_ten_millibuckets() {
        let raw = serde_json::from_value(serde_json::json!({
            "type": "create:emptying",
            "ingredients": [{"item": "minecraft:experience_bottle"}],
            "results": [{"id":"minecraft:glass_bottle"}, {"id":"create_enchantment_industry:experience","amount":10}]
        })).unwrap();
        let mut book = RecipeBook::default();
        book.emptying
            .push(EmptyingRecipe::parse(raw, &mut |_| vec![]).unwrap());
        let input = Value::Compound(std::collections::HashMap::from([
            (
                "id".into(),
                Value::String("minecraft:experience_bottle".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]));
        let (fluid, glass) = book.empty_item(&input).unwrap();
        assert_eq!(fluid.amount, 10);
        assert_eq!(fluid.id, "create_enchantment_industry:experience");
        assert_eq!(item_id(&glass), Some("minecraft:glass_bottle"));
        assert!(book.empty_item(&glass).is_none());
    }

    #[test]
    fn rejects_ambiguous_or_non_deterministic_results() {
        for results in [
            serde_json::json!([{"id":"minecraft:glass_bottle"},{"id":"example:fluid","amount":0}]),
            serde_json::json!([{"id":"minecraft:glass_bottle","chance":0.5},{"id":"example:fluid","amount":10}]),
            serde_json::json!([{"id":"minecraft:glass_bottle"},{"id":"example:fluid","amount":10},{"id":"example:other","amount":10}]),
        ] {
            let raw = serde_json::from_value(serde_json::json!({
                "type":"create:emptying","ingredients":[{"item":"minecraft:experience_bottle"}],"results":results
            })).unwrap();
            assert!(EmptyingRecipe::parse(raw, &mut |_| vec![]).is_none());
        }
    }
}
