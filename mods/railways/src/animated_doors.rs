//! The released Locometal folding and sliding door palettes.

use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{BlockMaterial, Content},
    services::create_doors::{Door, Doors},
};

pub(super) static SERVICE: OnceLock<Doors> = OnceLock::new();

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let doors = SERVICE.get().ok_or(RegistrationError::InvalidDefinition)?;
    for &(color, label, map_color) in super::palettes::COLORS {
        for (style, style_label, folding) in
            [("folding", "Folding", true), ("sliding", "Sliding", false)]
        {
            let path = if label.is_empty() {
                format!("{style}_locometal_door")
            } else {
                format!("{color}_{style}_locometal_door")
            };
            let id = format!("railways:{path}");
            doors.register(
                registry,
                &Door {
                    id: &id,
                    display_name: format!("{label} {style_label} Locometal Door").trim(),
                    block_models: &format!("railways:block/palettes/{color}/{style}_door/"),
                    item_model: &format!("railways:item/{path}"),
                    display_models: &format!("railways:moddedmc/parts/doors/{color}/{style}_door/"),
                    folding,
                },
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
    }
    Ok(())
}
