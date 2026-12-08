use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    fluid_world::{self, NativeFluidDefinitionV2, NativeFluidProperties, NativeFluidPropertiesV2},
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
    for (path, label, density, emission) in [
        ("acid", "Acid Bucket", 1024, 7),
        ("purple_soda", "Purple Soda Bucket", 1000, 0),
    ] {
        let fluid = format!("alexscaves:{path}");
        let bucket = format!("{fluid}_bucket");
        crate::static_materials::register_item(
            defaults,
            registry,
            &format!("{path}_bucket"),
            label,
            fastnbt::nbt!({"minecraft:max_stack_size": 1i32}),
        )?;
        fluids.register(
            registry,
            NativeFluidDefinitionV2 {
                source: &fluid,
                flowing: &format!("{fluid}_flowing"),
                block: &fluid,
                bucket: &bucket,
                still_texture: &format!("alexscaves:block/{path}_still"),
                flow_texture: &format!("alexscaves:block/{path}_flowing"),
                properties: NativeFluidPropertiesV2 {
                    base: NativeFluidProperties {
                        density,
                        viscosity: density as u32,
                        ..NativeFluidProperties::default()
                    },
                    light_level: emission,
                    fall_distance_modifier: 0.5,
                    can_drown: true,
                    ..NativeFluidPropertiesV2::default()
                },
                placement: None,
            },
        )?;
        items.crafting_remainder(registry, &bucket, "minecraft:bucket")?;
    }
    reactions::register(registry)
}
