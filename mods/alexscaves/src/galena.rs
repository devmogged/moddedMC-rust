use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{Pos, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, Place, Placement, State, World},
    items::{Item, Items},
};

const DEEPSLATE: &str = "minecraft:deepslate";
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const AXES: [&str; 3] = ["x", "y", "z"];
const PILLAR: &str = "galena_pillar";
static PILLAR_STATES: OnceLock<[[u32; 4]; 3]> = OnceLock::new();

#[derive(Clone, Copy)]
struct Material {
    template: &'static str,
    hardness: f32,
    blast_resistance: f32,
    map_color: Option<&'static str>,
    sound_from: &'static str,
}

const GALENA: Material = Material {
    // Cake supplies the default harp instrument without an inherited mining tag.
    template: "minecraft:cake",
    hardness: 3.5,
    blast_resistance: 10.0,
    map_color: Some("color_purple"),
    sound_from: DEEPSLATE,
};
const ENERGIZED_GALENA: Material = Material {
    hardness: 3.0,
    ..GALENA
};
const GALENA_IRON_ORE: Material = Material {
    template: "minecraft:iron_ore",
    hardness: 3.0,
    blast_resistance: 3.0,
    map_color: None,
    sound_from: DEEPSLATE,
};

const NEODYMIUM: Material = Material {
    template: "minecraft:iron_block",
    hardness: 3.5,
    blast_resistance: 10.0,
    map_color: Some("snow"),
    sound_from: "minecraft:iron_block",
};

struct Variant {
    properties: String,
    physical: String,
    model: String,
    x: i16,
    y: i16,
}

impl Variant {
    fn state(&self) -> State<'_> {
        State {
            properties: &self.properties,
            physical: &self.physical,
            model: &self.model,
            rotating_model: "",
            x: self.x,
            y: self.y,
            orientation: IDENTITY,
            shape: &[],
        }
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, name) in [
        ("galena", "Galena"),
        ("packed_galena", "Packed Galena"),
        ("galena_bricks", "Galena Bricks"),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &[whole_block(path, DEEPSLATE)],
            None,
            GALENA,
        )?;
    }
    for (base, name, double) in [
        ("galena", "Galena", "galena"),
        ("galena_brick", "Galena Brick", "galena_bricks"),
    ] {
        let slab = format!("{base}_slab");
        let stairs = format!("{base}_stairs");
        for (path, name, variants) in [
            (&slab, format!("{name} Slab"), slabs(&slab, double)),
            (&stairs, format!("{name} Stairs"), stair_variants(&stairs)),
        ] {
            register_block(
                content,
                physics,
                registry,
                (path, &name),
                &variants,
                None,
                GALENA,
            )?;
        }
    }
    register_block(
        content,
        physics,
        registry,
        (PILLAR, "Galena Pillar"),
        &pillar_variants(),
        Some(place_pillar),
        GALENA,
    )?;
    content.on_neighbor_shape(registry, update_pillar)
}

pub(crate) fn register_strata(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, name, carrier) in [
        (
            "raw_scarlet_neodymium",
            "Raw Scarlet Neodymium",
            "minecraft:raw_iron",
        ),
        (
            "raw_azure_neodymium",
            "Raw Azure Neodymium",
            "minecraft:raw_iron",
        ),
        (
            "scarlet_neodymium_ingot",
            "Scarlet Neodymium Ingot",
            "minecraft:iron_ingot",
        ),
        (
            "azure_neodymium_ingot",
            "Azure Neodymium Ingot",
            "minecraft:iron_ingot",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id: &format!("alexscaves:{path}"),
                display_name: name,
                carrier,
                model: &format!("alexscaves:item/{path}"),
            },
        )?;
    }

    let ore = "galena_iron_ore";
    register_block(
        content,
        physics,
        registry,
        (ore, "Galena Iron Ore"),
        &[whole_block(ore, GALENA_IRON_ORE.template)],
        None,
        GALENA_IRON_ORE,
    )?;
    for (path, name) in [
        ("energized_galena_neutral", "Energized Galena"),
        ("energized_galena_scarlet", "Scarlet Energized Galena"),
        ("energized_galena_azure", "Azure Energized Galena"),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &[whole_block(path, DEEPSLATE)],
            None,
            ENERGIZED_GALENA,
        )?;
        light.set_emission(registry, &format!("alexscaves:{path}"), 5)?;
    }
    for (path, name) in [
        ("block_of_scarlet_neodymium", "Block of Scarlet Neodymium"),
        ("block_of_azure_neodymium", "Block of Azure Neodymium"),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &[whole_block(path, NEODYMIUM.template)],
            None,
            NEODYMIUM,
        )?;
        light.set_emission(registry, &format!("alexscaves:{path}"), 3)?;
    }
    Ok(())
}

fn whole_block(path: &str, physical: &str) -> Variant {
    Variant {
        properties: String::new(),
        physical: physical.into(),
        model: format!("alexscaves:block/{path}"),
        x: 0,
        y: 0,
    }
}

fn register_block(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    (path, name): (&str, &str),
    variants: &[Variant],
    placement: Option<Place>,
    material: Material,
) -> Result<(), RegistrationError> {
    let id = format!("alexscaves:{path}");
    let states: Vec<_> = variants.iter().map(Variant::state).collect();
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: name,
            entity: "",
            item_model: &format!("alexscaves:item/{path}"),
            states: &states,
        },
        placement,
    )?;
    content.set_block_material(
        registry,
        &id,
        &BlockMaterial {
            template: material.template,
            hardness: None,
            map_color: material.map_color,
        },
    )?;
    physics.set(
        registry,
        &id,
        material.hardness,
        material.blast_resistance,
        true,
        material.sound_from,
    )
}

fn slabs(path: &str, double: &str) -> Vec<Variant> {
    let mut variants = Vec::with_capacity(6);
    for (kind, model) in [
        ("bottom", path.to_owned()),
        ("top", format!("{path}_top")),
        ("double", double.to_owned()),
    ] {
        for wet in [false, true] {
            let properties = format!("type={kind},waterlogged={wet}");
            variants.push(Variant {
                physical: format!("minecraft:stone_slab[{properties}]"),
                properties,
                model: format!("alexscaves:block/{model}"),
                x: 0,
                y: 0,
            });
        }
    }
    variants
}

fn stair_variants(path: &str) -> Vec<Variant> {
    let mut variants = Vec::with_capacity(80);
    for (facing, yaw) in [("north", 270i16), ("east", 0), ("south", 90), ("west", 180)] {
        for (half, x) in [("bottom", 0), ("top", 180)] {
            for (shape, suffix, turn) in [
                ("straight", "", 0),
                ("inner_left", "_inner", -90),
                ("inner_right", "_inner", 0),
                ("outer_left", "_outer", -90),
                ("outer_right", "_outer", 0),
            ] {
                let top_turn = if x == 180 && !suffix.is_empty() {
                    90
                } else {
                    0
                };
                for wet in [false, true] {
                    let properties =
                        format!("facing={facing},half={half},shape={shape},waterlogged={wet}");
                    variants.push(Variant {
                        physical: format!("minecraft:stone_stairs[{properties}]"),
                        properties,
                        model: format!("alexscaves:block/{path}{suffix}"),
                        x,
                        y: (yaw + turn + top_turn).rem_euclid(360),
                    });
                }
            }
        }
    }
    variants
}

fn pillar_variants() -> Vec<Variant> {
    const MODELS: [&str; 4] = ["single", "start", "end", "middle"];
    let mut variants = Vec::with_capacity(12);
    for (axis, x, y) in [("y", 0, 0), ("x", 90, 90), ("z", 90, 0)] {
        for shape in [3, 0, 1, 2] {
            variants.push(Variant {
                properties: format!("axis={axis},shape={shape}"),
                physical: format!("{DEEPSLATE}[axis={axis}]"),
                model: format!("alexscaves:block/galena_pillar_{}", MODELS[shape]),
                x,
                y,
            });
        }
    }
    variants
}

fn pillar_states() -> Option<&'static [[u32; 4]; 3]> {
    let content = *crate::CONTENT.get()?;
    Some(PILLAR_STATES.get_or_init(|| {
        std::array::from_fn(|axis| {
            std::array::from_fn(|shape| {
                content
                    .state(&format!(
                        "alexscaves:{PILLAR}[axis={},shape={shape}]",
                        AXES[axis]
                    ))
                    .unwrap_or(UNLOADED_STATE)
            })
        })
    }))
}

fn place_pillar(placement: Placement<'_>) -> Option<u32> {
    let axis = match placement.face {
        0 | 1 => 1,
        2 | 3 => 2,
        4 | 5 => 0,
        _ => return None,
    };
    connected_state(
        placement.world,
        placement.position,
        axis,
        &pillar_states()?[axis],
        None,
    )
}

fn update_pillar(update: NeighborShape<'_>) -> Option<u32> {
    let states = pillar_states()?;
    let axis = states
        .iter()
        .position(|axis| axis.contains(&update.state))?;
    connected_state(
        update.world,
        update.position,
        axis,
        &states[axis],
        Some((update.neighbor_position, update.neighbor_state)),
    )
}

fn connected_state(
    world: World<'_>,
    pos: Pos,
    axis: usize,
    states: &[u32; 4],
    changed: Option<(Pos, u32)>,
) -> Option<u32> {
    // The positive end of the Z pillar is north in GalenaPillarBlock.getShapeInt.
    let [x, y, z] = [[1, 0, 0], [0, 1, 0], [0, 0, -1]][axis];
    let positions = [
        Pos {
            x: pos.x + x,
            y: pos.y + y,
            z: pos.z + z,
        },
        Pos {
            x: pos.x - x,
            y: pos.y - y,
            z: pos.z - z,
        },
    ];
    let mut nearby = [UNLOADED_STATE; 2];
    if !world.read(&positions, &mut nearby) {
        return None;
    }
    let [above, below] = std::array::from_fn(|i| {
        let state = changed
            .filter(|(pos, _)| *pos == positions[i])
            .map_or(nearby[i], |(_, state)| state);
        state != UNLOADED_STATE && states.contains(&state)
    });
    let shape = usize::from(above) + 2 * usize::from(below);
    (states[shape] != UNLOADED_STATE).then_some(states[shape])
}
