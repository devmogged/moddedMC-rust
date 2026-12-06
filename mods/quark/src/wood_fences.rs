//! WoodSetHandler's three connecting fences use native fence interaction and collision.
use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
};

use crate::{IDENTITY, module_enabled, vertical_planks};

const VARIANTS: [(&str, &str, &str, &str); 3] = [
    ("ancient", "Ashen", "ancient-wood.json", "terracotta_white"),
    ("azalea", "Azalea", "azalea-wood.json", "color_light_green"),
    ("blossom", "Trumpet", "blossom-trees.json", "color_red"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let selectors = std::array::from_fn::<_, 32, _>(|i| {
        let bit = |bit: usize| i & (1 << bit) != 0;
        let (north, east, south, west, wet) = (bit(0), bit(1), bit(2), bit(3), bit(4));
        let properties =
            format!("north={north},east={east},south={south},west={west},waterlogged={wet}");
        let physical = format!("minecraft:oak_fence[{properties}]");
        (properties, physical)
    });
    for (wood, display, module, color) in VARIANTS {
        if !module_enabled(module) {
            continue;
        }
        let path = format!("{wood}_fence");
        let id = format!("quark:{path}");
        let model = format!("quark:block/{path}_post");
        let states = selectors.each_ref().map(|(properties, physical)| State {
            properties,
            physical,
            model: &model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        });
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: &format!("{display} Fence"),
                entity: "",
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        content.set_multipart_model(reg, &id)?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template: "minecraft:oak_fence",
                hardness: None,
                map_color: Some(color),
            },
        )?;
        physics.set(reg, &id, 2.0, 3.0, false, "minecraft:oak_fence")?;
        fire.set(reg, &id, 0, 0, true, false)?;
        vertical_planks::wood_fuel(reg, &id, 300)?;
    }
    Ok(())
}
