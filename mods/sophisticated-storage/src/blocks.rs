use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::{self, StatePredicates},
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
    items,
};

use crate::{
    API, double_chests, inventory::Compound, release_settings as defaults, shulkers, wood,
};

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
    pub(crate) upgrade_slots: usize,
    pub(crate) family: Family,
    pub(crate) multiplier: u32,
}

impl Storage {
    const fn new(
        id: &'static str,
        name: &'static str,
        (slots, upgrade_slots): (usize, usize),
        family: Family,
    ) -> Self {
        Self {
            id,
            name,
            slots,
            upgrade_slots,
            family,
            multiplier: 1,
        }
    }

    const fn limited(
        id: &'static str,
        name: &'static str,
        slots: usize,
        (multiplier, upgrade_slots): (u32, usize),
    ) -> Self {
        Self {
            multiplier,
            ..Self::new(id, name, (slots, upgrade_slots), Family::Barrel)
        }
    }

    pub(crate) fn is_limited(&self) -> bool {
        self.multiplier > 1
    }
}

macro_rules! limited {
    ($tier:literal, $title:literal, $size:literal, $roman:literal, $defaults:expr) => {
        Storage::limited(
            concat!("sophisticatedstorage:limited_", $tier, "barrel_", $size),
            concat!("Limited ", $title, "Barrel ", $roman),
            $size,
            $defaults,
        )
    };
}

pub(crate) const STORAGE: &[Storage] = &[
    Storage::new(
        "sophisticatedstorage:barrel",
        "Barrel",
        defaults::WOOD_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:copper_barrel",
        "Copper Barrel",
        defaults::COPPER_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:iron_barrel",
        "Iron Barrel",
        defaults::IRON_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:gold_barrel",
        "Gold Barrel",
        defaults::GOLD_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_barrel",
        "Diamond Barrel",
        defaults::DIAMOND_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_barrel",
        "Netherite Barrel",
        defaults::NETHERITE_BARREL,
        Family::Barrel,
    ),
    Storage::new(
        "sophisticatedstorage:chest",
        "Chest",
        defaults::WOOD_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:copper_chest",
        "Copper Chest",
        defaults::COPPER_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:iron_chest",
        "Iron Chest",
        defaults::IRON_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:gold_chest",
        "Gold Chest",
        defaults::GOLD_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_chest",
        "Diamond Chest",
        defaults::DIAMOND_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_chest",
        "Netherite Chest",
        defaults::NETHERITE_CHEST,
        Family::Chest,
    ),
    Storage::new(
        "sophisticatedstorage:shulker_box",
        "Shulker Box",
        defaults::SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:copper_shulker_box",
        "Copper Shulker Box",
        defaults::COPPER_SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:iron_shulker_box",
        "Iron Shulker Box",
        defaults::IRON_SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:gold_shulker_box",
        "Gold Shulker Box",
        defaults::GOLD_SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:diamond_shulker_box",
        "Diamond Shulker Box",
        defaults::DIAMOND_SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::new(
        "sophisticatedstorage:netherite_shulker_box",
        "Netherite Shulker Box",
        defaults::NETHERITE_SHULKER_BOX,
        Family::Shulker,
    ),
    Storage::limited(
        "sophisticatedstorage:limited_barrel_1",
        "Limited Barrel I",
        1,
        defaults::LIMITED_BARREL1,
    ),
    Storage::limited(
        "sophisticatedstorage:limited_barrel_2",
        "Limited Barrel II",
        2,
        defaults::LIMITED_BARREL2,
    ),
    Storage::limited(
        "sophisticatedstorage:limited_barrel_3",
        "Limited Barrel III",
        3,
        defaults::LIMITED_BARREL3,
    ),
    Storage::limited(
        "sophisticatedstorage:limited_barrel_4",
        "Limited Barrel IV",
        4,
        defaults::LIMITED_BARREL4,
    ),
    limited!(
        "copper_",
        "Copper ",
        1,
        "I",
        defaults::COPPER_LIMITED_BARREL1
    ),
    limited!(
        "copper_",
        "Copper ",
        2,
        "II",
        defaults::COPPER_LIMITED_BARREL2
    ),
    limited!(
        "copper_",
        "Copper ",
        3,
        "III",
        defaults::COPPER_LIMITED_BARREL3
    ),
    limited!(
        "copper_",
        "Copper ",
        4,
        "IV",
        defaults::COPPER_LIMITED_BARREL4
    ),
    limited!("iron_", "Iron ", 1, "I", defaults::IRON_LIMITED_BARREL1),
    limited!("iron_", "Iron ", 2, "II", defaults::IRON_LIMITED_BARREL2),
    limited!("iron_", "Iron ", 3, "III", defaults::IRON_LIMITED_BARREL3),
    limited!("iron_", "Iron ", 4, "IV", defaults::IRON_LIMITED_BARREL4),
    limited!("gold_", "Gold ", 1, "I", defaults::GOLD_LIMITED_BARREL1),
    limited!("gold_", "Gold ", 2, "II", defaults::GOLD_LIMITED_BARREL2),
    limited!("gold_", "Gold ", 3, "III", defaults::GOLD_LIMITED_BARREL3),
    limited!("gold_", "Gold ", 4, "IV", defaults::GOLD_LIMITED_BARREL4),
    limited!(
        "diamond_",
        "Diamond ",
        1,
        "I",
        defaults::DIAMOND_LIMITED_BARREL1
    ),
    limited!(
        "diamond_",
        "Diamond ",
        2,
        "II",
        defaults::DIAMOND_LIMITED_BARREL2
    ),
    limited!(
        "diamond_",
        "Diamond ",
        3,
        "III",
        defaults::DIAMOND_LIMITED_BARREL3
    ),
    limited!(
        "diamond_",
        "Diamond ",
        4,
        "IV",
        defaults::DIAMOND_LIMITED_BARREL4
    ),
    limited!(
        "netherite_",
        "Netherite ",
        1,
        "I",
        defaults::NETHERITE_LIMITED_BARREL1
    ),
    limited!(
        "netherite_",
        "Netherite ",
        2,
        "II",
        defaults::NETHERITE_LIMITED_BARREL2
    ),
    limited!(
        "netherite_",
        "Netherite ",
        3,
        "III",
        defaults::NETHERITE_LIMITED_BARREL3
    ),
    limited!(
        "netherite_",
        "Netherite ",
        4,
        "IV",
        defaults::NETHERITE_LIMITED_BARREL4
    ),
];

pub(crate) const CHEST_SHAPE: &[ShapeBox] = &[ShapeBox {
    min: [1, 0, 1],
    max: [15, 14, 15],
}];
const CHEST_HARDNESS: f32 = 2.5;
const NETHERITE_EXPLOSION_RESISTANCE: f32 = 1200.0;

pub(crate) const HORIZONTAL: [(&str, i16); 4] =
    [("north", 0), ("east", 90), ("south", 180), ("west", 270)];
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
            Family::Barrel if storage.is_limited() => HORIZONTAL
                .into_iter()
                .flat_map(|(horizontal, y)| {
                    let [no, up, down] =
                        crate::release_block_defaults::LIMITED_VERTICAL_FACING_NATIVE_PROPERTIES;
                    [(no, horizontal, 90), (up, "up", 0), (down, "down", 180)].map(
                        move |(vertical, face, x)| {
                            (
                                format!("facing={horizontal},{vertical}"),
                                format!("{template}[facing={face},open=false]"),
                                x,
                                y,
                            )
                        },
                    )
                })
                .collect(),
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
        if storage.family == Family::Chest {
            for half in ["left", "right"] {
                for (properties, physical, x, y) in &definitions {
                    let properties = properties.replace("type=single", &format!("type={half}"));
                    let physical = physical.replace("type=single", &format!("type={half}"));
                    for wood in std::iter::once(None).chain(wood::TYPES.iter().copied().map(Some)) {
                        let (properties, model) = match wood {
                            Some(wood) => (
                                format!("{properties},wood={wood}"),
                                format!("sophisticatedstorage:block/{wood}_chest_{half}"),
                            ),
                            None => (
                                properties.clone(),
                                format!("sophisticatedstorage:block/chest_{half}"),
                            ),
                        };
                        variants.push((properties, physical.clone(), model, *x, *y));
                    }
                }
            }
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
                    shape: if storage.family == Family::Chest {
                        double_chests::shape(properties).unwrap_or(shape)
                    } else {
                        shape
                    },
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
        if storage.upgrade_slots != 0 {
            content.allow_sneak_use(reg, storage.id)?;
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
        if storage.id == "sophisticatedstorage:netherite_chest"
            || storage
                .id
                .starts_with("sophisticatedstorage:limited_netherite_barrel_")
        {
            physics.set(
                reg,
                storage.id,
                CHEST_HARDNESS,
                NETHERITE_EXPLOSION_RESISTANCE,
                false,
                template,
            )?;
        }
        set_item_defaults(reg, storage.id, storage.family == Family::Shulker)?;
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
    Ok(())
}

pub(crate) fn set_item_defaults(
    reg: &mut Registry<'_>,
    id: &str,
    shulker: bool,
) -> Result<(), RegistrationError> {
    let fire_resistant = crate::release_tool_properties::FIRE_RESISTANT
        .binary_search(&id)
        .is_ok();
    if !shulker && !fire_resistant {
        return Ok(());
    }
    let mut components = Compound::new();
    if shulker {
        components.insert("minecraft:max_stack_size".into(), Value::Int(1));
    }
    if fire_resistant {
        components.insert(
            "minecraft:damage_resistant".into(),
            Value::Compound(Compound::from([(
                "types".into(),
                Value::String("#minecraft:is_fire".into()),
            )])),
        );
    }
    let bytes = fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, id, &bytes)
}

type StorageStateCache = std::collections::HashMap<u32, Option<&'static Storage>>;
static STORAGE_STATE_CACHE: std::sync::LazyLock<std::sync::RwLock<StorageStateCache>> =
    std::sync::LazyLock::new(Default::default);

pub(crate) fn storage(state: u32) -> Option<&'static Storage> {
    if state == 0 {
        return None;
    }
    if let Ok(cache) = STORAGE_STATE_CACHE.read()
        && let Some(&cached) = cache.get(&state)
    {
        return cached;
    }
    let resolved = API
        .get()?
        .content
        .describe_state(state)
        .and_then(|selector| {
            let id = selector.split('[').next()?;
            STORAGE.iter().find(|storage| storage.id == id)
        });
    if let Ok(mut cache) = STORAGE_STATE_CACHE.write() {
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(state, resolved);
    }
    resolved
}

fn chest_properties(face: &str, wet: bool) -> String {
    format!("facing={face},type=single,waterlogged={wet}")
}

pub(crate) fn horizontal_facing(yaw: f32) -> usize {
    crate::release_placement::LIMITED_BARREL
        .project(yaw, 0.0)
        .map_or(0, |f| f.horizontal())
}

pub(crate) fn place(p: Placement<'_>) -> Option<u32> {
    let Some(storage) = storage(p.state) else {
        return crate::tanks::placement(&p)
            .or_else(|| crate::release_catalog::placement(&p))
            .or_else(|| crate::links::placement(p));
    };
    if !p.pitch.is_finite() || !p.yaw.is_finite() {
        return None;
    }
    let horizontal = HORIZONTAL[horizontal_facing(p.yaw)].0;
    let properties = match storage.family {
        Family::Barrel if storage.is_limited() => {
            let [no, up, down] =
                crate::release_block_defaults::LIMITED_VERTICAL_FACING_NATIVE_PROPERTIES;
            let vertical = match crate::release_placement::LIMITED_VERTICAL
                .project(p.yaw, p.pitch)?
                .face()
            {
                1 => up,
                0 => down,
                _ => no,
            };
            format!("facing={horizontal},{vertical}")
        }
        Family::Barrel => format!("facing={}", barrel_face(p.yaw, p.pitch)?),
        Family::Shulker => {
            // The placement hook reports the face toward the supporting block.
            format!("facing={}", FACES.get(usize::from(p.face ^ 1))?.0)
        }
        Family::Chest => {
            let wet = p.world.fluid_id(p.position)?.as_str() == "minecraft:water";
            if let Some(state) = double_chests::sneak_placement(&p, storage, wet) {
                return Some(state);
            }
            chest_properties(horizontal, wet)
        }
    };
    API.get()?
        .content
        .state(&format!("{}[{properties}]", storage.id))
}

#[cfg(test)]
#[test]
fn released_limited_vertical_domain_keeps_existing_state_order() {
    assert_eq!(
        crate::release_block_defaults::LIMITED_VERTICAL_FACING,
        ["no", "up", "down"]
    );
    assert_eq!(
        crate::release_block_defaults::LIMITED_VERTICAL_FACING_NATIVE_PROPERTIES,
        [
            "vertical_facing=no",
            "vertical_facing=up",
            "vertical_facing=down",
        ]
    );
}

fn barrel_face(yaw: f32, pitch: f32) -> Option<&'static str> {
    let face = crate::release_placement::BARREL.project(yaw, pitch)?.face();
    Some(FACES[usize::from(face)].0)
}
