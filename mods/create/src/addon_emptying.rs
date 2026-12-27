//! Datapack item-drain recipes, including recipes supplied by independent add-ons.

use super::{FluidStack, RawRecipe, RecipeBook, Value, canonical_id, item_id};
use moddedmc_processing_ingredients::RecipeInput;

pub(super) struct EmptyingRecipe {
    input: RecipeInput,
    fluid: FluidStack,
    output: Value,
}

impl EmptyingRecipe {
    pub(super) fn has_registered_output(&self) -> bool {
        super::is_registered_fluid_item_output(&self.output)
    }

    pub(super) fn parse(
        raw: RawRecipe,
        tags: &mut impl FnMut(&str) -> Vec<String>,
    ) -> Option<Self> {
        let [ingredient] = raw.ingredients.as_slice() else {
            return None;
        };
        let input = crate::release_machine_recipes::recipe_input(ingredient, tags)?;
        if input.is_empty() {
            return None;
        }
        let mut fluid = None;
        let mut output = None;
        for result in raw.results {
            if result.chance != 1.0 || result.count != 1 {
                return None;
            }
            if let Some(amount) = result.amount {
                // The existing drain scope still admits only a plain fluid result.
                if result.components.is_some() || amount == 0 || fluid.is_some() {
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
                output = result.into_deterministic_fluid_item_nbt();
            }
        }
        Some(Self {
            input,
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
                .input
                .matches_stack(id, || fastnbt::to_bytes(item).ok())
                .then(|| (recipe.fluid.clone(), recipe.output.clone()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emptying_item_admission_requires_the_complete_native_patch() {
        use super::super::fluid_item_output_matches_host;
        let load = || -> RawRecipe {
            let mut raw: RawRecipe = serde_json::from_slice(include_bytes!(
                "../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/emptying_exact.json"
            ))
            .unwrap();
            raw.ingredients[0] = serde_json::json!({"item":"minecraft:paper"});
            raw
        };
        let recipe = EmptyingRecipe::parse(load(), &mut |_| panic!("literal input")).unwrap();
        let native = fastnbt::to_bytes(&recipe.output).unwrap();
        let info = |_: &[u8]| Some((1, 64));
        assert!(fluid_item_output_matches_host(
            &recipe.output,
            info,
            |_| Some(native)
        ));
        let mut transient = load();
        transient
            .results
            .iter_mut()
            .find(|result| result.amount.is_none())
            .unwrap()
            .components = Some(serde_json::json!({"minecraft:creative_slot_lock":{}}));
        let recipe = EmptyingRecipe::parse(transient, &mut |_| panic!("literal input")).unwrap();
        let normalized = fastnbt::nbt!({"id":"minecraft:emerald","count":1_i32,
            "components":{}});
        let normalized = fastnbt::to_bytes(&normalized).unwrap();
        assert!(!fluid_item_output_matches_host(
            &recipe.output,
            info,
            |_| Some(normalized)
        ));
    }

    #[test]
    fn fluid_item_result_and_ordinary_ingredient_keep_the_same_drain_contract() {
        // Exercise the ordinary ingredient fast path without a Host. The
        // untouched typed input in this exact fixture is exercised in game.
        let load = || -> RawRecipe {
            let mut raw: RawRecipe = serde_json::from_slice(include_bytes!(
                "../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/emptying_exact.json"
            ))
            .unwrap();
            raw.ingredients[0] = serde_json::json!({"item":"minecraft:paper"});
            raw
        };
        let recipe = EmptyingRecipe::parse(load(), &mut |_| panic!("literal input")).unwrap();
        assert_eq!(recipe.fluid.id, "minecraft:water");
        assert_eq!(recipe.fluid.amount, 250);
        assert!(recipe.fluid.components.is_none());
        let book = RecipeBook {
            emptying: vec![recipe],
            ..RecipeBook::default()
        };
        let item = fastnbt::nbt!({"id":"minecraft:paper", "count": 2_i32});
        let (fluid, result) = book.empty_item(&item).unwrap();
        assert_eq!(fluid.amount, 250);
        assert_eq!(
            result,
            fastnbt::nbt!({"id":"minecraft:emerald", "count":1_i32,
                "components":{"minecraft:custom_data":{"FluidProduct":932_i32}}})
        );
        assert!(
            book.empty_item(&fastnbt::nbt!({"id":"minecraft:stick","count":1_i32}))
                .is_none()
        );
        let mut unsupported = load();
        let fluid = unsupported
            .results
            .iter_mut()
            .find(|result| result.amount.is_some())
            .unwrap();
        fluid.components = Some(serde_json::json!({"test:unknown": 1}));
        assert!(EmptyingRecipe::parse(unsupported, &mut |_| vec![]).is_none());
        let plain: RawRecipe = serde_json::from_slice(include_bytes!(
            "../resources/data/create/recipe/emptying/honey_bottle.json"
        ))
        .unwrap();
        let plain = EmptyingRecipe::parse(plain, &mut |_| panic!("literal input")).unwrap();
        let book = RecipeBook {
            emptying: vec![plain],
            ..RecipeBook::default()
        };
        let bottle = fastnbt::nbt!({"id":"minecraft:honey_bottle", "count":1_i32,
            "components":{"minecraft:custom_data":{"FluidInput":925_i32}}});
        let (fluid, result) = book.empty_item(&bottle).unwrap();
        assert_eq!(fluid.id, "create:honey");
        assert_eq!(fluid.amount, 250);
        assert_eq!(
            result,
            fastnbt::nbt!({"id":"minecraft:glass_bottle","count":1_i32})
        );
    }
}
