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
