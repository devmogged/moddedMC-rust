//! The banana peel block and its rigid floor support.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, CollisionBox, ContentEvent, Placement, State, World,
        WorldExtension,
    },
};

pub const ID: &str = "alexsmobs:banana_peel";

// The 1.22.9 BlockBananaPeel uses full-width, 9/16-high collision
// and a separate inset, 4/16-high selection outline.
const COLLISION: [CollisionBox; 1] = [CollisionBox {
    min: [0., 0., 0.],
    max: [1., 9. / 16., 1.],
}];
const OUTLINE: [CollisionBox; 1] = [CollisionBox {
    min: [2. / 16., 0., 2. / 16.],
    max: [14. / 16., 4. / 16., 14. / 16.],
}];

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    content.require_state_shapes()?;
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
                shape: &[],
            }],
        },
        Some(super::feeder::place),
    )?;
    content.set_state_shapes(reg, ID, &COLLISION, &OUTLINE, None)?;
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

#[cfg(test)]
mod tests {
    use super::{COLLISION, OUTLINE};

    #[test]
    fn peel_collision_and_selection_use_distinct_release_geometry() {
        assert_eq!(COLLISION[0].min, [0., 0., 0.]);
        assert_eq!(COLLISION[0].max, [1., 0.5625, 1.]);
        assert_eq!(OUTLINE[0].min, [0.125, 0., 0.125]);
        assert_eq!(OUTLINE[0].max, [0.875, 0.25, 0.875]);
    }
}
