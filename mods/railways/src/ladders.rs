//! End and rung Locometal ladders from the released palette catalog.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
    services::create_ladders::Ladders,
};

pub(super) static SERVICE: OnceLock<Ladders> = OnceLock::new();

pub(super) fn assisted_state(position: Pos) -> Option<u32> {
    SERVICE.get()?.assisted_state(position)
}

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(color, label, map_color) in super::palettes::COLORS {
        for (kind, title) in [("end", "End"), ("rung", "Rung")] {
            let path = if label.is_empty() {
                format!("locometal_{kind}_ladder")
            } else {
                format!("{color}_locometal_{kind}_ladder")
            };
            let id = format!("railways:{path}");
            let name = format!("{label} Locometal {title} Ladder");
            let model = format!("railways:block/palettes/{color}/{kind}_ladder");
            let states = State::vanilla_ladder_states(&model);
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name: name.trim_start(),
                    entity: "",
                    item_model: &format!("railways:item/{path}"),
                    states: &states,
                },
                Some(super::palettes::place),
            )?;
            content.set_block_material(
                registry,
                &id,
                &BlockMaterial {
                    template: "minecraft:ladder",
                    hardness: None,
                    map_color: Some(map_color),
                },
            )?;
            physics.set(registry, &id, 0.4, 0.4, true, "minecraft:copper_block")?;
        }
    }
    Ok(())
}
