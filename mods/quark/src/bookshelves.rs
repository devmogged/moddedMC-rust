//! VariantBookshelvesModule: vanilla colors and Quark woodsets.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
};

use crate::{IDENTITY, module_enabled, vertical_planks};

const WOODS: [(&str, &str); 10] = [
    ("spruce", "Spruce"),
    ("birch", "Birch"),
    ("jungle", "Jungle"),
    ("acacia", "Acacia"),
    ("dark_oak", "Dark Oak"),
    ("crimson", "Crimson"),
    ("warped", "Warped"),
    ("mangrove", "Mangrove"),
    ("bamboo", "Bamboo"),
    ("cherry", "Cherry"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if module_enabled("variant-bookshelves.json") {
        for (wood, name) in WOODS {
            register_one(
                content,
                physics,
                registry,
                wood,
                name,
                &format!("minecraft:{wood}_planks"),
            )?;
        }
    }
    Ok(())
}

pub(crate) fn register_woodset(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    wood: &str,
    name: &str,
) -> Result<(), RegistrationError> {
    register_one(
        content,
        physics,
        registry,
        wood,
        name,
        "minecraft:oak_planks",
    )?;
    vertical_planks::wood_properties(registry, &format!("quark:{wood}_bookshelf"), 300)
}

fn register_one(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    wood: &str,
    name: &str,
    physical: &str,
) -> Result<(), RegistrationError> {
    let path = format!("{wood}_bookshelf");
    let id = format!("quark:{path}");
    let display_name = format!("{name} Bookshelf");
    let model = format!("quark:block/{path}");
    let item_model = format!("quark:item/{path}");
    let states = [State {
        properties: "",
        // Nether variants must inherit non-burnable physical states.
        physical,
        model: &model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    }];
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &display_name,
            entity: "",
            item_model: &item_model,
            states: &states,
        },
        None,
    )?;
    content.set_block_material(
        registry,
        &id,
        &BlockMaterial {
            template: physical,
            hardness: Some(1.5),
            map_color: Some("wood"),
        },
    )?;
    physics.set(registry, &id, 1.5, 1.5, false, physical)
}
