use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, fluid_world};

mod reactions;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crate::release_fluids::bucket_items::start()?;
    fluid_world::require_placement()?;
    reactions::require()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let fluids =
        fluid_world::require_placement().map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::release_fluids::bucket_items::register(registry)?;
    for fluid in crate::release_fluids::RELEASE_FLUIDS {
        fluids.register(registry, fluid)?;
    }
    reactions::register(registry)
}
