//! JapanesePaletteModule's paper lanterns and connecting paper walls.

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, Content, ShapeBox, State},
};

use crate::{BlockSpec, IDENTITY, configure_block};

const LANTERN_SHAPE: [ShapeBox; 2] = [
    ShapeBox {
        min: [6, 0, 6],
        max: [10, 16, 10],
    },
    ShapeBox {
        min: [2, 2, 2],
        max: [14, 14, 14],
    },
];
const PAPER: BlockSpec = BlockSpec {
    path: "paper_lantern",
    display_name: "Paper Lantern",
    // Dry conduit supplies a non-full, normally movable light-15 state.
    // Its shape is replaced below by the two released collision boxes.
    physical: "minecraft:conduit[waterlogged=false]",
    material_template: "minecraft:oak_planks",
    sound_from: "minecraft:oak_planks",
    map_color: "snow",
    hardness: 1.5,
    blast_resistance: 1.5,
    tool_required: false,
    pillar: false,
};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, display_name) in [
        ("paper_lantern", "Paper Lantern"),
        ("paper_lantern_sakura", "Decorated Paper Lantern"),
    ] {
        let id = format!("quark:{path}");
        let model = format!("quark:block/{path}");
        let item_model = format!("quark:item/{path}");
        let states = [State {
            properties: "",
            physical: PAPER.physical,
            model: &model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &LANTERN_SHAPE,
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
        configure_block(content, physics, registry, &id, &PAPER)?;
    }
    for (path, display_name) in [
        ("paper_wall", "Paper Wall"),
        ("paper_wall_big", "Big Paper Wall"),
        ("paper_wall_sakura", "Decorated Paper Wall"),
    ] {
        let id = format!("quark:{path}");
        let post = format!("quark:block/{path}_post");
        let item_model = format!("quark:item/{path}");
        let variants: [(String, String); 32] = std::array::from_fn(|index| {
            let flag = |bit: usize| index & (1 << bit) != 0;
            let properties = format!(
                "east={},north={},south={},waterlogged={},west={}",
                flag(1),
                flag(0),
                flag(2),
                flag(4),
                flag(3)
            );
            let physical = format!("minecraft:glass_pane[{properties}]");
            (properties, physical)
        });
        let states = variants.each_ref().map(|(properties, physical)| State {
            properties,
            physical,
            model: "",
            // Shared pane display carrier: do not consume Create's three dedicated carriers.
            rotating_model: &post,
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        });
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
        configure_block(content, physics, registry, &id, &PAPER)?;
    }
    Ok(())
}
