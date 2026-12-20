//! World fluids and filled buckets from Create 6.0.10's `AllFluids`.
use moddedmc_api::{RegistrationError, Registry, fluid_world};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::release_fluids::bucket_items::register(registry)?;
    for fluid in crate::release_fluids::RELEASE_FLUIDS {
        fluids.register(registry, fluid)?;
    }
    Ok(())
}
