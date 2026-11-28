//! Create 6.0.10 sliding and folding door states and shapes.

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, ShapeBox, State},
};

struct Family {
    path: &'static str,
    name: &'static str,
    map_color: &'static str,
    sound: &'static str,
    folds: bool,
}

const DOORS: [Family; 5] = [
    Family {
        path: "andesite_door",
        name: "Andesite Door",
        map_color: "stone",
        sound: "minecraft:stone",
        folds: true,
    },
    Family {
        path: "brass_door",
        name: "Brass Door",
        map_color: "terracotta_yellow",
        sound: "minecraft:stone",
        folds: false,
    },
    Family {
        path: "copper_door",
        name: "Copper Door",
        map_color: "color_orange",
        sound: "minecraft:stone",
        folds: true,
    },
    Family {
        path: "train_door",
        name: "Train Door",
        map_color: "terracotta_cyan",
        sound: "minecraft:netherite_block",
        folds: false,
    },
    Family {
        path: "framed_glass_door",
        name: "Framed Glass Door",
        map_color: "none",
        sound: "minecraft:glass",
        folds: false,
    },
];

fn opened_shape(facing: usize, right: bool, folds: bool) -> ShapeBox {
    // North-facing boxes from SlidingDoorShapes, rotated around the block center.
    let (mut x0, mut z0, mut x1, mut z1) = match (folds, right) {
        (false, false) => (-13, 13, 3, 16),
        (false, true) => (13, 13, 29, 16),
        (true, false) => (-3, 7, 3, 16),
        (true, true) => (13, 7, 19, 16),
    };
    for _ in 0..facing {
        (x0, z0, x1, z1) = (16 - z1, x0, 16 - z0, x1);
    }
    ShapeBox {
        min: [x0, 0, z0],
        max: [x1, 16, z1],
    }
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for family in DOORS {
        let path = family.path;
        let id = format!("create:{path}");
        let variants = std::array::from_fn::<_, 128, _>(|index| {
            let direction = index / 32;
            let facing = ["north", "east", "south", "west"][direction];
            let right = index & 16 != 0;
            let upper = index & 8 != 0;
            let open = index & 4 != 0;
            let powered = index & 2 != 0;
            let visible = index & 1 == 0;
            let half = if upper { "upper" } else { "lower" };
            let hinge = if right { "right" } else { "left" };
            let model_half = if upper { "top" } else { "bottom" };
            let rotation = ((direction as i16 + 3) * 90
                + if open || !visible {
                    if right { 270 } else { 90 }
                } else {
                    0
                })
                % 360;
            let physical =
                format!("facing={facing},half={half},hinge={hinge},open={open},powered={powered}");
            let props = format!("{physical},visible={visible}");
            let physical = format!("minecraft:iron_door[{physical}]");
            let model = format!("create:block/{path}/block_{model_half}");
            let shape = (open || !visible).then(|| opened_shape(direction, right, family.folds));
            (props, physical, model, rotation, shape)
        });
        let states = variants
            .each_ref()
            .map(|(props, physical, model, y, shape)| State {
                properties: props,
                physical,
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: shape.as_slice(),
            });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: family.name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:iron_door",
                hardness: None,
                map_color: Some(family.map_color),
            },
        )?;
        physics.set(registry, &id, 3.0, 6.0, true, family.sound)?;
    }
    Ok(())
}
