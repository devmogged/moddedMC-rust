//! Placeable Glimmering Weald and Chorus Vegetation blocks.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_fire, block_light,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, Placement, State, World},
    items, tags,
};

use crate::{CONTENT, IDENTITY, module_enabled, potted_plants};

const GROWTH: &[(&str, &str, &str, &str, u8, f32)] = &[
    (
        "glow_shroom",
        "Glow Shroom",
        "red_mushroom",
        "glow_shroom",
        10,
        0.65,
    ),
    (
        "glow_lichen_growth",
        "Glow Lichen Growth",
        "glow_lichen",
        "glow_lichen_growth",
        8,
        0.5,
    ),
];

const CHORUS: &[(&str, &str, &str, &str, u8, f32)] = &[
    (
        "chorus_weeds",
        "Chorus Weeds",
        "short_grass",
        "chorus_weed0",
        0,
        0.0,
    ),
    (
        "chorus_twist",
        "Chorus Twist",
        "short_grass",
        "chorus_twist",
        0,
        0.0,
    ),
];

const SMALL: CollisionBox = CollisionBox {
    min: [5.0 / 16.0, 0.0, 5.0 / 16.0],
    max: [11.0 / 16.0, 6.0 / 16.0, 11.0 / 16.0],
};

const CHORUS_SHAPE: CollisionBox = CollisionBox {
    min: [2.0 / 16.0, 0.0, 2.0 / 16.0],
    max: [14.0 / 16.0, 13.0 / 16.0, 14.0 / 16.0],
};

const RING: &str = "quark:glow_shroom_ring";
const SIDES: [(&str, i16, i32, i32, CollisionBox); 4] = [
    ("north", 0, 0, -1, ring_shape(0.0, 5.0 / 16.0, 1.0, 1.0)),
    ("south", 180, 0, 1, ring_shape(0.0, 0.0, 1.0, 11.0 / 16.0)),
    ("west", 270, -1, 0, ring_shape(5.0 / 16.0, 0.0, 1.0, 1.0)),
    ("east", 90, 1, 0, ring_shape(0.0, 0.0, 11.0 / 16.0, 1.0)),
];

const fn ring_shape(x0: f64, z0: f64, x1: f64, z1: f64) -> CollisionBox {
    CollisionBox {
        min: [x0, 4.0 / 16.0, z0],
        max: [x1, 12.0 / 16.0, z1],
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let compost =
        items::require_compostability().map_err(|_| RegistrationError::InvalidDefinition)?;
    let glimmering = module_enabled("glimmering-weald.json");
    let chorus = module_enabled("chorus-vegetation.json");
    for &(path, name, template, model, emission, compost_chance) in GROWTH
        .iter()
        .filter(|_| glimmering)
        .chain(CHORUS.iter().filter(|_| chorus))
    {
        let id = format!("quark:{path}");
        let physical = if path == "glow_lichen_growth" {
            "minecraft:short_grass".to_owned()
        } else {
            format!("minecraft:{template}")
        };
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: &format!("quark:item/{path}"),
                states: &[State {
                    properties: "",
                    physical: &physical,
                    model: &format!("quark:block/{model}"),
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        content.skip_tick_events(reg, &id)?;
        let is_chorus = path.starts_with("chorus_");
        content.set_state_shapes(
            reg,
            &id,
            &[],
            &[if is_chorus { CHORUS_SHAPE } else { SMALL }],
            None,
        )?;
        let strength = if path == "glow_lichen_growth" {
            0.2
        } else {
            0.0
        };
        physics.set(
            reg,
            &id,
            strength,
            strength,
            false,
            &format!("minecraft:{template}"),
        )?;
        if is_chorus {
            fire.set(reg, &id, 0, 0, true, false)?;
        }
        if compost_chance != 0.0 {
            compost.register(reg, &id, compost_chance)?;
        }
        potted_plants::register_pot(content, reg, path, &format!("Potted {name}"), &id)?;
        if emission != 0 {
            light.set_emission(reg, &id, emission)?;
            light.set_emission(reg, &format!("quark:potted_{path}"), emission)?;
        }
    }
    if !glimmering {
        return Ok(());
    }
    let selectors: [_; 8] = std::array::from_fn(|i| {
        let (facing, y, _, _, shape) = SIDES[i / 2];
        let waterlogged = i % 2 == 1;
        let properties = format!("facing={facing},waterlogged={waterlogged}");
        let physical = format!("minecraft:dead_tube_coral_wall_fan[{properties}]");
        (properties, physical, y, shape)
    });
    let states = selectors
        .each_ref()
        .map(|(properties, physical, y, _)| State {
            properties,
            physical,
            model: "quark:block/glow_shroom_ring",
            rotating_model: "",
            x: 0,
            y: *y,
            orientation: IDENTITY,
            shape: &[],
        });
    content.add_block(
        reg,
        &Block {
            id: RING,
            display_name: "Glow Shroom Ring",
            entity: "",
            item_model: "quark:item/glow_shroom_ring",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    content.set_block_entityless(reg, RING)?;
    content.skip_tick_events(reg, RING)?;
    content.set_block_material(
        reg,
        RING,
        &BlockMaterial {
            template: "minecraft:dead_tube_coral_wall_fan",
            hardness: None,
            map_color: Some("color_light_gray"),
        },
    )?;
    physics.set(reg, RING, 0.0, 0.0, false, "minecraft:crimson_fungus")?;
    for (properties, _, _, shape) in selectors {
        content.set_state_shapes(reg, &format!("{RING}[{properties}]"), &[], &[shape], None)?;
    }
    compost.register(reg, RING, 0.65)?;

    for (path, name, model, emission) in [
        (
            "glow_shroom_block",
            "Glow Shroom Block",
            "glow_shroom_block_side",
            12,
        ),
        (
            "glow_shroom_stem",
            "Glow Shroom Stem",
            "glow_shroom_stem",
            0,
        ),
    ] {
        let id = format!("quark:{path}");
        let model = format!("quark:block/{model}");
        let selectors = std::array::from_fn::<_, 64, _>(|i| {
            let side = |bit: usize| i & (1usize << bit) == 0usize;
            let properties = format!(
                "down={},east={},north={},south={},up={},west={}",
                side(0),
                side(1),
                side(2),
                side(3),
                side(4),
                side(5),
            );
            let physical = format!("minecraft:red_mushroom_block[{properties}]");
            (properties, physical)
        });
        let states = selectors.each_ref().map(|(properties, physical)| State {
            properties,
            physical,
            model: &model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        });
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        content.skip_tick_events(reg, &id)?;
        content.set_multipart_model(reg, &id)?;
        physics.set(reg, &id, 0.2, 0.2, false, "minecraft:red_mushroom_block")?;
        fire.set(reg, &id, 0, 0, false, false)?;
        compost.register(reg, &id, 0.65)?;
        if emission != 0 {
            for (properties, _) in &selectors {
                light.set_emission(reg, &format!("{id}[{properties}]"), emission)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn can_survive(world: World<'_>, position: Pos, state: u32) -> bool {
    let Some(content) = CONTENT.get() else {
        return true;
    };
    let Some(description) = content.describe_state(state) else {
        return true;
    };
    let id = description.split('[').next().unwrap_or(&description);
    let support = Pos {
        y: position.y - 1,
        ..position
    };
    match id {
        "quark:glow_lichen_growth" => world.face_sturdy(support, 1),
        "quark:glow_shroom" | "quark:chorus_weeds" | "quark:chorus_twist" => {
            let mut below = [0];
            if !world.read(&[support], &mut below) {
                return false;
            }
            let Some(description) = content.describe_state(below[0]) else {
                return false;
            };
            let below = description.split('[').next().unwrap_or(&description);
            if id == "quark:glow_shroom" {
                tags::require().is_ok_and(|tags| {
                    tags.contains("block", "quark:glow_shroom_may_place_on", below)
                })
            } else {
                below == "minecraft:end_stone"
            }
        }
        RING => SIDES
            .iter()
            .enumerate()
            .any(|(side, (name, _, dx, dz, _))| {
                description.contains(&format!("facing={name},"))
                    && world.face_sturdy(
                        Pos {
                            x: position.x - dx,
                            z: position.z - dz,
                            ..position
                        },
                        2 + side as u8,
                    )
            }),
        _ => true,
    }
}

pub(crate) fn place_ring(place: &Placement<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    if content.state("quark:glow_shroom_ring[facing=north,waterlogged=false]") != Some(place.state)
    {
        return None;
    }
    let (face, _, _, _, _) = SIDES.get(usize::from(place.face).checked_sub(2)?)?;
    let waterlogged = place.world.fluid_id(place.position).as_deref() == Some("minecraft:water");
    content.state(&format!("{RING}[facing={face},waterlogged={waterlogged}]"))
}
