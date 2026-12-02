//! FramedGlassModule full blocks and panes, with the original clear and sixteen dyed models.
use crate::{BlockSpec, IDENTITY, configure_block, register_pane};
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, Content, State},
};

const VARIANTS: [(&str, &str); 17] = [
    ("framed_glass", "Framed Glass"),
    ("white_framed_glass", "White Framed Glass"),
    ("orange_framed_glass", "Orange Framed Glass"),
    ("magenta_framed_glass", "Magenta Framed Glass"),
    ("light_blue_framed_glass", "Light Blue Framed Glass"),
    ("yellow_framed_glass", "Yellow Framed Glass"),
    ("lime_framed_glass", "Lime Framed Glass"),
    ("pink_framed_glass", "Pink Framed Glass"),
    ("gray_framed_glass", "Gray Framed Glass"),
    ("light_gray_framed_glass", "Light Gray Framed Glass"),
    ("cyan_framed_glass", "Cyan Framed Glass"),
    ("purple_framed_glass", "Purple Framed Glass"),
    ("blue_framed_glass", "Blue Framed Glass"),
    ("brown_framed_glass", "Brown Framed Glass"),
    ("green_framed_glass", "Green Framed Glass"),
    ("red_framed_glass", "Red Framed Glass"),
    ("black_framed_glass", "Black Framed Glass"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, display_name) in VARIANTS {
        let spec = BlockSpec {
            path,
            display_name,
            physical: "minecraft:glass",
            material_template: "minecraft:glass",
            sound_from: "minecraft:glass",
            map_color: "none",
            hardness: 3.0,
            blast_resistance: 10.0,
            tool_required: false,
            pillar: false,
        };
        let id = format!("quark:{path}");
        let model = format!("quark:block/{path}");
        let item_model = format!("quark:item/{path}");
        // As with Create windows, use a display model rather than an opaque
        // note-block model. Exact per-face culling remains a client capability.
        let states = [State {
            properties: "",
            physical: spec.physical,
            model: "",
            rotating_model: &model,
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        }];
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name,
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            None,
        )?;
        configure_block(content, physics, registry, &id, &spec)?;
        register_pane(
            content,
            physics,
            registry,
            &format!("{path}_pane"),
            &format!("{display_name} Pane"),
            &spec,
        )?;
    }
    Ok(())
}
