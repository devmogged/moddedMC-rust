//! ManualApplicationRecipe for in-world block conversions.

use std::collections::HashMap;

use fastnbt::Value;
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
    let Some(recipe) = recipe_at(world, position, &recipes, context.item, || context.stack.read()) else {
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
    held_saved: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<&'a ItemApplication> {
    recipes.application(
        ingredient,
        held_saved,
        || {
            let mut state = [content::UNLOADED_STATE];
            if !world.read(&[position], &mut state) {
                return None;
            }
            CONTENT.get()?.block_item(state[0]).filter(|item| item != "minecraft:air")
        },
        default_block_item,
    )
}

fn default_block_item(id: &str) -> Option<Vec<u8>> {
    // The released testBlock constructs a count-one default item from the
    // actual placed block type. It never copies a block entity or drop data.
    fastnbt::to_bytes(&Value::Compound(HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
    ])))
    .ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placed_block_operand_is_one_default_item_and_not_block_entity_data() {
        let saved = default_block_item("minecraft:stone")
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
        assert_eq!(saved, Some(fastnbt::nbt!({"id":"minecraft:stone", "count":1i32})));
    }
}
