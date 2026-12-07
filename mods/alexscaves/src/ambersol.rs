use moddedmc_api::{
    RegistrationError, Registry, block_light::BlockLight, block_physics::BlockPhysics,
    content::Content,
};

use crate::galena::{Material, register_block, whole_block};

const AMBERSOL: &str = "alexscaves:ambersol";
const LIGHT: &str = "alexscaves:ambersol_light";
const EMISSION: u8 = 15;

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_block(
        content,
        physics,
        registry,
        ("ambersol", "Ambersol"),
        &[whole_block("ambersol", "minecraft:stone")],
        None,
        Material {
            template: "minecraft:stone",
            hardness: 3.0,
            blast_resistance: 10.0,
            map_color: Some("color_yellow"),
            sound_from: "minecraft:amethyst_block",
            tool_required: true,
        },
    )?;
    light.set_emission(registry, AMBERSOL, EMISSION)?;

    let variants = [false, true].map(|waterlogged| {
        let properties = format!("waterlogged={waterlogged}");
        whole_block(
            "ambersol_light",
            &format!("minecraft:light[level={EMISSION},{properties}]"),
        )
        .with_properties(properties)
    });
    register_block(
        content,
        physics,
        registry,
        ("ambersol_light", "Ambersol Light"),
        &variants,
        None,
        Material {
            template: "minecraft:light",
            hardness: -1.0,
            blast_resistance: 3_600_000.8,
            map_color: None,
            sound_from: "minecraft:stone",
            tool_required: false,
        },
    )?;
    content.set_block_itemless(registry, LIGHT, None)?;
    content.set_block_entityless(registry, LIGHT)?;
    for waterlogged in [false, true] {
        light.set_emission(
            registry,
            &format!("{LIGHT}[waterlogged={waterlogged}]"),
            EMISSION,
        )?;
    }
    Ok(())
}
