//! JapanesePaletteModule's paper lanterns and connecting paper walls.

use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, Content, ShapeBox, State},
};

use crate::{BlockSpec, IDENTITY, configure_block, register_pane};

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
    if !crate::japanese_palette::paper_enabled() {
        return crate::japanese_palette::disable_items(
            registry,
            &[
                "quark:paper_lantern",
                "quark:paper_lantern_sakura",
                "quark:paper_wall",
                "quark:paper_wall_big",
                "quark:paper_wall_sakura",
            ],
        );
    }
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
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
        // PaperLanternBlock overrides Zeta's burn/spread rates; OldMaterials.wood ignites by lava.
        fire.set(registry, &id, 60, 30, true, false)?;
    }
    for (path, display_name) in [
        ("paper_wall", "Paper Wall"),
        ("paper_wall_big", "Big Paper Wall"),
        ("paper_wall_sakura", "Decorated Paper Wall"),
    ] {
        register_pane(content, physics, registry, path, display_name, &PAPER)?;
        // PaperWallBlock copies the parent material and overrides the same fire rates.
        fire.set(registry, &format!("quark:{path}"), 60, 30, true, false)?;
    }
    Ok(())
}
