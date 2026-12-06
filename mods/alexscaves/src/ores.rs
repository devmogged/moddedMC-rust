use moddedmc_api::{RegistrationError, Registry, block_physics::BlockPhysics, content::Content};

use crate::galena::{Material, register_block, whole_block};

struct Ore {
    path: &'static str,
    name: &'static str,
    material: Material,
    max_experience: u16,
}

const ORES: [Ore; 2] = [
    Ore {
        path: "coprolith_coal_ore",
        name: "Coprolith Coal Ore",
        material: Material {
            template: "minecraft:coal_ore",
            hardness: 3.0,
            blast_resistance: 3.0,
            map_color: Some("stone"),
            sound_from: "minecraft:calcite",
            tool_required: true,
        },
        max_experience: 2,
    },
    Ore {
        path: "radrock_uranium_ore",
        name: "Radrock Uranium Ore",
        material: Material {
            template: "minecraft:stone",
            hardness: 5.0,
            blast_resistance: 11.0,
            map_color: Some("color_green"),
            sound_from: "minecraft:tuff",
            tool_required: true,
        },
        max_experience: 1,
    },
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for ore in ORES {
        let id = format!("alexscaves:{}", ore.path);
        register_block(
            content,
            physics,
            registry,
            (ore.path, ore.name),
            &[whole_block(ore.path, ore.material.template)],
            None,
            ore.material,
        )?;
        content.set_block_entityless(registry, &id)?;
        physics.set_mining_experience(registry, &id, 0, ore.max_experience)?;
    }
    Ok(())
}
