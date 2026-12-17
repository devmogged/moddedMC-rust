use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{Pos, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, Place, Placement, State, World},
    interaction::RedstoneQuery,
    items::{Item, Items},
};

const DEEPSLATE: &str = "minecraft:deepslate";
const IRON: &str = "minecraft:iron_block";
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const AXES: [&str; 3] = ["x", "y", "z"];
const PILLAR: &str = "galena_pillar";
static PILLAR_STATES: OnceLock<[[u32; 4]; 3]> = OnceLock::new();

#[derive(Clone, Copy)]
pub(crate) struct Material {
    pub(crate) template: &'static str,
    pub(crate) hardness: f32,
    pub(crate) blast_resistance: f32,
    pub(crate) map_color: Option<&'static str>,
    pub(crate) sound_from: &'static str,
    pub(crate) tool_required: bool,
}

pub(crate) const GALENA: Material = Material {
    // Cake supplies the default harp instrument without an inherited mining tag.
    template: "minecraft:cake",
    hardness: 3.5,
    blast_resistance: 10.0,
    map_color: Some("color_purple"),
    sound_from: DEEPSLATE,
    tool_required: true,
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
    tool_required: true,
};

const NEODYMIUM: Material = Material {
    template: IRON,
    hardness: 3.5,
    blast_resistance: 10.0,
    map_color: Some("snow"),
    sound_from: IRON,
    tool_required: true,
};

const SCRAP_METAL: Material = Material {
    template: IRON,
    hardness: 5.0,
    blast_resistance: 15.0,
    map_color: None,
    sound_from: IRON,
    tool_required: true,
};

const SWARF: Material = Material {
    template: "minecraft:gravel",
    hardness: 0.6,
    blast_resistance: 0.6,
    map_color: Some("metal"),
    sound_from: "minecraft:gravel",
    tool_required: false,
};

pub(crate) struct Variant {
    pub(crate) properties: String,
    pub(crate) physical: String,
    pub(crate) model: String,
    pub(crate) x: i16,
    pub(crate) y: i16,
}

impl Variant {
    pub(crate) fn with_properties(mut self, properties: String) -> Self {
        self.properties = properties;
        self
    }

    pub(crate) fn state(&self) -> State<'_> {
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
        register_passive_block(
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
            register_passive_block(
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
    register_passive_block(
        content,
        physics,
        registry,
        (PILLAR, "Galena Pillar"),
        &pillar_variants(),
        Some(crate::place),
        GALENA,
    )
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
    register_passive_block(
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
        register_passive_block(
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
        register_passive_block(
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
    register_passive_block(
        content,
        physics,
        registry,
        ("metal_swarf", "Metal Swarf"),
        &[whole_block("metal_swarf", SWARF.template)],
        None,
        SWARF,
    )?;
    physics.set_falling(registry, "alexscaves:metal_swarf")
}

const MAGNETIC_ACTIVATOR: &str = "magnetic_activator";
const ACTIVATOR_FACES: [(&str, i16, i16); 6] = [
    ("down", 180, 0),
    ("up", 0, 0),
    ("north", 90, 0),
    ("south", 270, 0),
    ("west", 90, 270),
    ("east", 90, 90),
];
static ACTIVATOR_STATES: OnceLock<[u32; 6]> = OnceLock::new();

pub(crate) fn register_activator(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, name, model) in [
        ("scrap_metal", "Scrap Metal", "scrap_metal_0"),
        (
            "scrap_metal_plate",
            "Scrap Metal Plate",
            "scrap_metal_plate",
        ),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &[whole_block(model, IRON)],
            None,
            SCRAP_METAL,
        )?;
    }
    let variants: Vec<_> = [3, 0, 1, 2, 4, 5]
        .into_iter()
        .map(|direction| {
            let (face, x, y) = ACTIVATOR_FACES[direction];
            Variant {
                properties: format!("facing={face}"),
                x,
                y,
                ..whole_block(MAGNETIC_ACTIVATOR, IRON)
            }
        })
        .collect();
    register_block(
        content,
        physics,
        registry,
        (MAGNETIC_ACTIVATOR, "Magnetic Activator"),
        &variants,
        Some(crate::place),
        SCRAP_METAL,
    )
}

fn activator_ids() -> Option<&'static [u32; 6]> {
    let content = *crate::CONTENT.get()?;
    Some(ACTIVATOR_STATES.get_or_init(|| {
        ACTIVATOR_FACES.map(|(face, _, _)| {
            content
                .state(&format!("alexscaves:{MAGNETIC_ACTIVATOR}[facing={face}]"))
                .unwrap_or(UNLOADED_STATE)
        })
    }))
}

fn activator_direction(state: u32) -> Option<u8> {
    if state == UNLOADED_STATE {
        return None;
    }
    activator_ids()?
        .iter()
        .position(|&id| id == state)
        .and_then(|direction| u8::try_from(direction).ok())
}

fn is_activator(state: u32) -> bool {
    activator_direction(state).is_some()
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    if is_activator(placement.state) {
        place_activator(placement)
    } else {
        place_pillar(placement)
    }
}

fn place_activator(placement: Placement<'_>) -> Option<u32> {
    let state = activator_ids()?[face_towards_player(&placement)];
    (state != UNLOADED_STATE).then_some(state)
}

pub(crate) fn facing_away_from_view(yaw: f32, pitch: f32) -> &'static str {
    ACTIVATOR_FACES[opposite_view_direction(yaw, pitch)].0
}

pub(crate) fn face_towards_player(placement: &Placement<'_>) -> usize {
    opposite_view_direction(placement.yaw, placement.pitch)
}

fn opposite_view_direction(yaw: f32, pitch: f32) -> usize {
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    let x = -sin_yaw * cos_pitch;
    let y = -sin_pitch;
    let z = cos_yaw * cos_pitch;
    // The block faces back toward the player, along the nearest look axis.
    if x.abs() > z.abs() && x.abs() >= y.abs() {
        if x > 0.0 { 4 } else { 5 }
    } else if z.abs() >= y.abs() {
        if z > 0.0 { 2 } else { 3 }
    } else if y > 0.0 {
        0
    } else {
        1
    }
}

pub(crate) fn activator_signal(query: &RedstoneQuery<'_>) -> u8 {
    if !query.direct
        && activator_direction(query.state).is_some_and(|face| face ^ 1 == query.direction)
    {
        15
    } else {
        0
    }
}

pub(crate) fn activator_connects(state: u32, _: u8) -> bool {
    is_activator(state)
}

pub(crate) fn whole_block(path: &str, physical: &str) -> Variant {
    Variant {
        properties: String::new(),
        physical: physical.into(),
        model: format!("alexscaves:block/{path}"),
        x: 0,
        y: 0,
    }
}

pub(crate) fn register_block(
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
        material.tool_required,
        material.sound_from,
    )
}

pub(crate) fn register_passive_block(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    block: (&str, &str),
    variants: &[Variant],
    placement: Option<Place>,
    material: Material,
) -> Result<(), RegistrationError> {
    register_block(
        content, physics, registry, block, variants, placement, material,
    )?;
    content.skip_tick_events(registry, &format!("alexscaves:{}", block.0))
}

pub(crate) fn slabs(path: &str, double: &str) -> Vec<Variant> {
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

pub(crate) fn stair_variants(path: &str) -> Vec<Variant> {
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

pub(crate) fn update_pillar(update: NeighborShape<'_>) -> Option<u32> {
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
