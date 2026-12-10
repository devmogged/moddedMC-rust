//! Read-only snapshots of the active fixed-input recipe catalog.

use moddedmc_api::abi::{RECIPE_CATALOG_OUTPUT_KEY, Sink, Str};
use pumpkin_core::data::datapack::DatapackManager;
use pumpkin_data::item::Item;
use pumpkin_data::recipes::{
    CRAFTING_RECIPE_IDS, CookingRecipeType, RECIPES_COOKING, RECIPES_CRAFTING,
};
use pumpkin_inventory::{
    crafting::recipe_provider::{GenericRecipe, IngredientRef, RecipeProvider},
    smithing_table_screen_handler::{SmithingDefinition, smithing_definitions},
};
use pumpkin_protocol::codec::recipe::{DynamicRecipe, OwnedCookingRecipeType};

use super::{alternatives, discovery_layout};

struct RecipeCatalog<'a> {
    out: Sink,
    datapacks: &'a DatapackManager,
}

impl RecipeCatalog<'_> {
    fn emit(&self, id: &str, kind: u8, shape: (u8, u8), cells: &[Option<IngredientRef<'_>>]) {
        let mut header = Vec::with_capacity(4 + id.len());
        header.extend_from_slice(&[kind, shape.0, shape.1, cells.len() as u8]);
        header.extend_from_slice(id.as_bytes());
        // SAFETY: the host calls the sink synchronously with borrowed bytes.
        unsafe { (self.out.put)(self.out.ctx, 0, Str::new(&header)) };
        for (index, cell) in cells.iter().enumerate() {
            let key = index as u64 + 1;
            if let Some(ingredient) = cell {
                let mut items = alternatives(*ingredient, Some(self.datapacks));
                items.sort_unstable();
                for item in items {
                    // SAFETY: the item string is borrowed for this call.
                    unsafe { (self.out.put)(self.out.ctx, key, Str::from(item.as_str())) };
                }
            } else {
                // SAFETY: an empty value marks an empty cell.
                unsafe { (self.out.put)(self.out.ctx, key, Str::EMPTY) };
            }
        }
    }

    fn crafting(&self, id: &str, recipe: GenericRecipe<'_>) {
        if let Some(mut layout) = discovery_layout(recipe) {
            let shape = if layout.shaped {
                (layout.width, layout.height)
            } else {
                layout.ingredients.retain(Option::is_some);
                (0, 0)
            };
            self.emit(id, 0, shape, &layout.ingredients);
            let output = Item::from_registry_key(layout.output).map(Item::identifier);
            if let Some(output) = output {
                // SAFETY: the output ID is borrowed for this synchronous sink call.
                unsafe {
                    (self.out.put)(
                        self.out.ctx,
                        RECIPE_CATALOG_OUTPUT_KEY,
                        Str::from(output.as_ref()),
                    );
                }
            }
        } else {
            self.emit(id, 0, (0, 0), &[]);
        }
    }
}

pub(super) unsafe extern "C" fn recipe_catalog(out: Sink) -> bool {
    let Some(server) = crate::native::SERVER.get() else {
        return false;
    };
    let provider = server.recipe_manager.as_ref();
    let revision = provider.recipe_revision();
    let datapack_generation = server.datapack_manager.generation();
    let blocked = provider.blocked_vanilla_recipes();
    let allowed = |id: &str| !blocked.as_ref().is_some_and(|ids| ids.contains(id));
    let dynamic = provider.get_dynamic_recipes();
    let catalog = RecipeCatalog {
        out,
        datapacks: &server.datapack_manager,
    };
    for (recipe, &id) in RECIPES_CRAFTING.iter().zip(CRAFTING_RECIPE_IDS) {
        if allowed(id) {
            catalog.crafting(id, GenericRecipe::Vanilla(recipe));
        }
    }
    for recipe in RECIPES_COOKING {
        let (kind, recipe) = match recipe {
            CookingRecipeType::Smelting(recipe) => (1, recipe),
            CookingRecipeType::Blasting(recipe) => (2, recipe),
            CookingRecipeType::Smoking(recipe) => (3, recipe),
            CookingRecipeType::CampfireCooking(_) => continue,
        };
        if allowed(recipe.recipe_id) {
            catalog.emit(
                recipe.recipe_id,
                kind,
                (0, 0),
                &[Some(IngredientRef::Vanilla(&recipe.ingredient))],
            );
        }
    }
    for definition in smithing_definitions(&dynamic) {
        let id = definition.id();
        if !matches!(
            definition,
            SmithingDefinition::VanillaTransform(_) | SmithingDefinition::VanillaTrim(_)
        ) || allowed(&id)
        {
            catalog.emit(&id, 4, (0, 0), &definition.ingredients().map(Some));
        }
    }
    for recipe in dynamic.iter() {
        match recipe {
            DynamicRecipe::Crafting(crafting) => {
                if let Some(id) = recipe.recipe_id() {
                    catalog.crafting(id, GenericRecipe::Dynamic(crafting));
                }
            }
            DynamicRecipe::SpecialCrafting(recipe) => {
                catalog.emit(&recipe.recipe_id, 0, (0, 0), &[]);
            }
            DynamicRecipe::Cooking(cooking) => {
                let (kind, recipe) = match cooking {
                    OwnedCookingRecipeType::Smelting(recipe) => (1, recipe),
                    OwnedCookingRecipeType::Blasting(recipe) => (2, recipe),
                    OwnedCookingRecipeType::Smoking(recipe) => (3, recipe),
                    OwnedCookingRecipeType::CampfireCooking(_) => continue,
                };
                catalog.emit(
                    &recipe.recipe_id,
                    kind,
                    (0, 0),
                    &[Some(IngredientRef::Dynamic(&recipe.ingredient))],
                );
            }
            _ => {}
        }
    }
    provider.recipe_revision() == revision
        && server.datapack_manager.generation() == datapack_generation
}
