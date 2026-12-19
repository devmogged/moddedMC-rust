//! Stock-only lowering of Create 6.0.10 PotionMixingRecipes.
use fastnbt::Value;
use moddedmc_api::{brewing, content::World};
use serde::{Deserialize, Serialize};

use crate::{
    basin::Basin, basin_inventory::BasinStack, fluids::potion_container,
    processing_recipes::allow_brewing_in_mixer,
};

const BATCH_MB: u32 = 1_000;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Brew {
    input: Value,
    reagent: Value,
    output: Value,
}

impl Brew {
    pub(super) fn find(world: World<'_>, basin: &Basin) -> Option<Self> {
        if !allow_brewing_in_mixer() {
            return None;
        }
        let inputs: Vec<_> = basin
            .brewing_fluids()?
            .iter()
            .filter_map(potion_container::plain_brewing_input)
            .collect();
        // The released Mixer visits the Basin's unsided item slots in order.
        for reagent in basin.stacks() {
            let mut reagent = reagent.clone();
            reagent.amount = 1;
            let reagent = reagent.nbt();
            for input in &inputs {
                let Some(output) = preview(world, input, &reagent) else {
                    continue;
                };
                let quote = Self {
                    input: input.clone(),
                    reagent: reagent.clone(),
                    output,
                };
                if quote.stage(basin, true).is_some() {
                    return Some(quote);
                }
            }
        }
        None
    }

    pub(super) fn apply(&self, world: World<'_>, basin: &Basin) -> Option<Basin> {
        if !allow_brewing_in_mixer()
            || preview(world, &self.input, &self.reagent).as_ref() != Some(&self.output)
        {
            return None;
        }
        self.stage(basin, false)
    }

    fn stage(&self, basin: &Basin, filter_result: bool) -> Option<Basin> {
        let input = potion_container::plain_brewing_fluid(&self.input)?;
        let mut output = potion_container::plain_brewing_fluid(&self.output)?;
        let reagent = BasinStack::from_nbt(&self.reagent)?;
        output.amount = BATCH_MB;
        // The release lowers brewing into a fluid-only Basin recipe. Its plate
        // selects the brewed fluid when admitting the recipe, not the water input.
        if filter_result && !basin.recipe_filter.matches_fluid(&output) {
            return None;
        }
        let mut staged = basin.clone();
        staged.take_matching_stack(|item| item.same_item(&reagent))?;
        (staged.consume_fluid(|fluid| fluid.same_fluid_same_components(&input), BATCH_MB)
            && staged.put_fluid_result(&output))
        .then_some(staged)
    }
}

fn preview(world: World<'_>, input: &Value, reagent: &Value) -> Option<Value> {
    let input = fastnbt::to_bytes(input).ok()?;
    let reagent = fastnbt::to_bytes(reagent).ok()?;
    let result = brewing::require_matching()
        .ok()?
        .vanilla_result(world, &input, &reagent)?;
    let result: Value = fastnbt::from_bytes(&result).ok()?;
    // The server returned an actual stock potion. Check the supported container
    // kinds through the same canonical conversion used by the Item Drain.
    let fluid = potion_container::plain_brewing_fluid(&result)?;
    potion_container::plain_brewing_input(&fluid)
}
