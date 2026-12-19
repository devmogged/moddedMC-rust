use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, fluid_world,
    items::{self, Items},
};

mod reactions;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    fluid_world::require_placement()?;
    reactions::require()
}

pub(crate) fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let fluids =
        fluid_world::require_placement().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (fluid, bucket_path, _, label) in crate::release_fluids::RELEASE_FLUIDS {
        let bucket = fluid.bucket;
        crate::static_materials::register_item(
            defaults,
            registry,
            bucket_path,
            label,
            fastnbt::nbt!({"minecraft:max_stack_size": 1i32}),
        )?;
        fluids.register(registry, fluid)?;
        items.crafting_remainder(registry, bucket, "minecraft:bucket")?;
    }
    reactions::register(registry)
}
