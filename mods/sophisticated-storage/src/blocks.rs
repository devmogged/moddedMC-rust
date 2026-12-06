use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::{self, StatePredicates},
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
};

use crate::{API, shulkers, wood};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Barrel,
    Chest,
    Shulker,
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
    Storage::new(
        "sophisticatedstorage:shulker_box",
        "Shulker Box",
        27,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:copper_shulker_box",
        "Copper Shulker Box",
        45,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:iron_shulker_box",
        "Iron Shulker Box",
        54,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:gold_shulker_box",
        "Gold Shulker Box",
        81,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_shulker_box",
        "Diamond Shulker Box",
        108,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_shulker_box",
        "Netherite Shulker Box",
        132,
        Family::Shulker,
    ),
];

pub(crate) const CHEST_SHAPE: &[ShapeBox] = &[ShapeBox {
    min: [1, 0, 1],
    max: [15, 14, 15],
}];
const CHEST_HARDNESS: f32 = 2.5;
const NETHERITE_EXPLOSION_RESISTANCE: f32 = 1200.0;

const HORIZONTAL: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];
pub(crate) const FACES: [(&str, i16, i16); 6] = [
    ("down", 180, 0),
    ("up", 0, 0),
    ("north", 90, 0),
    ("south", 90, 180),
    ("west", 90, 270),
    ("east", 90, 90),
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
            Family::Shulker => (
                "minecraft:shulker_box",
                "sophisticatedstorage:block/shulker_box",
                &[][..],
            ),
        };
        let definitions: Vec<_> = match storage.family {
            Family::Barrel | Family::Shulker => if storage.family == Family::Barrel {
                [2, 5, 3, 4, 1, 0].map(|index| FACES[index])
            } else {
                FACES
            }
            .into_iter()
            .map(|(face, x, y)| {
                let physical = if storage.family == Family::Barrel {
                    format!("{template}[facing={face},open=false]")
                } else {
                    format!("{template}[facing={face}]")
                };
                (format!("facing={face}"), physical, x, y)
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
        let mut variants: Vec<_> = match storage.family {
            Family::Shulker => shulkers::COLORS
                .iter()
                .flat_map(|color| {
                    FACES.map(|(face, x, y)| {
                        (
                            format!("color={color},facing={face}"),
                            format!("minecraft:{color}_shulker_box[facing={face}]"),
                            format!("sophisticatedstorage:block/{color}_shulker_box"),
                            x,
                            y,
                        )
                    })
                })
                .collect(),
            _ => wood::TYPES
                .iter()
                .flat_map(|wood| {
                    definitions.iter().map(move |(properties, physical, x, y)| {
                        (
                            format!("{properties},wood={wood}"),
                            physical.clone(),
                            format!(
                                "sophisticatedstorage:block/{wood}_{}",
                                wood::family(storage.family)
                            ),
                            *x,
                            *y,
                        )
                    })
                })
                .collect(),
        };
        if storage.family == Family::Barrel {
            variants.extend(
                std::iter::once(None)
                    .chain(wood::TYPES.iter().copied().map(Some))
                    .flat_map(|wood| {
                        definitions.iter().map(move |(properties, physical, x, y)| {
                            let properties = match wood {
                                Some(wood) => format!("{properties},flat_top=true,wood={wood}"),
                                None => format!("{properties},flat_top=true"),
                            };
                            (
                                properties,
                                physical.clone(),
                                format!(
                                    "sophisticatedstorage:block/{}_flat_barrel",
                                    wood.unwrap_or("spruce")
                                ),
                                *x,
                                *y,
                            )
                        })
                    }),
            );
        }
        let mut states: Vec<_> = definitions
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
        states.extend(
            variants
                .iter()
                .map(|(properties, physical, model, x, y)| State {
                    properties,
                    physical,
                    model,
                    rotating_model: "",
                    x: *x,
                    y: *y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape,
                }),
        );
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
        if storage.family == Family::Barrel {
            for state in &states {
                physics.set_state_predicates(
                    reg,
                    &format!("{}[{}]", storage.id, state.properties),
                    StatePredicates {
                        conductor: Some(state.properties.contains("flat_top=true")),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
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
        if storage.family == Family::Shulker {
            shulkers::set_item_defaults(reg, storage)?;
            if storage.id == "sophisticatedstorage:netherite_shulker_box" {
                physics.set(
                    reg,
                    storage.id,
                    2.0,
                    NETHERITE_EXPLOSION_RESISTANCE,
                    false,
                    template,
                )?;
            }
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
        Family::Shulker => {
            // The placement hook reports the face toward the supporting block.
            format!("facing={}", FACES.get(usize::from(p.face ^ 1))?.0)
        }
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
