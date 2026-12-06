use moddedmc_api::{
    RegistrationError, Registry,
    block_light::BlockLight,
    fluid_world::{self, NativeFluidDefinition, NativeFluidProperties},
    items::{self, Items},
};

pub(crate) fn register(
    light: BlockLight,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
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
            NativeFluidDefinition {
                source: &fluid,
                flowing: &format!("{fluid}_flowing"),
                block: &fluid,
                bucket: &bucket,
                still_texture: &format!("alexscaves:block/{path}_still"),
                flow_texture: &format!("alexscaves:block/{path}_flowing"),
                properties: NativeFluidProperties {
                    density,
                    viscosity: density as u32,
                    blast_resistance: 1.0,
                    ..NativeFluidProperties::default()
                },
            },
        )?;
        items.crafting_remainder(registry, &bucket, "minecraft:bucket")?;
        if emission != 0 {
            for level in 0..16 {
                light.set_emission(registry, &format!("{fluid}[level={level}]"), emission)?;
            }
        }
    }
    Ok(())
}
