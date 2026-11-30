//! VerticalPlanksModule, using Zeta 1.1-41's VanillaWoods.ALL.
use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
};

use crate::IDENTITY;

const WOODS: [(&str, &str); 11] = [
    ("oak", "Oak"),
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
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (wood, name) in WOODS {
        let path = format!("vertical_{wood}_planks");
        let id = format!("quark:{path}");
        let display_name = format!("Vertical {name} Planks");
        let physical = format!("minecraft:{wood}_planks");
        let model = format!("quark:block/{path}");
        let item_model = format!("quark:item/{path}");
        let states = [State {
            properties: "",
            physical: &physical,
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
        // Quark copies the properties of the corresponding ordinary planks.
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: &physical,
                hardness: None,
                map_color: None,
            },
        )?;
    }
    Ok(())
}
