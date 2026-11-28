//! Create 6.0.10 sliding and folding door states and shapes.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, CollisionBox, Content, ShapeBox, State},
};

use crate::{collider::Collider, contraption::PaletteEntry, kinetics::offset};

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

fn family(id: &str) -> Option<&'static Family> {
    let path = id.strip_prefix("create:")?;
    DOORS.iter().find(|family| family.path == path)
}

pub fn is_door(id: &str) -> bool {
    family(id).is_some()
}

pub fn attaches_to(entry: &PaletteEntry, face: usize) -> bool {
    is_door(&entry.name)
        && (face == 1
            || face == 0
                && entry
                    .properties
                    .get("half")
                    .is_some_and(|half| half == "lower"))
}

pub fn counterpart(entry: &PaletteEntry, pos: Pos) -> Option<Pos> {
    let dy = match entry.properties.get("half")?.as_str() {
        "lower" => 1,
        "upper" => -1,
        _ => return None,
    };
    Some(offset(pos, [0, dy, 0]))
}

pub fn pair_position(entry: &PaletteEntry, pos: Pos) -> Option<Pos> {
    let clockwise = match entry.properties.get("facing")?.as_str() {
        "north" => [1, 0, 0],
        "east" => [0, 0, 1],
        "south" => [-1, 0, 0],
        "west" => [0, 0, -1],
        _ => return None,
    };
    let side = match entry.properties.get("hinge")?.as_str() {
        "left" => clockwise,
        "right" => clockwise.map(|component| -component),
        _ => return None,
    };
    Some(offset(pos, side))
}

pub fn is_pair(entry: &PaletteEntry, neighbor: &PaletteEntry) -> bool {
    entry.name == neighbor.name
        && entry.properties.get("half") == neighbor.properties.get("half")
        && entry.properties.get("hinge") != neighbor.properties.get("hinge")
        && entry.properties.get("facing") == neighbor.properties.get("facing")
        && entry.properties.get("open") == neighbor.properties.get("open")
}

pub fn set_moving_state(entry: &mut PaletteEntry, open: bool) {
    entry.properties.insert("open".into(), open.to_string());
    entry.properties.insert("visible".into(), "false".into());
}

pub fn display_state(entry: &PaletteEntry) -> Option<u32> {
    let mut display = entry.clone();
    display
        .properties
        .insert("visible".into(), (!is_open(entry)?).to_string());
    display.state()
}

pub fn is_open(entry: &PaletteEntry) -> Option<bool> {
    entry.properties.get("open")?.parse().ok()
}

pub fn collider(entry: &PaletteEntry) -> Option<Collider> {
    let family = family(&entry.name)?;
    let facing = entry.properties.get("facing")?;
    let direction = ["north", "east", "south", "west"]
        .iter()
        .position(|key| key == facing)?;
    let shape = if is_open(entry)? {
        opened_shape(
            direction,
            entry.properties.get("hinge")? == "right",
            family.folds,
        )
    } else {
        let (min, max) = match direction {
            0 => ([0, 0, 13], [16, 16, 16]),
            1 => ([0, 0, 0], [3, 16, 16]),
            2 => ([0, 0, 0], [16, 16, 3]),
            _ => ([13, 0, 0], [16, 16, 16]),
        };
        ShapeBox { min, max }
    };
    Some(Collider::from_shape(CollisionBox {
        min: shape.min.map(|coordinate| f64::from(coordinate) / 16.0),
        max: shape.max.map(|coordinate| f64::from(coordinate) / 16.0),
    }))
}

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
