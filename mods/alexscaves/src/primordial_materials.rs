use fastnbt::nbt;
use moddedmc_api::{RegistrationError, Registry, items};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name, components) in [
        (
            "tectonic_shard",
            "Tectonic Shard",
            nbt!({
                "minecraft:damage_resistant": { "types": "#minecraft:is_fire" },
                "minecraft:custom_name": {
                    "text": "Tectonic Shard",
                    "color": "dark_red",
                    "italic": 0i8,
                },
            }),
        ),
        ("dinosaur_pottery_sherd", "Dinosaur Pottery Sherd", nbt!({})),
        (
            "footprint_pottery_sherd",
            "Footprint Pottery Sherd",
            nbt!({}),
        ),
    ] {
        crate::static_materials::register_item(defaults, registry, path, name, components)?;
    }
    Ok(())
}
