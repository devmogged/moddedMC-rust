use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, fluid_world};

mod reactions;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crate::release_fluids::start_bucket_items()?;
    fluid_world::require_placement()?;
    reactions::require()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crate::release_fluids::register_native_fluids(registry)?;
    reactions::register(registry)
}
