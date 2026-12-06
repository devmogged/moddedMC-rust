//! Locometal flywheel materials from Steam 'n' Rails.

use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{BlockMaterial, Content},
    services::create_flywheels::Flywheels,
};

pub(super) static SERVICE: OnceLock<Flywheels> = OnceLock::new();

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let flywheels = SERVICE.get().ok_or(RegistrationError::InvalidDefinition)?;
    for &(color, label, map_color) in super::palettes::COLORS {
        let id = if label.is_empty() {
            "railways:locometal_flywheel".to_owned()
        } else {
            format!("railways:{color}_locometal_flywheel")
        };
        flywheels.register(
            registry,
            &id,
            format!("{label} Locometal Flywheel").trim(),
            &format!("railways:block/palettes/flywheel/{color}/block"),
            &format!("railways:moddedmc/parts/flywheels/{color}"),
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:gold_block",
                hardness: None,
                map_color: Some(map_color),
            },
        )?;
        physics.set(registry, &id, 3.0, 6.0, true, "minecraft:netherite_block")?;
    }
    Ok(())
}
