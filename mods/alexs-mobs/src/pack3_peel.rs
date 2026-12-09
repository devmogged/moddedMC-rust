//! The banana peel block and its rigid floor support.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, ContentEvent, Placement, ShapeBox, State, World, WorldExtension,
    },
};

pub const ID: &str = "alexsmobs:banana_peel";

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    content.require_extension(WorldExtension::FaceSturdy)?;
    content.require_extension(WorldExtension::Destroy)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Banana Peel",
            entity: "",
            item_model: "minecraft:block/yellow_carpet",
            states: &[State {
                properties: "",
                physical: "minecraft:short_grass",
                model: "minecraft:block/yellow_carpet",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                // shortcut: a single shape serves both outline and collision;
                // separate collision/support shapes and friction need native support.
                shape: &[ShapeBox {
                    min: [2, 0, 2],
                    max: [14, 4, 14],
                }],
            }],
        },
        Some(super::feeder::place),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:moss_carpet",
            hardness: Some(0.2),
            map_color: None,
        },
    )
}

fn supported(world: World<'_>, pos: Pos) -> bool {
    // shortcut: the host exposes full-face support, not the rigid subset.
    world.face_sturdy(
        Pos {
            y: pos.y - 1,
            ..pos
        },
        1,
    )
}

pub fn place(placement: Placement<'_>) -> Option<u32> {
    supported(placement.world, placement.position).then_some(placement.state)
}

pub fn check_support(world: World<'_>, events: &[ContentEvent]) {
    let Some(peel) = content::require()
        .ok()
        .and_then(|content| content.state(ID))
    else {
        return;
    };
    for event in events {
        if event.reason == content::UNLOADED || event.state != peel {
            continue;
        }
        let mut actual = [0];
        if world.read(&[event.position], &mut actual)
            && actual[0] == peel
            && !supported(world, event.position)
        {
            world.destroy(event.position, true);
        }
    }
}
