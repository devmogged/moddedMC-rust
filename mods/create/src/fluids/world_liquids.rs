//! World fluids and filled buckets from Create 6.0.10's `AllFluids`.
use moddedmc_api::{RegistrationError, Registry, fluid_world};

use crate::release_fluids::{RELEASE_FLUIDS, register_native_fluids};

/// The released `AllFluids.getLavaInteraction` compares a registered fluid
/// family, not a datapack tag. Share its material mapping with both pipe paths.
pub(super) fn lava_food_product(id: &str) -> Option<&'static str> {
    match RELEASE_FLUIDS
        .iter()
        .find(|fluid| id == fluid.source || id == fluid.flowing)?
        .source
    {
        "create:honey" => Some("create:limestone"),
        "create:chocolate" => Some("create:scoria"),
        _ => None,
    }
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    register_native_fluids(registry)?;
    if let Ok(reactions) = fluid_world::require_reaction_variants() {
        for fluid in RELEASE_FLUIDS {
            if let Some(flowing_product) = lava_food_product(fluid.source) {
                // Only resident Lava has the released world rule. If placed
                // second, the food liquid notifies the existing Lava cell.
                reactions.register(
                    registry,
                    "minecraft:lava",
                    fluid.source,
                    "minecraft:obsidian",
                    flowing_product,
                )?;
            }
        }
    }
    Ok(())
}
