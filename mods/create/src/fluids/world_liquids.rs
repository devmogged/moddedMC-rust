//! World fluids and filled buckets from Create 6.0.10's `AllFluids`.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    fluid_world::{self, NativeFluidDefinition, NativeFluidProperties},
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
    for (path, display_name, viscosity) in [
        ("honey", "Honey Bucket", 2000),
        ("chocolate", "Chocolate Bucket", 1500),
    ] {
        let source = format!("create:{path}");
        let bucket = format!("{source}_bucket");
        defaults.add_item(
            registry,
            &Item {
                id: &bucket,
                display_name,
                carrier: "minecraft:paper",
                model: &format!("create:item/{path}_bucket"),
            },
            &bucket_stack,
        )?;
        fluids.register(
            registry,
            NativeFluidDefinition {
                source: &source,
                flowing: &format!("create:flowing_{path}"),
                block: &source,
                bucket: &bucket,
                still_texture: &format!("create:fluid/{path}_still"),
                flow_texture: &format!("create:fluid/{path}_flow"),
                properties: NativeFluidProperties {
                    viscosity,
                    density: 1400,
                    blast_resistance: 100.0,
                    tint_rgb: 0xff_ffff,
                    tick_delay: 25,
                    level_decrease: 2,
                    slope_find_distance: 3,
                    source_conversion: false,
                },
            },
        )?;
    }
    Ok(())
}
