//! Ink from Enchantment Industry 1.4.1.

use fastnbt::nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    fluid_world::{self, NativeFluidDefinition, NativeFluidProperties},
    items::{self, Item},
};

const INK: &str = "create_enchantment_industry:ink";
const FLOWING_INK: &str = "create_enchantment_industry:flowing_ink";
const BUCKET: &str = "create_enchantment_industry:ink_bucket";

pub(crate) fn is_ink(fluid: &str) -> bool {
    matches!(fluid, INK | FLOWING_INK)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    fluid_world::require_native()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let stack = fastnbt::to_bytes(&nbt!({
        "id": "minecraft:paper",
        "components": { "minecraft:max_stack_size": 1 },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: BUCKET,
            display_name: "Ink Bucket",
            carrier: "minecraft:paper",
            model: "create_enchantment_industry:item/ink_bucket",
        },
        &stack,
    )?;
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    fluids.register(
        registry,
        NativeFluidDefinition {
            source: INK,
            flowing: FLOWING_INK,
            block: INK,
            bucket: BUCKET,
            still_texture: "create_enchantment_industry:fluid/ink_still",
            flow_texture: "create_enchantment_industry:fluid/ink_flow",
            properties: NativeFluidProperties {
                viscosity: 1000,
                density: 1000,
                blast_resistance: 100.0,
                tint_rgb: 0xff_ffff,
                tick_delay: 25,
                level_decrease: 2,
                slope_find_distance: 4,
                source_conversion: false,
            },
        },
    )
}
