//! World fluids and filled buckets from Create 6.0.10's `AllFluids`.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry, fluid_world,
    items::{self, Item},
};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let bucket_stack = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (fluid, _, model, display_name) in crate::release_fluids::RELEASE_FLUIDS {
        defaults.add_item(
            registry,
            &Item {
                id: fluid.bucket,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &bucket_stack,
        )?;
        fluids.register(registry, fluid)?;
    }
    Ok(())
}
