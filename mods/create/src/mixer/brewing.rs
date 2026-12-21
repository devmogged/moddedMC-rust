//! Heated stock and registered potion recipes from Create 6.0.10 PotionMixingRecipes.
use fastnbt::Value;
use moddedmc_api::{brewing, content::World};
use serde::{Deserialize, Serialize};

use crate::{
    basin::Basin, basin_heat::Heat, basin_inventory::BasinStack, fluids::potion_container,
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
    pub(super) fn find(world: World<'_>, basin: &Basin, heat: Heat) -> Option<Self> {
        if !heat.allows(Heat::Heated) || !allow_brewing_in_mixer() {
            return None;
        }
        let inputs: Vec<_> = basin
            .brewing_fluids()?
            .iter()
            .filter_map(potion_container::brewing_input)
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

    pub(super) fn apply(&self, world: World<'_>, basin: &Basin, heat: Heat) -> Option<Basin> {
        if !heat.allows(Heat::Heated)
            || !allow_brewing_in_mixer()
            || preview(world, &self.input, &self.reagent).as_ref() != Some(&self.output)
        {
            return None;
        }
        self.stage(basin, false)
    }

    fn stage(&self, basin: &Basin, filter_result: bool) -> Option<Basin> {
        let input = potion_container::brewing_fluid(&self.input)?;
        let mut output = potion_container::brewing_fluid(&self.output)?;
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
    let plain = potion_container::is_plain_vanilla_brew(input);
    let input = fastnbt::to_bytes(input).ok()?;
    let reagent = fastnbt::to_bytes(reagent).ok()?;
    // Stock Create makes recipe inputs from plain potion holders. A custom
    // payload must match an explicitly registered recipe, never a stripped
    // stock input. Among eligible recipes vanilla stays first.
    let stock = || {
        if !plain {
            return None;
        }
        brewing::require_matching()
            .ok()?
            .vanilla_result(world, &input, &reagent)
    };
    let result = stock().or_else(|| {
        brewing::require_registered()
            .ok()?
            .result(world, &input, &reagent)
    })?;
    let result: Value = fastnbt::from_bytes(&result).ok()?;
    // An add-on can register arbitrary stand results, but the Mixer may only
    // expose results representable as a supported portable potion fluid.
    let fluid = potion_container::brewing_fluid(&result)?;
    potion_container::brewing_input(&fluid)
}
