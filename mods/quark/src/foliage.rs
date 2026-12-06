//! The released Ashen and Trumpet leaves, saplings, pots, and leaf carpets.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
    items,
};

use crate::{IDENTITY, module_enabled, potted_plants, vertical_planks};

pub(crate) struct Tree {
    pub path: &'static str,
    pub display: &'static str,
    pub module: &'static str,
    pub map_color: &'static str,
}

pub(crate) const TREES: [Tree; 6] = [
    Tree {
        path: "ancient",
        display: "Ashen",
        module: "ancient-wood.json",
        map_color: "plant",
    },
    blossom("blue_blossom", "Frosty Trumpet", "color_light_blue"),
    blossom("lavender_blossom", "Serene Trumpet", "color_pink"),
    blossom("orange_blossom", "Warm Trumpet", "terracotta_orange"),
    blossom("yellow_blossom", "Sunny Trumpet", "color_yellow"),
    blossom("red_blossom", "Fiery Trumpet", "color_red"),
];

const fn blossom(path: &'static str, display: &'static str, map_color: &'static str) -> Tree {
    Tree {
        path,
        display,
        module: "blossom-trees.json",
        map_color,
    }
}

pub(crate) fn enabled() -> impl Iterator<Item = &'static Tree> {
    TREES.iter().filter(|tree| module_enabled(tree.module))
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_potted_plant()?;
    content.require_glass_render()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let compost =
        items::require_compostability().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for tree in enabled() {
        let leaves = format!("{}_leaves", tree.path);
        let leaf_id = format!("quark:{leaves}");
        let leaf_model = format!("quark:block/{leaves}");
        let mut selectors = Vec::with_capacity(28);
        for distance in (1..=7).rev() {
            for persistent in [false, true] {
                for wet in [false, true] {
                    let properties =
                        format!("distance={distance},persistent={persistent},waterlogged={wet}");
                    let template = format!("minecraft:oak_leaves[{properties}]");
                    selectors.push((properties, template));
                }
            }
        }
        let states: Vec<_> = selectors
            .iter()
            .map(|(properties, physical)| State {
                properties,
                physical,
                model: &leaf_model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &[],
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id: &leaf_id,
                display_name: &format!("{} Leaves", tree.display),
                entity: "",
                item_model: &format!("quark:item/{leaves}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &leaf_id)?;
        content.set_block_material(
            reg,
            &leaf_id,
            &BlockMaterial {
                template: "minecraft:oak_leaves",
                hardness: None,
                map_color: Some(tree.map_color),
            },
        )?;
        physics.set(reg, &leaf_id, 0.2, 0.2, false, "minecraft:oak_leaves")?;
        fire.set(reg, &leaf_id, 30, 60, true, false)?;
        compost.register(reg, &leaf_id, 0.3)?;
        content.set_glass_render(reg, &leaf_id, false)?;

        let path = format!("{}_sapling", tree.path);
        let id = format!("quark:{path}");
        let model = format!("quark:block/{path}");
        let states = [
            ("stage=0", "minecraft:oak_sapling[stage=0]"),
            ("stage=1", "minecraft:oak_sapling[stage=1]"),
        ]
        .map(|(properties, physical)| State {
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
                display_name: &format!("{} Sapling", tree.display),
                entity: "",
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        compost.register(reg, &id, 0.3)?;
        vertical_planks::wood_fuel(reg, &id, 100)?;
        potted_plants::register_pot(
            content,
            reg,
            &path,
            &format!("Potted {} Sapling", tree.display),
            &id,
        )?;
    }
    Ok(())
}
