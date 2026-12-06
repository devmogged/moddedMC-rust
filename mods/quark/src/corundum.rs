//! CorundumModule's placed blocks, panes, and face-attached clusters.

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_light,
    block_physics::BlockPhysics,
    content::{Block, Content, State, World, WorldExtension, placement},
};

use crate::{BlockSpec, CONTENT, IDENTITY, configure_block, module_enabled, register_pane};

const COLORS: [(&str, &str, u32, &str); 9] = [
    ("red", "Red", 0xff0000, "color_red"),
    ("orange", "Orange", 0xff8000, "color_orange"),
    ("yellow", "Yellow", 0xffff00, "color_yellow"),
    ("green", "Green", 0x00ff00, "color_green"),
    ("blue", "Blue", 0x00ffff, "color_light_blue"),
    ("indigo", "Indigo", 0x0000ff, "color_blue"),
    ("violet", "Violet", 0xff00ff, "color_magenta"),
    ("white", "White", 0xffffff, "snow"),
    ("black", "Black", 0x000000, "color_black"),
];

const FACES: [(&str, i16, i16, [i32; 3]); 6] = [
    ("down", 180, 0, [0, -1, 0]),
    ("up", 0, 0, [0, 1, 0]),
    ("north", 90, 0, [0, 0, -1]),
    ("south", 90, 180, [0, 0, 1]),
    ("west", 90, 270, [-1, 0, 0]),
    ("east", 90, 90, [1, 0, 0]),
];

static ENABLED: OnceLock<bool> = OnceLock::new();
static CLUSTER_FACES: OnceLock<HashMap<u32, usize>> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if *ENABLED.get_or_init(|| module_enabled("corundum.json")) {
        content.require_glass_render()?;
        content.require_beacon_color()?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        block_light::require()?;
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if ENABLED.get() != Some(&true) {
        return Ok(());
    }
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (color, label, rgb, map_color) in COLORS {
        let table = BlockSpec {
            path: "",
            display_name: "",
            physical: "minecraft:glass",
            material_template: "minecraft:amethyst_cluster",
            sound_from: "minecraft:amethyst_block",
            map_color,
            hardness: 0.3,
            blast_resistance: 0.0,
            tool_required: true,
            pillar: false,
        };
        for (id_prefix, label_prefix) in [("", ""), ("waxed_", "Waxed ")] {
            let path = format!("{id_prefix}{color}_corundum");
            let id = format!("quark:{path}");
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name: &format!("{label_prefix}{label} Corundum"),
                    entity: "",
                    item_model: &format!("quark:item/{path}"),
                    states: &[State {
                        properties: "",
                        physical: table.physical,
                        model: &format!("quark:block/{path}"),
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: IDENTITY,
                        shape: &[],
                    }],
                },
                None,
            )?;
            configure_block(content, physics, registry, &id, &table)?;
            content.set_glass_render(registry, &id, false)?;
            content.set_beacon_color(registry, &id, rgb)?;
            light.set_emission(registry, &id, 11)?;
        }

        let pane = format!("{color}_corundum_pane");
        register_pane(
            content,
            physics,
            registry,
            &pane,
            &format!("{label} Corundum Sheet"),
            &table,
        )?;
        for index in 0..32 {
            let properties = crate::pane_properties(index);
            light.set_emission(registry, &format!("quark:{pane}[{properties}]"), 11)?;
        }

        let path = format!("{color}_corundum_cluster");
        let id = format!("quark:{path}");
        register_cluster(content, light, registry, &id, &path, label)?;
        configure_block(
            content,
            physics,
            registry,
            &id,
            &BlockSpec {
                sound_from: "minecraft:amethyst_cluster",
                ..table
            },
        )?;
    }
    Ok(())
}

fn register_cluster(
    content: Content,
    light: block_light::BlockLight,
    registry: &mut Registry<'_>,
    id: &str,
    path: &str,
    label: &str,
) -> Result<(), RegistrationError> {
    let model = format!("quark:block/{path}");
    let variants: [_; 12] = std::array::from_fn(|index| {
        let (face, x, y, _) = FACES[index / 2];
        let water = index % 2 == 1;
        let properties = format!("facing={face},waterlogged={water}");
        let physical = format!("minecraft:amethyst_cluster[{properties}]");
        (properties, physical, x, y)
    });
    let states = variants
        .each_ref()
        .map(|(properties, physical, x, y)| State {
            properties,
            physical,
            model: &model,
            rotating_model: "",
            x: *x,
            y: *y,
            orientation: IDENTITY,
            shape: &[],
        });
    content.add_block(
        registry,
        &Block {
            id,
            display_name: &format!("{label} Corundum Cluster"),
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states: &states,
        },
        None,
    )?;
    for state in &states {
        light.set_emission(registry, &format!("{id}[{}]", state.properties), 11)?;
    }
    placement::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(
            registry,
            id,
            crate::vertical_slabs::select,
            crate::vertical_slabs::replace,
            true,
        )
}

pub(crate) fn place(ctx: placement::Context<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let description = content.describe_state(ctx.hit.default_state)?;
    let (block, _) = description.split_once('[')?;
    let (face, _, _, _) = FACES.get(usize::from(ctx.hit.clicked_face))?;
    let wet = ctx.hit.water_source;
    content.state(&format!("{block}[facing={face},waterlogged={wet}]"))
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    if ENABLED.get() != Some(&true) {
        return true;
    }
    let Some(content) = CONTENT.get() else {
        return true;
    };
    let faces = CLUSTER_FACES.get_or_init(|| {
        let mut names = HashMap::new();
        for (color, _, _, _) in COLORS {
            for (index, (face, _, _, _)) in FACES.iter().enumerate() {
                for wet in [false, true] {
                    if let Some(id) = content.state(&format!(
                        "quark:{color}_corundum_cluster[facing={face},waterlogged={wet}]"
                    )) {
                        names.insert(id, index);
                    }
                }
            }
        }
        names
    });
    let Some(&face) = faces.get(&state) else {
        return true;
    };
    let [x, y, z] = FACES[face].3;
    world.face_sturdy(
        Pos {
            x: pos.x - x,
            y: pos.y - y,
            z: pos.z - z,
        },
        face as u8,
    )
}
