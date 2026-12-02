//! GlassShardModule: release item identities, dirty glass cube and pane.
use crate::{BlockSpec, IDENTITY, configure_block, register_pane};
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, Content, State},
    items::{Item, Items},
};

const SHARDS: [(&str, &str); 18] = [
    ("clear_shard", "Glass Shard"),
    ("dirty_shard", "Dirty Glass Shard"),
    ("white_shard", "White Glass Shard"),
    ("orange_shard", "Orange Glass Shard"),
    ("magenta_shard", "Magenta Glass Shard"),
    ("light_blue_shard", "Light Blue Glass Shard"),
    ("yellow_shard", "Yellow Glass Shard"),
    ("lime_shard", "Lime Glass Shard"),
    ("pink_shard", "Pink Glass Shard"),
    ("gray_shard", "Gray Glass Shard"),
    ("light_gray_shard", "Light Gray Glass Shard"),
    ("cyan_shard", "Cyan Glass Shard"),
    ("purple_shard", "Purple Glass Shard"),
    ("blue_shard", "Blue Glass Shard"),
    ("brown_shard", "Brown Glass Shard"),
    ("green_shard", "Green Glass Shard"),
    ("red_shard", "Red Glass Shard"),
    ("black_shard", "Black Glass Shard"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, display_name) in SHARDS {
        items.add_item(
            registry,
            &Item {
                id: &format!("quark:{path}"),
                display_name,
                carrier: "minecraft:amethyst_shard",
                model: &format!("quark:item/{path}"),
            },
        )?;
    }
    let spec = BlockSpec {
        path: "dirty_glass",
        display_name: "Dirty Glass",
        physical: "minecraft:glass",
        material_template: "minecraft:glass",
        sound_from: "minecraft:glass",
        map_color: "color_brown",
        hardness: 0.3,
        blast_resistance: 0.3,
        tool_required: false,
        pillar: false,
    };
    content.add_block(
        registry,
        &Block {
            id: "quark:dirty_glass",
            display_name: spec.display_name,
            entity: "",
            item_model: "quark:item/dirty_glass",
            states: &[State {
                properties: "",
                physical: spec.physical,
                model: "",
                rotating_model: "quark:block/dirty_glass",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &[],
            }],
        },
        None,
    )?;
    configure_block(content, physics, registry, "quark:dirty_glass", &spec)?;
    register_pane(
        content,
        physics,
        registry,
        "dirty_glass_pane",
        "Dirty Glass Pane",
        &spec,
    )
}
