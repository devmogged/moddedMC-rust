//! Resolve one server recipe for a managed menu, with JEI's 3×3 alignment.
use super::{
    CRAFTING_RECIPE_IDS, DatapackManager, DynamicRecipe, GenericRecipe, RECIPES_CRAFTING,
    RecipeProvider, alternatives, crafting_recipe_identity, discovery_layout,
};

/// CraftingGridHelper.getCraftingIndex uses the bottom rows for a 3×2
/// recipe, centers a single row or column and keeps 2×2 at the top left.
fn slot(index: usize, width: usize, height: usize) -> usize {
    let row = usize::from(height == 1 || (width == 3 && height == 2)) + index / width;
    let column = usize::from(width == 1) + index % width;
    row * 3 + column
}

pub fn resolve(
    provider: &dyn RecipeProvider,
    manager: &DatapackManager,
    id: &str,
) -> Option<(String, [Vec<String>; 9])> {
    let blocked = provider.blocked_vanilla_recipes();
    let dynamic = provider.get_dynamic_recipes();
    let mut matches = RECIPES_CRAFTING
        .iter()
        .zip(CRAFTING_RECIPE_IDS)
        .filter_map(|(recipe, &key)| {
            (key == id && !blocked.as_ref().is_some_and(|ids| ids.contains(key)))
                .then_some(GenericRecipe::Vanilla(recipe))
        })
        .chain(dynamic.iter().filter_map(|recipe| match recipe {
            DynamicRecipe::Crafting(definition) if recipe.recipe_id() == Some(id) => {
                Some(GenericRecipe::Dynamic(definition))
            }
            _ => None,
        }));
    let recipe = matches.next()?;
    let layout = discovery_layout(recipe)?;
    // Generated vanilla recipes have a separate, stable matcher identity.
    let identity = crafting_recipe_identity(recipe)?;
    if matches.next().is_some() {
        return None;
    }
    let (width, height) = if layout.shaped {
        (usize::from(layout.width), usize::from(layout.height))
    } else {
        let size = match layout.ingredients.iter().flatten().count() {
            1 => 1,
            2..=4 => 2,
            _ => 3,
        };
        (size, size)
    };
    let mut cells = std::array::from_fn(|_| Vec::new());
    for (index, ingredient) in layout.ingredients.into_iter().enumerate() {
        let Some(ingredient) = ingredient else {
            continue;
        };
        let choices = alternatives(ingredient, Some(manager));
        if choices.is_empty() {
            return None;
        }
        cells[slot(index, width, height)] = choices;
    }
    cells
        .iter()
        .any(|cell| !cell.is_empty())
        .then_some((identity, cells))
}

#[cfg(test)]
mod tests {
    use super::slot;

    #[test]
    fn recipe_viewer_alignment_preserves_holes_and_shifts_wide_recipes() {
        let positions = |w, h| (0..w * h).map(|i| slot(i, w, h)).collect::<Vec<_>>();
        assert_eq!(positions(1, 1), [4]);
        assert_eq!(positions(1, 3), [1, 4, 7]);
        assert_eq!(positions(2, 1), [3, 4]);
        assert_eq!(positions(2, 2), [0, 1, 3, 4]);
        assert_eq!(positions(3, 2), [3, 4, 5, 6, 7, 8]);
    }
}
