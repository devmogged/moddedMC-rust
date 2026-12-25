//! The banana peel block and its rigid floor support.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, CollisionBox, State, World, WorldExtension, placement},
};

pub const ID: &str = "alexsmobs:banana_peel";

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    content.require_state_shapes()?;
    content.require_extension(WorldExtension::SupportFaces)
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
                shape: &[],
            }],
        },
        None,
    )?;
    super::feeder::register_support_placement(reg, ID, false)?;
    // BlockBananaPeel keeps the narrow 4/16 outline separate from its full 9/16 collision.
    content.set_state_shapes(
        reg,
        ID,
        &[CollisionBox {
            min: [0., 0., 0.],
            max: [1., 9. / 16., 1.],
        }],
        &[CollisionBox {
            min: [2. / 16., 0., 2. / 16.],
            max: [14. / 16., 4. / 16., 14. / 16.],
        }],
        None,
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

fn supported(world: World<'_>, pos: Pos) -> Option<bool> {
    let floor = Pos {
        y: pos.y.checked_sub(1)?,
        ..pos
    };
    Some(placement::covers_rigid_top_rim(
        &world.support_face_shape(floor, 1)?,
    ))
}

pub(crate) fn place(world: World<'_>, pos: Pos, default: u32) -> Option<u32> {
    supported(world, pos)?.then_some(default)
}

pub(crate) fn update_shape(q: content::NeighborShape<'_>) -> Option<u32> {
    if q.direction == 0 && !supported(q.world, q.position)? {
        return content::require().ok()?.state("minecraft:air");
    }
    None
}

pub(crate) fn is_state(c: content::Content, id: u32) -> bool {
    use std::sync::OnceLock;
    static STATE: OnceLock<u32> = OnceLock::new();
    if let Some(state) = STATE.get() {
        return id == *state;
    }
    if let Some(state) = c.state(ID) {
        let _ = STATE.set(state);
        return id == state;
    }
    false
}
