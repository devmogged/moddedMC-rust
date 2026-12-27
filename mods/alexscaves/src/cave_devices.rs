use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, WorldExtension, placement},
    items,
};

use crate::{
    CONTENT,
    galena::{Material, Variant, register_block, whole_block},
    neodymium::FACES,
};

const HORIZONTAL: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];
const ALL_FACES: [usize; 6] = [1, 0, 2, 3, 4, 5];
const FULL: CollisionBox = shape([0, 0, 0], [16, 16, 16]);

const METAL: Material = Material {
    template: "minecraft:iron_block",
    hardness: 5.0,
    blast_resistance: 12.0,
    map_color: Some("metal"),
    sound_from: "minecraft:iron_block",
    tool_required: true,
};
const STONE: Material = Material {
    template: "minecraft:deepslate",
    hardness: 2.5,
    blast_resistance: 10.0,
    map_color: Some("color_blue"),
    sound_from: "minecraft:deepslate",
    tool_required: false,
};

#[derive(Clone, Copy)]
enum Form {
    Solid,
    Horizontal,
    Wet,
    PoweredWet,
    ActiveWet,
    FacePowered,
    FaceTurnedWet,
    Active,
    Open,
    Oven,
    Barrel,
}

struct Device {
    path: &'static str,
    name: &'static str,
    form: Form,
    entity: bool,
    itemless: bool,
    material: Material,
}

const DEVICES: &[Device] = &[
    Device {
        path: "metal_barrel",
        name: "Metal Barrel",
        form: Form::Barrel,
        entity: true,
        itemless: false,
        material: Material {
            template: "minecraft:barrel",
            hardness: 3.5,
            blast_resistance: 3.5,
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "rusty_barrel",
        name: "Rusty Barrel",
        form: Form::Barrel,
        entity: true,
        itemless: false,
        material: Material {
            template: "minecraft:barrel",
            hardness: 3.5,
            blast_resistance: 3.5,
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "gingerbarrel",
        name: "Gingerbarrel",
        form: Form::Barrel,
        entity: true,
        itemless: false,
        material: Material {
            template: "minecraft:barrel",
            hardness: 1.5,
            blast_resistance: 1.5,
            map_color: Some("color_brown"),
            sound_from: "minecraft:cherry_planks",
            tool_required: false,
        },
    },
    Device {
        path: "spelunkery_table",
        name: "Spelunkery Table",
        form: Form::Solid,
        entity: false,
        itemless: false,
        material: Material {
            template: "minecraft:crafting_table",
            hardness: 2.5,
            blast_resistance: 2.5,
            map_color: Some("wood"),
            sound_from: "minecraft:oak_planks",
            tool_required: false,
        },
    },
    Device {
        path: "quarry",
        name: "Quarry",
        form: Form::Horizontal,
        entity: true,
        itemless: false,
        material: METAL,
    },
    Device {
        path: "hologram_projector",
        name: "Hologram Projector",
        form: Form::Wet,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 1.0,
            blast_resistance: 5.0,
            map_color: Some("snow"),
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "nuclear_bomb",
        name: "Nuclear Bomb",
        form: Form::Solid,
        entity: false,
        itemless: false,
        material: Material {
            hardness: 8.0,
            blast_resistance: 1001.0,
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "nuclear_furnace",
        name: "Nuclear Furnace",
        form: Form::Horizontal,
        entity: true,
        itemless: true,
        material: Material {
            blast_resistance: 1001.0,
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "nuclear_furnace_component",
        name: "Nuclear Furnace Component",
        form: Form::Active,
        entity: false,
        itemless: false,
        material: Material {
            blast_resistance: 1001.0,
            tool_required: false,
            ..METAL
        },
    },
    Device {
        path: "nuclear_siren",
        name: "Nuclear Siren",
        form: Form::PoweredWet,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 4.0,
            blast_resistance: 4.0,
            map_color: Some("raw_iron"),
            ..METAL
        },
    },
    Device {
        path: "siren_light",
        name: "Siren Light",
        form: Form::FacePowered,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 1.0,
            sound_from: "minecraft:glass",
            ..METAL
        },
    },
    Device {
        path: "abyssal_altar",
        name: "Abyssal Altar",
        form: Form::ActiveWet,
        entity: true,
        itemless: false,
        material: STONE,
    },
    Device {
        path: "copper_valve",
        name: "Copper Valve",
        form: Form::FaceTurnedWet,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 3.0,
            map_color: Some("color_orange"),
            sound_from: "minecraft:copper_block",
            ..METAL
        },
    },
    Device {
        path: "drain",
        name: "Drain",
        form: Form::Open,
        entity: true,
        itemless: false,
        material: Material {
            blast_resistance: 15.0,
            ..METAL
        },
    },
    Device {
        path: "enigmatic_engine",
        name: "Enigmatic Engine",
        form: Form::Solid,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 6.0,
            map_color: Some("color_orange"),
            sound_from: "minecraft:copper_block",
            ..METAL
        },
    },
    Device {
        path: "forsaken_idol",
        name: "Forsaken Idol",
        form: Form::Wet,
        entity: false,
        itemless: false,
        material: Material {
            hardness: 2.0,
            blast_resistance: 2.0,
            map_color: Some("sand"),
            sound_from: "minecraft:bone_block",
            tool_required: true,
            ..STONE
        },
    },
    Device {
        path: "beholder",
        name: "Beholder",
        form: Form::Wet,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 1.0,
            blast_resistance: 12.0,
            map_color: Some("color_red"),
            sound_from: "minecraft:bone_block",
            ..STONE
        },
    },
    Device {
        path: "gobthumper",
        name: "Gobthumper",
        form: Form::Wet,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 1.0,
            blast_resistance: 12.0,
            map_color: Some("color_pink"),
            sound_from: "minecraft:slime_block",
            ..STONE
        },
    },
    Device {
        path: "conversion_crucible",
        name: "Conversion Crucible",
        form: Form::Solid,
        entity: true,
        itemless: false,
        material: Material {
            map_color: Some("gold"),
            ..METAL
        },
    },
    Device {
        path: "confection_oven",
        name: "Confection Oven",
        form: Form::Oven,
        entity: true,
        itemless: false,
        material: Material {
            hardness: 1.5,
            blast_resistance: 1.5,
            map_color: Some("color_brown"),
            sound_from: "minecraft:stone",
            tool_required: false,
            ..METAL
        },
    },
];

const fn shape(min: [i16; 3], max: [i16; 3]) -> CollisionBox {
    CollisionBox {
        min: [
            min[0] as f64 / 16.0,
            min[1] as f64 / 16.0,
            min[2] as f64 / 16.0,
        ],
        max: [
            max[0] as f64 / 16.0,
            max[1] as f64 / 16.0,
            max[2] as f64 / 16.0,
        ],
    }
}

const SIREN: &[CollisionBox] = &[
    shape([6, 0, 6], [10, 16, 10]),
    shape([6, 9, 0], [10, 13, 16]),
    shape([0, 9, 6], [16, 13, 10]),
];
const LIGHT_SHAPES: [[CollisionBox; 2]; 6] = [
    [
        shape([4, 6, 4], [12, 14, 12]),
        shape([3, 14, 3], [13, 16, 13]),
    ],
    [
        shape([4, 2, 4], [12, 10, 12]),
        shape([3, 0, 3], [13, 2, 13]),
    ],
    [
        shape([4, 4, 6], [12, 12, 14]),
        shape([3, 3, 14], [13, 13, 16]),
    ],
    [
        shape([4, 4, 2], [12, 12, 10]),
        shape([3, 3, 0], [13, 13, 2]),
    ],
    [
        shape([6, 4, 4], [14, 12, 12]),
        shape([14, 3, 3], [16, 13, 13]),
    ],
    [
        shape([2, 4, 4], [10, 12, 12]),
        shape([0, 3, 3], [2, 13, 13]),
    ],
];
const VALVE_SHAPES: [[CollisionBox; 2]; 6] = [
    [shape([7, 4, 7], [9, 16, 9]), shape([1, 5, 1], [15, 7, 15])],
    [shape([7, 0, 7], [9, 11, 9]), shape([1, 9, 1], [15, 11, 15])],
    [shape([7, 7, 4], [9, 9, 16]), shape([1, 1, 5], [15, 15, 7])],
    [shape([7, 7, 0], [9, 9, 11]), shape([1, 1, 9], [15, 15, 11])],
    [shape([4, 7, 7], [16, 9, 9]), shape([5, 1, 1], [7, 15, 15])],
    [shape([0, 7, 7], [11, 9, 9]), shape([9, 1, 1], [11, 15, 15])],
];

impl Device {
    fn variants(&self) -> Vec<Variant> {
        let mut variants = Vec::new();
        let path = self.path;
        let mut add = |model: &str, properties: String, x, y, waterlogged| {
            let mut variant = if waterlogged {
                whole_block(
                    model,
                    "minecraft:amethyst_cluster[facing=up,waterlogged=true]",
                )
            } else {
                whole_block(model, self.material.template)
            };
            (variant.x, variant.y) = (x, y);
            variants.push(variant.with_properties(properties));
        };
        match self.form {
            Form::Solid => add(path, String::new(), 0, 0, false),
            Form::Horizontal => {
                let model = if path == "nuclear_furnace" {
                    "active_nuclear_furnace"
                } else {
                    path
                };
                for (facing, y) in HORIZONTAL {
                    add(model, format!("facing={facing}"), 0, y, false);
                }
            }
            Form::Wet if path == "forsaken_idol" => {
                for (facing, y) in HORIZONTAL {
                    for wet in [false, true] {
                        add(
                            path,
                            format!("facing={facing},waterlogged={wet}"),
                            0,
                            y,
                            wet,
                        );
                    }
                }
            }
            Form::Wet if path == "gobthumper" => {
                for ([wet], properties) in crate::release_block_defaults::GOBTHUMPER_NATIVE_VARIANTS
                {
                    add(path, properties.into(), 0, 0, wet);
                }
            }
            Form::Wet => {
                for wet in [false, true] {
                    add(path, format!("waterlogged={wet}"), 0, 0, wet);
                }
            }
            Form::PoweredWet if path == "nuclear_siren" => {
                for ([_, wet], properties) in
                    crate::release_block_defaults::NUCLEAR_SIREN_NATIVE_VARIANTS
                {
                    add(path, properties.into(), 0, 0, wet);
                }
            }
            Form::PoweredWet => {
                for powered in [false, true] {
                    for wet in [false, true] {
                        add(
                            path,
                            format!("powered={powered},waterlogged={wet}"),
                            0,
                            0,
                            wet,
                        );
                    }
                }
            }
            Form::ActiveWet if path == "abyssal_altar" => {
                for ([active, wet], properties) in
                    crate::release_block_defaults::ABYSSAL_ALTAR_NATIVE_VARIANTS
                {
                    let model = if active { "abyssal_altar_active" } else { path };
                    add(model, properties.into(), 0, 0, wet);
                }
            }
            Form::ActiveWet => {
                for active in [false, true] {
                    let model = if active { "abyssal_altar_active" } else { path };
                    for wet in [false, true] {
                        add(
                            model,
                            format!("active={active},waterlogged={wet}"),
                            0,
                            0,
                            wet,
                        );
                    }
                }
            }
            Form::FacePowered => {
                for face in ALL_FACES {
                    for powered in [false, true] {
                        add(
                            path,
                            format!("facing={},powered={powered}", FACES[face].0),
                            0,
                            0,
                            false,
                        );
                    }
                }
            }
            Form::FaceTurnedWet => {
                for face in ALL_FACES {
                    for turned in [false, true] {
                        for wet in [false, true] {
                            add(
                                path,
                                format!(
                                    "facing={},turned={turned},waterlogged={wet}",
                                    FACES[face].0
                                ),
                                0,
                                0,
                                wet,
                            );
                        }
                    }
                }
            }
            Form::Active => {
                add(path, "active=false".to_owned(), 0, 0, false);
                add(
                    "active_nuclear_furnace",
                    "active=true".to_owned(),
                    0,
                    0,
                    false,
                );
            }
            Form::Open => {
                add("drain_closed", "open=false".to_owned(), 0, 0, false);
                add("drain_open", "open=true".to_owned(), 0, 0, false);
            }
            Form::Barrel => {
                for face in ALL_FACES {
                    let (facing, _, x, y) = FACES[face];
                    for open in [false, true] {
                        let side = if path == "gingerbarrel" && face > 1 {
                            "_side"
                        } else {
                            ""
                        };
                        let model = format!("{path}{side}{}", if open { "_open" } else { "" });
                        let (x, y) = if side.is_empty() {
                            if face == 3 { (90, 180) } else { (x, y) }
                        } else {
                            (0, [0, 0, 0, 180, 270, 90][face])
                        };
                        add(&model, format!("facing={facing},open={open}"), x, y, false);
                    }
                }
            }
            Form::Oven => {
                for face in [2, 0, 1, 3, 4, 5] {
                    let (facing, _, _, _) = FACES[face];
                    let (x, y) = [(90, 0), (270, 0), (0, 0), (0, 180), (0, 270), (0, 90)][face];
                    for cookstate in crate::release_block_defaults::CONFECTION_OVEN_COOKSTATE {
                        let model = [
                            "confection_oven",
                            "confection_oven_spawning",
                            "confection_oven_cooling",
                        ][usize::from(cookstate)];
                        for powered in [false, true] {
                            add(
                                model,
                                format!("cookstate={cookstate},facing={facing},powered={powered}"),
                                x,
                                y,
                                false,
                            );
                        }
                    }
                }
            }
        }
        variants
    }

    fn geometry(&self, props: &str) -> (&'static [CollisionBox], &'static [CollisionBox]) {
        let shape: &'static [CollisionBox] = match self.path {
            "gingerbarrel" => match facing(props).unwrap_or(1) {
                0 => const { &[shape([4, 6, 4], [12, 16, 12])] },
                1 => const { &[shape([4, 0, 4], [12, 10, 12])] },
                2 | 3 => const { &[shape([4, 0, 3], [12, 8, 13])] },
                _ => const { &[shape([3, 0, 4], [13, 8, 12])] },
            },
            "hologram_projector" => const { &[shape([0, 0, 0], [16, 4, 16])] },
            "nuclear_siren" => SIREN,
            "siren_light" => &LIGHT_SHAPES[facing(props).unwrap_or(1)],
            "copper_valve" => &VALVE_SHAPES[facing(props).unwrap_or(1)],
            "abyssal_altar" => {
                const {
                    &[
                        shape([3, 0, 3], [13, 12, 13]),
                        shape([0, 12, 0], [16, 16, 16]),
                    ]
                }
            }
            "forsaken_idol" if matches!(facing(props), Some(4 | 5)) => {
                const { &[shape([2, 0, 3], [14, 16, 13])] }
            }
            "forsaken_idol" => const { &[shape([3, 0, 2], [13, 16, 14])] },
            "gobthumper" => {
                const { &[shape([7, 0, 7], [9, 3, 9]), shape([6, 3, 6], [10, 11, 10])] }
            }
            "beholder" => {
                return (
                    &[],
                    const {
                        &[
                            shape([6, 0, 6], [10, 4, 10]),
                            shape([3, 2, 3], [13, 16, 13]),
                        ]
                    },
                );
            }
            "conversion_crucible" => {
                const {
                    &[
                        shape([0, 2, 0], [3, 16, 16]),
                        shape([13, 2, 0], [16, 16, 16]),
                        shape([3, 2, 0], [13, 16, 3]),
                        shape([3, 2, 13], [13, 16, 16]),
                        shape([0, 0, 0], [16, 2, 5]),
                        shape([0, 0, 11], [16, 2, 16]),
                        shape([0, 0, 5], [5, 2, 11]),
                        shape([11, 0, 5], [16, 2, 11]),
                    ]
                }
            }
            _ => &[FULL],
        };
        (shape, shape)
    }

    fn emission(&self, props: &str) -> u8 {
        match self.path {
            "quarry" => 5,
            "hologram_projector" => 10,
            "abyssal_altar" if props.contains("active=true") => 5,
            "confection_oven" if props.contains("cookstate=1") => 10,
            "siren_light" if props.contains("powered=true") => 10,
            _ => 0,
        }
    }
}

fn facing(props: &str) -> Option<usize> {
    let name = props
        .split(',')
        .find_map(|value| value.strip_prefix("facing="))?;
    FACES.iter().position(|&(face, ..)| face == name)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for device in DEVICES {
        let id = format!("alexscaves:{}", device.path);
        let variants = device.variants();
        register_block(
            content,
            physics,
            registry,
            (device.path, device.name),
            &variants,
            None,
            device.material,
        )?;
        if !device.entity {
            content.set_block_entityless(registry, &id)?;
        }
        if device.itemless {
            content.set_block_itemless(
                registry,
                &id,
                Some("alexscaves:nuclear_furnace_component"),
            )?;
        }
        let water = variants[0].properties.contains("waterlogged");
        if !matches!(device.form, Form::Solid | Form::Active) {
            placement.set(
                registry,
                &id,
                crate::native_place,
                crate::can_replace,
                water,
            )?;
        }
        for variant in variants {
            let props = variant.properties;
            let selector = if props.is_empty() {
                id.clone()
            } else {
                format!("{id}[{props}]")
            };
            let (collision, outline) = device.geometry(&props);
            if collision != [FULL] || outline != [FULL] || props.contains("waterlogged=true") {
                content.set_state_shapes(registry, &selector, collision, outline, None)?;
            }
            if water {
                placement.set_water_fill(registry, &selector, true)?;
            }
            let emission = device.emission(&props);
            if emission != 0 {
                light.set_emission(registry, &selector, emission)?;
            }
            let piston = match device.path {
                "drain" => Some(PistonReaction::Ignore),
                "nuclear_furnace_component" => Some(PistonReaction::Block),
                "nuclear_bomb" | "forsaken_idol" => Some(PistonReaction::Destroy),
                _ => None,
            };
            if let Some(piston) = piston {
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(piston),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
        if matches!(device.path, "enigmatic_engine" | "conversion_crucible") {
            let item = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:rarity": "uncommon"},
            }))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
            defaults.set(registry, &id, &item)?;
        }
    }
    Ok(())
}

pub(crate) fn require(content: Content) -> Result<(), moddedmc_api::InterfaceUnavailable> {
    content.require_extension(WorldExtension::SupportFaces)?;
    content.require_extension(WorldExtension::NeighborSignal)
}

fn uses_signal(form: Form) -> bool {
    matches!(
        form,
        Form::PoweredWet | Form::FacePowered | Form::FaceTurnedWet | Form::Open | Form::Oven
    )
}

fn floor_support(path: &str) -> Option<moddedmc_api::block_physics::SupportRule> {
    match path {
        "beholder" => Some(crate::release_support::BEHOLDER),
        "forsaken_idol" => Some(crate::release_support::FORSAKEN_IDOL),
        _ => None,
    }
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(context.hit.default_state)?;
    let (id, _) = state.split_once('[')?;
    let path = id.strip_prefix("alexscaves:")?;
    let device = DEVICES.iter().find(|device| device.path == path)?;
    if floor_support(path)
        .is_some_and(|rule| rule.check_shape(context.world, context.hit.position, 0) != Some(true))
    {
        return Some(moddedmc_api::abi::UNLOADED_STATE);
    }
    let powered =
        uses_signal(device.form) && context.world.has_neighbor_signal(context.hit.position);
    let facing =
        HORIZONTAL[((context.hit.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize].0;
    let face = FACES.get(usize::from(context.hit.clicked_face))?.0;
    let wet = context.hit.water_source;
    let props = match device.form {
        Form::Solid | Form::Active => return None,
        Form::Horizontal => format!("facing={facing}"),
        Form::Wet if path == "forsaken_idol" => format!("facing={facing},waterlogged={wet}"),
        Form::Wet if path == "gobthumper" => {
            crate::release_block_defaults::gobthumper_native_selector([wet]).into()
        }
        Form::Wet => format!("waterlogged={wet}"),
        Form::PoweredWet if path == "nuclear_siren" => {
            crate::release_block_defaults::nuclear_siren_native_selector([powered, wet]).into()
        }
        Form::PoweredWet => format!("powered={powered},waterlogged={wet}"),
        Form::ActiveWet if path == "abyssal_altar" => {
            crate::release_block_defaults::abyssal_altar_native_selector([
                crate::release_block_defaults::ABYSSAL_ALTAR_ACTIVE,
                wet,
            ])
            .into()
        }
        Form::ActiveWet => format!("active=false,waterlogged={wet}"),
        Form::FacePowered => format!("facing={face},powered={powered}"),
        Form::FaceTurnedWet => format!("facing={face},turned={powered},waterlogged={wet}"),
        Form::Open => format!("open={powered}"),
        Form::Barrel | Form::Oven => {
            let facing = if context.hit.pitch > 45.0 {
                "up"
            } else if context.hit.pitch < -45.0 {
                "down"
            } else {
                facing
            };
            if matches!(device.form, Form::Barrel) {
                format!("facing={facing},open=false")
            } else {
                format!("cookstate=0,facing={facing},powered={powered}")
            }
        }
    };
    content.state(&format!("{id}[{props}]"))
}

fn idol_support_update(props: &str, direction: u8) -> bool {
    facing(props).is_some_and(|side| (2..=5).contains(&side) && usize::from(direction) == (side ^ 1))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(query.state)?;
    let (id, props) = state.split_once('[')?;
    let props = props.strip_suffix(']')?;
    if id == "alexscaves:forsaken_idol" {
        // Placement checks the floor. After placement only the opposite-facing
        // neighbor update can remove an idol whose actual floor is unsupported.
        // Native waterlogged placement already schedules its water on every shape update.
        if idol_support_update(props, query.direction)
            && floor_support("forsaken_idol")?.check_shape(query.world, query.position, 0)
                == Some(false)
        {
            return content.state("minecraft:air");
        }
        return None;
    }
    // These lamps follow a boolean redstone input. The rotating emitter and siren
    // playback use their block entity behaviors.
    if !matches!(id, "alexscaves:siren_light" | "alexscaves:nuclear_siren") {
        return None;
    }
    let powered = query.world.has_neighbor_signal(query.position);
    let before = if powered {
        "powered=false"
    } else {
        "powered=true"
    };
    let after = if powered {
        "powered=true"
    } else {
        "powered=false"
    };
    if state.contains(before) {
        content.state(&state.replace(before, after))
    } else {
        None
    }
}

#[cfg(test)]
mod released_default_tests {
    use super::*;

    #[test]
    fn idol_checks_floor_only_after_the_opposite_horizontal_neighbor_update() {
        for (name, expected) in [("north", 3), ("south", 2), ("west", 5), ("east", 4)] {
            for wet in [false, true] {
                let props = format!("facing={name},waterlogged={wet}");
                for direction in 0..6 {
                    assert_eq!(idol_support_update(&props, direction), direction == expected);
                }
            }
        }
        assert!(!idol_support_update("waterlogged=false", 3));
        assert!(!idol_support_update("facing=up,waterlogged=false", 0));
    }

    #[test]
    fn released_confection_oven_domain_keeps_existing_state_order() {
        let oven = DEVICES
            .iter()
            .find(|device| device.path == "confection_oven")
            .unwrap();
        let expected: Vec<_> = [2, 0, 1, 3, 4, 5]
            .into_iter()
            .flat_map(|face| {
                (0..=2).flat_map(move |cookstate| {
                    [false, true].map(move |powered| {
                        format!(
                            "cookstate={cookstate},facing={},powered={powered}",
                            FACES[face].0
                        )
                    })
                })
            })
            .collect();
        let actual: Vec<_> = oven
            .variants()
            .into_iter()
            .map(|variant| variant.properties)
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), 36);
    }

    #[test]
    fn released_devices_keep_existing_state_order() {
        for (path, expected) in [
            ("gobthumper", &["waterlogged=false", "waterlogged=true"][..]),
            (
                "hologram_projector",
                &["waterlogged=false", "waterlogged=true"][..],
            ),
            ("beholder", &["waterlogged=false", "waterlogged=true"][..]),
            (
                "nuclear_siren",
                &[
                    "powered=false,waterlogged=false",
                    "powered=false,waterlogged=true",
                    "powered=true,waterlogged=false",
                    "powered=true,waterlogged=true",
                ][..],
            ),
            (
                "abyssal_altar",
                &[
                    "active=false,waterlogged=false",
                    "active=false,waterlogged=true",
                    "active=true,waterlogged=false",
                    "active=true,waterlogged=true",
                ][..],
            ),
        ] {
            let device = DEVICES.iter().find(|device| device.path == path).unwrap();
            let actual = device.variants();
            assert_eq!(
                actual
                    .iter()
                    .map(|variant| variant.properties.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            for (index, variant) in actual.iter().enumerate() {
                let wet = index % 2 != 0;
                let active = index >= 2;
                let model = if path == "abyssal_altar" && active {
                    "abyssal_altar_active"
                } else {
                    path
                };
                let expected_physical = if wet {
                    "minecraft:amethyst_cluster[facing=up,waterlogged=true]"
                } else {
                    device.material.template
                };
                assert_eq!(variant.physical, expected_physical);
                assert_eq!(variant.model, format!("alexscaves:block/{model}"));
                assert_eq!((variant.x, variant.y), (0, 0));
                let selector = match path {
                    "gobthumper" => {
                        Some(crate::release_block_defaults::gobthumper_native_selector([
                            wet,
                        ]))
                    }
                    "nuclear_siren" => Some(
                        crate::release_block_defaults::nuclear_siren_native_selector([active, wet]),
                    ),
                    "abyssal_altar" => Some(
                        crate::release_block_defaults::abyssal_altar_native_selector([active, wet]),
                    ),
                    _ => None,
                };
                if let Some(selector) = selector {
                    assert_eq!(selector, expected[index]);
                }
            }
        }
        let idol = DEVICES
            .iter()
            .find(|device| device.path == "forsaken_idol")
            .unwrap();
        let rows = idol.variants();
        assert_eq!(rows.len(), 8);
        let (pairs, remainder) = rows.as_chunks::<2>();
        assert!(remainder.is_empty());
        for ((facing, y), pair) in HORIZONTAL.into_iter().zip(pairs) {
            for (wet, variant) in [false, true].into_iter().zip(pair) {
                assert_eq!(
                    variant.properties,
                    format!("facing={facing},waterlogged={wet}")
                );
                assert_eq!((variant.x, variant.y), (0, y));
            }
        }
    }
}
