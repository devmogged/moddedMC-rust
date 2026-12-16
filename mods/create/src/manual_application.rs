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
    let Some(default) = content.state(&recipe.result) else {
        return false;
    };
    let mut before = [content::UNLOADED_STATE];
    if !world.read(&[position], &mut before) {
        return false;
    }
    // ManualApplicationRecipe.transformBlock calls BlockHelper.copyProperties.
    let state = content
        .describe_state(default)
        .zip(content.describe_state(before[0]))
        .and_then(|(target, source)| copy_properties(&source, &target))
        .and_then(|selector| content.state(&selector))
        .unwrap_or(default);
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

fn copy_properties(source: &str, target: &str) -> Option<String> {
    let (_, old) = source.strip_suffix(']')?.split_once('[')?;
    let (block, defaults) = target.strip_suffix(']')?.split_once('[')?;
    let fields = defaults
        .split(',')
        .map(|default| {
            let name = default.split_once('=')?.0;
            Some(
                old.split(',')
                    .find(|field| field.split_once('=').is_some_and(|(key, _)| key == name))
                    .unwrap_or(default),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("{block}[{}]", fields.join(",")))
}
