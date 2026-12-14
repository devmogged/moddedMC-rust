//! ManualApplicationRecipe for in-world block conversions.

use moddedmc_api::{
    Pos,
    content::{self, BlockUpdate, World},
    effects::SOUND_PLAYERS,
    interaction::{UseOnBlock, UseResult},
};

use crate::{
    CONTENT, EFFECTS,
    processing_recipes::{self, ItemApplication, RecipeBook},
};

pub fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.stack.count() == 0 || !context.player.is_some_and(|player| player.may_build()) {
        return UseResult::Pass;
    }
    let (world, position) = (context.world, context.position);
    let Some(recipes) = processing_recipes::current() else {
        return UseResult::Pass;
    };
    let Some(recipe) = recipe_at(world, position, &recipes, context.item) else {
        return UseResult::Pass;
    };
    if !apply(world, position, recipe) {
        return UseResult::Fail;
    }
    if !context.creative && !recipe.keep_held_item {
        context.stack.shrink(1);
    }
    if recipe.result == "create:brass_casing"
        && let Some(player) = context.player
        && let Ok(mobs) = moddedmc_api::mobs::require()
    {
        mobs.award_advancement(player, "create:brass_casing", "0");
    }
    UseResult::Success
}

pub fn recipe_at<'a>(
    world: World<'_>,
    position: Pos,
    recipes: &'a RecipeBook,
    ingredient: &str,
) -> Option<&'a ItemApplication> {
    let recipes = recipes.applications(ingredient);
    if recipes.is_empty() {
        return None;
    }
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[position], &mut state) {
        return None;
    }
    let item = CONTENT.get()?.block_item(state[0])?;
    recipes.iter().find(|recipe| recipe.matches(&item))
}

pub fn apply(world: World<'_>, position: Pos, recipe: &ItemApplication) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let Some(mut state) = content.state(&recipe.result) else {
        return false;
    };
    // ManualApplicationRecipe copies the shared axis onto flywheels and bound cardboard.
    if recipe.result == "create:bound_cardboard_block"
        || crate::flywheel::moving_model(&recipe.result).is_some()
    {
        let mut before = [content::UNLOADED_STATE];
        if world.read(&[position], &mut before)
            && let Some(description) = content.describe_state(before[0])
            && let Some((_, properties)) = description
                .strip_suffix(']')
                .and_then(|s| s.split_once('['))
            && let Some(axis) = properties
                .split(',')
                .find(|property| property.starts_with("axis="))
            && let Some(oriented) = content.state(&format!("{}[{axis}]", recipe.result))
        {
            state = oriented;
        }
    }
    if world.write(&[BlockUpdate {
        position,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [position.x, position.y, position.z].map(|axis| f64::from(axis) + 0.5),
            "minecraft:block.copper.break",
            SOUND_PLAYERS,
            1.0,
            1.45,
        );
    }
    true
}
