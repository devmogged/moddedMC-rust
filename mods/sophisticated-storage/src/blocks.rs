use moddedmc_api::{
    RegistrationError, Registry, block_physics,
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
};

use crate::API;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Barrel,
    Chest,
}

pub(crate) struct Storage {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) slots: usize,
    pub(crate) family: Family,
}

impl Storage {
    const fn new(id: &'static str, name: &'static str, slots: usize, family: Family) -> Self {
        Self {
            id,
            name,
            slots,
            family,
        }
    }
}

pub(crate) const STORAGE: &[Storage] = &[
    Storage::new("sophisticatedstorage:barrel", "Barrel", 27, Family::Barrel),
    Storage::new(
        "sophisticatedstorage:copper_barrel",
        "Copper Barrel",
        45,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:iron_barrel",
        "Iron Barrel",
        54,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:gold_barrel",
        "Gold Barrel",
        81,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_barrel",
        "Diamond Barrel",
        108,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_barrel",
        "Netherite Barrel",
        132,
        Family::Barrel,
    ),
    Storage::new("sophisticatedstorage:chest", "Chest", 27, Family::Chest),
    Storage::new(
        "sophisticatedstorage:copper_chest",
        "Copper Chest",
        45,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:iron_chest",
        "Iron Chest",
        54,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:gold_chest",
        "Gold Chest",
        81,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_chest",
        "Diamond Chest",
        108,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_chest",
        "Netherite Chest",
        132,
        Family::Chest,
    ),
];

const CHEST_SHAPE: &[ShapeBox] = &[ShapeBox {
    min: [1, 0, 1],
    max: [15, 14, 15],
}];
const CHEST_HARDNESS: f32 = 2.5;
const NETHERITE_EXPLOSION_RESISTANCE: f32 = 1200.0;

const HORIZONTAL: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];
const BARREL_FACES: [(&str, i16, i16); 6] = [
    ("north", 90, 0),
    ("east", 90, 90),
    ("south", 90, 180),
    ("west", 90, 270),
    ("up", 0, 0),
    ("down", 180, 0),
];

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for storage in STORAGE {
        let (template, model, shape) = match storage.family {
            Family::Barrel => ("minecraft:barrel", "minecraft:block/barrel", &[][..]),
            Family::Chest => (
                "minecraft:chest",
                "sophisticatedstorage:block/chest",
                CHEST_SHAPE,
            ),
        };
        let definitions: Vec<_> = match storage.family {
            Family::Barrel => BARREL_FACES
                .into_iter()
                .map(|(face, x, y)| {
                    (
                        format!("facing={face}"),
                        format!("minecraft:barrel[facing={face},open=false]"),
                        x,
                        y,
                    )
                })
                .collect(),
            Family::Chest => HORIZONTAL
                .into_iter()
                .flat_map(|(face, y)| {
                    [false, true].map(move |wet| {
                        let properties = chest_properties(face, wet);
                        let physical = format!("minecraft:chest[{properties}]");
                        (properties, physical, 0, y)
                    })
                })
                .collect(),
        };
        let states: Vec<_> = definitions
            .iter()
            .map(|(properties, physical, x, y)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: *x,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape,
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id: storage.id,
                display_name: storage.name,
                entity: storage.id,
                item_model: model,
                states: &states,
            },
            Some(place),
        )?;
        content.set_block_material(
            reg,
            storage.id,
            &BlockMaterial {
                template,
                hardness: None,
                map_color: None,
            },
        )?;
        if storage.id == "sophisticatedstorage:netherite_chest" {
            physics.set(
                reg,
                storage.id,
                CHEST_HARDNESS,
                NETHERITE_EXPLOSION_RESISTANCE,
                false,
                template,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn storage(state: u32) -> Option<&'static Storage> {
    let selector = API.get()?.content.describe_state(state)?;
    let id = selector.split('[').next()?;
    STORAGE.iter().find(|storage| storage.id == id)
}

fn chest_properties(face: &str, wet: bool) -> String {
    format!("facing={face},type=single,waterlogged={wet}")
}

fn place(p: Placement<'_>) -> Option<u32> {
    if !p.pitch.is_finite() || !p.yaw.is_finite() {
        return None;
    }
    let storage = storage(p.state)?;
    let properties = match storage.family {
        Family::Barrel => format!("facing={}", barrel_face(p.yaw, p.pitch)),
        Family::Chest => {
            let index = ((p.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
            let wet = p.world.fluid_id(p.position)?.as_str() == "minecraft:water";
            chest_properties(HORIZONTAL[index].0, wet)
        }
    };
    API.get()?
        .content
        .state(&format!("{}[{properties}]", storage.id))
}

fn barrel_face(yaw: f32, pitch: f32) -> &'static str {
    let (pitch, yaw) = (pitch.to_radians(), yaw.to_radians());
    let (x, y, z) = (
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    );
    // Point against the dominant axis of the player's look vector.
    if x.abs() > z.abs() && x.abs() > y.abs() {
        if x > 0.0 { "west" } else { "east" }
    } else if y.abs() > z.abs() {
        if y > 0.0 { "down" } else { "up" }
    } else if z > 0.0 {
        "north"
    } else {
        "south"
    }
}
