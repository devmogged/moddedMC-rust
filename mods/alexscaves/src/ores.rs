use moddedmc_api::{RegistrationError, Registry, block_physics::BlockPhysics, content::Content};

use crate::galena::{Material, register_block, whole_block};

const COAL_ORE: &str = "alexscaves:coprolith_coal_ore";
const COAL_TEMPLATE: &str = "minecraft:coal_ore";

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_block(
        content,
        physics,
        registry,
        ("coprolith_coal_ore", "Coprolith Coal Ore"),
        &[whole_block("coprolith_coal_ore", COAL_TEMPLATE)],
        None,
        Material {
            template: COAL_TEMPLATE,
            hardness: 3.0,
            blast_resistance: 3.0,
            map_color: Some("stone"),
            sound_from: "minecraft:calcite",
            tool_required: true,
        },
    )?;
    content.set_block_entityless(registry, COAL_ORE)?;
    physics.set_mining_experience(registry, COAL_ORE, 0, 2)
}
