//! CorundumModule's placed blocks, panes, and face-attached clusters.

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_light,
    block_physics::BlockPhysics,
    content::{Block, BlockUpdate, Content, State, UPDATE_ALL, World, WorldExtension, placement},
};

use crate::{BlockSpec, CONTENT, IDENTITY, configure_block, module_enabled, register_pane};

pub(crate) const COLORS: [(&str, &str, u32, &str); 9] = [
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

pub(crate) const FACES: [(&str, i16, i16, [i32; 3]); 6] = [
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
        let chance = std::fs::read_to_string(moddedmc_api::data_dir().join("corundum.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|v| i32::try_from(v["caveCrystalGrowthChance"].as_i64()?).ok())
            .unwrap_or(5);
        if chance > 0 {
            content.require_random_tick()?;
            content.require_extension(WorldExtension::Random)?;
            content.require_extension(WorldExtension::CompareTransition)?;
            let _ = GROWTH.set(chance);
        }
        content.require_glass_render()?;
        content.require_beacon_color()?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        block_light::require()?;
    }
    Ok(())
}

pub(crate) fn enabled() -> bool {
    ENABLED.get() == Some(&true)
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

pub(crate) fn place(ctx: placement::Context<'_>, block: &str) -> Option<u32> {
    let content = CONTENT.get()?;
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

// CorundumBlock.canGrow and randomTick in Quark 4.1-490.
static GROWTH: OnceLock<i32> = OnceLock::new();
static GROWERS: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();

fn growers() -> impl Iterator<Item = (&'static str, String)> {
    COLORS
        .into_iter()
        .map(|(color, ..)| (color, format!("quark:{color}_corundum")))
}

pub(crate) fn random_tick_blocks() -> Vec<String> {
    if GROWTH.get().is_some() {
        growers().map(|(_, id)| id).collect()
    } else {
        Vec::new()
    }
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    let Some((&chance, content)) = GROWTH.get().zip(CONTENT.get()) else {
        return;
    };
    if pos.y >= 24 {
        return;
    }
    let ids = GROWERS.get_or_init(|| {
        growers()
            .filter_map(|(color, id)| Some((content.state(&id)?, color)))
            .collect()
    });
    let Some(&color) = ids.get(&state) else {
        return;
    };
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let empty = |at| world.block_state(at).filter(|s| air.contains(&Some(*s)));
    let above = pos.offset(0, 1, 0);
    let Some(old) = empty(above) else {
        return;
    };
    if (1..=3).all(|n| world.block_state(pos.offset(0, -n, 0)) == Some(state))
        || world.block_state(pos) != Some(state)
        || world.random_int(chance) != Some(0)
    {
        return;
    }
    let below = world.block_state(pos.offset(0, -1, 0));
    let place = |position, expected, next| {
        world.compare_transition(
            BlockUpdate {
                position,
                state: next,
                flags: UPDATE_ALL,
            },
            expected,
            None,
        )
    };
    if !place(above, old, state) {
        return;
    }
    if crate::spiral_spires::renewable()
        && let Some(crystal) = content.state("quark:myalite_crystal")
        && below == Some(crystal)
    {
        place(pos, state, crystal);
        return;
    }
    // Direction.values order matters. Occupied faces do not draw a roll.
    for (face, _, _, [x, y, z]) in FACES {
        let target = above.offset(x, y, z);
        if let Some(old) = empty(target)
            && world.random_int(3) == Some(0)
            && let Some(cluster) = content.state(&format!(
                "quark:{color}_corundum_cluster[facing={face},waterlogged=false]"
            ))
        {
            place(target, old, cluster);
        }
    }
}
