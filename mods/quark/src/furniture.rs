//! Static StoolBlock and HollowPillarBlock models, states and physical properties.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, ShapeBox, State, WorldExtension, placement},
};

use crate::{CONTENT, IDENTITY, module_enabled};

const STOOLS: [(&str, &str); 16] = [
    ("white", "White"),
    ("orange", "Orange"),
    ("magenta", "Magenta"),
    ("light_blue", "Light Blue"),
    ("yellow", "Yellow"),
    ("lime", "Lime"),
    ("pink", "Pink"),
    ("gray", "Gray"),
    ("light_gray", "Light Gray"),
    ("cyan", "Cyan"),
    ("purple", "Purple"),
    ("blue", "Blue"),
    ("brown", "Brown"),
    ("green", "Green"),
    ("red", "Red"),
    ("black", "Black"),
];

struct Log {
    source: &'static str,
    display: &'static str,
    woodset: Option<(&'static str, &'static str)>,
}

const LOGS: [Log; 13] = [
    Log {
        source: "oak_log",
        display: "Hollow Oak Log",
        woodset: None,
    },
    Log {
        source: "spruce_log",
        display: "Hollow Spruce Log",
        woodset: None,
    },
    Log {
        source: "birch_log",
        display: "Hollow Birch Log",
        woodset: None,
    },
    Log {
        source: "jungle_log",
        display: "Hollow Jungle Log",
        woodset: None,
    },
    Log {
        source: "acacia_log",
        display: "Hollow Acacia Log",
        woodset: None,
    },
    Log {
        source: "dark_oak_log",
        display: "Hollow Dark Oak Log",
        woodset: None,
    },
    Log {
        source: "mangrove_log",
        display: "Hollow Mangrove Log",
        woodset: None,
    },
    Log {
        source: "cherry_log",
        display: "Hollow Cherry Log",
        woodset: None,
    },
    Log {
        source: "crimson_stem",
        display: "Hollow Crimson Stem",
        woodset: None,
    },
    Log {
        source: "warped_stem",
        display: "Hollow Warped Stem",
        woodset: None,
    },
    Log {
        source: "ancient_log",
        display: "Hollow Ashen Log",
        woodset: Some(("ancient-wood.json", "terracotta_white")),
    },
    Log {
        source: "azalea_log",
        display: "Hollow Azalea Log",
        woodset: Some(("azalea-wood.json", "color_light_green")),
    },
    Log {
        source: "blossom_log",
        display: "Hollow Trumpet Log",
        woodset: Some(("blossom-trees.json", "color_red")),
    },
];

const MOTION_AXES: [(&str, i16, i16, usize, u8); 3] = [
    ("y", 0, 0, 1, 0b111100),
    ("z", 90, 0, 2, 0b110011),
    ("x", 90, 90, 0, 0b001111),
];

const WET_TEMPLATES: [&str; 2] = [
    "minecraft:copper_grate[waterlogged=false]",
    "minecraft:copper_grate[waterlogged=true]",
];

const fn voxels(min: [i16; 3], max: [i16; 3]) -> ShapeBox {
    ShapeBox { min, max }
}

fn hollow_shape(axis: usize) -> [ShapeBox; 4] {
    let orthogonal = [(axis + 1) % 3, (axis + 2) % 3];
    std::array::from_fn(|index| {
        let side = orthogonal[index / 2];
        let mut min = [0; 3];
        let mut max = [16; 3];
        if index % 2 == 0 {
            max[side] = 2;
        } else {
            min[side] = 14;
        }
        voxels(min, max)
    })
}

fn stool_shape(big: bool) -> [ShapeBox; 5] {
    let base = if big { 8 } else { 1 };
    [
        voxels([0, base, 0], [16, base + 8, 16]),
        voxels([0, 0, 0], [4, base, 4]),
        voxels([12, 0, 0], [16, base, 4]),
        voxels([0, 0, 12], [4, base, 16]),
        voxels([12, 0, 12], [16, base, 16]),
    ]
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_block_entityless()?;
    content.require_comparator_output()?;
    content.require_extension(WorldExtension::DescribeState)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if module_enabled("hollow-logs.json") {
        let shapes = MOTION_AXES.map(|(_, _, _, axis, _)| hollow_shape(axis));
        for log in &LOGS {
            if log
                .woodset
                .is_some_and(|(module, _)| !module_enabled(module))
            {
                continue;
            }
            let path = format!("hollow_{}", log.source);
            let id = format!("quark:{path}");
            let model = format!("quark:block/{path}");
            let horizontal = format!("{model}_horizontal");
            let item_model = format!("quark:item/{path}");
            let selectors = MOTION_AXES
                .iter()
                .flat_map(|(axis, ..)| {
                    [false, true].map(move |wet| format!("axis={axis},waterlogged={wet}"))
                })
                .collect::<Vec<_>>();
            let states = selectors
                .iter()
                .enumerate()
                .map(|(index, properties)| {
                    let (axis, x, y, ..) = MOTION_AXES[index / 2];
                    State {
                        properties,
                        physical: WET_TEMPLATES[index % 2],
                        model: if axis == "y" { &model } else { &horizontal },
                        rotating_model: "",
                        x,
                        y,
                        orientation: IDENTITY,
                        shape: &shapes[index / 2],
                    }
                })
                .collect::<Vec<_>>();
            content.add_block(
                reg,
                &Block {
                    id: &id,
                    display_name: log.display,
                    entity: "",
                    item_model: &item_model,
                    states: &states,
                },
                None,
            )?;
            content.set_block_entityless(reg, &id)?;
            let template = log.woodset.map_or_else(
                || format!("minecraft:{}", log.source),
                |_| "minecraft:oak_log".into(),
            );
            content.set_block_material(
                reg,
                &id,
                &BlockMaterial {
                    template: &template,
                    hardness: Some(2.0),
                    map_color: log.woodset.map(|(_, color)| color),
                },
            )?;
            physics.set(reg, &id, 2.0, 2.0, false, &template)?;
            let burnable = log.source.ends_with("_log");
            fire.set(reg, &id, 0, 0, burnable, false)?;
            for (index, props) in selectors.iter().enumerate() {
                let (_, _, _, _, support) = MOTION_AXES[index / 2];
                placement.set_face_support(reg, &format!("{id}[{props}]"), support)?;
            }
            placement.set(
                reg,
                &id,
                crate::vertical_slabs::select,
                crate::vertical_slabs::replace,
                true,
            )?;
        }
    }

    if module_enabled("stools.json") {
        let shapes = [false, true].map(stool_shape);
        for (color, name) in STOOLS {
            let path = format!("{color}_stool");
            let id = format!("quark:{path}");
            let item_model = format!("quark:item/{path}");
            let models = [
                format!("quark:block/{path}"),
                format!("quark:block/{color}_big_stool"),
            ];
            let selectors: [String; 8] = std::array::from_fn(|index| {
                let big = index & 4 != 0;
                let occupied = index & 2 != 0;
                let wet = index & 1 != 0;
                format!("big={big},sat_in={occupied},waterlogged={wet}")
            });
            let states = std::array::from_fn::<_, 8, _>(|index| State {
                properties: &selectors[index],
                physical: WET_TEMPLATES[index % 2],
                model: &models[index / 4],
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &shapes[index / 4],
            });
            content.add_block(
                reg,
                &Block {
                    id: &id,
                    display_name: &format!("{name} Stool"),
                    entity: "",
                    item_model: &item_model,
                    states: &states,
                },
                None,
            )?;
            content.set_block_entityless(reg, &id)?;
            content.set_block_material(
                reg,
                &id,
                &BlockMaterial {
                    template: &format!("minecraft:{color}_wool"),
                    hardness: Some(0.2),
                    map_color: None,
                },
            )?;
            physics.set(reg, &id, 0.2, 0.2, false, "minecraft:oak_planks")?;
            physics.set_landing_damage_multiplier(reg, &id, 0.5)?;
            fire.set(reg, &id, 0, 0, true, false)?;
            for (index, props) in selectors.iter().enumerate() {
                let strength = if index & 2 == 0 { 0 } else { 15 };
                content.set_comparator_output(reg, &format!("{id}[{props}]"), strength)?;
            }
            placement.set(
                reg,
                &id,
                crate::vertical_slabs::select,
                crate::vertical_slabs::replace,
                true,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn place(ctx: &placement::Context<'_>, block: &str) -> Option<u32> {
    let content = CONTENT.get()?;
    let wet = ctx.hit.water_source;
    if block.starts_with("quark:hollow_") {
        let (axis, ..) = MOTION_AXES.get(usize::from(ctx.hit.clicked_face) / 2)?;
        return content.state(&format!("{block}[axis={axis},waterlogged={wet}]"));
    }
    if block.ends_with("_stool") {
        return content.state(&format!(
            "{block}[big=false,sat_in=false,waterlogged={wet}]"
        ));
    }
    None
}
