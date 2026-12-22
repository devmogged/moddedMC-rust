//! World fluids and filled buckets from Create 6.0.10's `AllFluids`.
use moddedmc_api::{RegistrationError, Registry, fluid_world};

use crate::release_fluids::{RELEASE_FLUIDS, register_bucket_items};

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
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    register_bucket_items(registry)?;
    for fluid in RELEASE_FLUIDS {
        fluids.register(registry, fluid)?;
    }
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
