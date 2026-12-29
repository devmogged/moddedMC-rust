use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{Content, NeighborShape, VanillaPillarSelectors, World, placement},
};

use crate::{
    CONTENT,
    galena::{Material, register_block, whole_block},
    neodymium::{FACES, relative},
};

const RAIL: &str = "alexscaves:magnetic_levitation_rail";
const ROD: &str = "alexscaves:uranium_rod";
const TORCH: &str = "alexscaves:bioluminescent_torch";
const WALL_TORCH: &str = "alexscaves:bioluminescent_wall_torch";
const RAIL_TEMPLATE: &str = "minecraft:rail";
const CLUSTER_TEMPLATE: &str = "minecraft:amethyst_cluster";

const fn bounds(min: [u8; 3], max: [u8; 3]) -> CollisionBox {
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

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let base = Material {
        template: RAIL_TEMPLATE,
        hardness: 0.7,
        blast_resistance: 0.7,
        map_color: None,
        sound_from: "minecraft:iron_block",
        tool_required: false,
    };
    let mut rails = Vec::with_capacity(12);
    for (shape, model, rotation) in [
        ("north_south", "magnetic_levitation_rail", 0),
        ("east_west", "magnetic_levitation_rail", 90),
        ("ascending_north", "magnetic_levitation_rail_raised_ne", 0),
        ("ascending_east", "magnetic_levitation_rail_raised_ne", 90),
        ("ascending_south", "magnetic_levitation_rail_raised_sw", 0),
        ("ascending_west", "magnetic_levitation_rail_raised_sw", 90),
    ] {
        for wet in [false, true] {
            let props = format!("shape={shape},waterlogged={wet}");
            let mut variant =
                whole_block(model, &format!("{RAIL_TEMPLATE}[{props}]")).with_properties(props);
            variant.y = rotation;
            rails.push(variant);
        }
    }
    register_block(
        content,
        physics,
        registry,
        ("magnetic_levitation_rail", "Magnetic Levitation Rail"),
        &rails,
        None,
        base,
    )?;
    content.set_block_entityless(registry, RAIL)?;
    place.set(
        registry,
        RAIL,
        crate::native_place,
        crate::can_replace,
        true,
    )?;
    for variant in rails {
        let selector = format!("{RAIL}[{}]", variant.properties);
        place.set_water_fill(registry, &selector, true)?;
        light.set_emission(registry, &selector, 3)?;
    }

    let mut rods = Vec::with_capacity(9);
    let mut shapes = Vec::with_capacity(9);
    for row in VanillaPillarSelectors::Y_X_Z {
        let axis = row.axis_index;
        let mut stem_lo = [6; 3];
        let mut stem_hi = [10; 3];
        stem_lo[axis] = 2;
        stem_hi[axis] = 14;
        let mut bottom_lo = [5; 3];
        let mut bottom_hi = [11; 3];
        bottom_lo[axis] = 0;
        bottom_hi[axis] = 2;
        let mut top_lo = [5; 3];
        let mut top_hi = [11; 3];
        top_lo[axis] = 14;
        top_hi[axis] = 16;
        let shape = [
            bounds(stem_lo, stem_hi),
            bounds(bottom_lo, bottom_hi),
            bounds(top_lo, top_hi),
        ];
        for liquid in 0..=2 {
            let mut variant = whole_block(
                "uranium_rod",
                &format!("{CLUSTER_TEMPLATE}[facing=up,waterlogged={}]", liquid == 1),
            )
            .with_properties(format!("{},liquid_logged={liquid}", row.properties));
            (variant.x, variant.y) = (row.x, row.y);
            rods.push(variant);
            shapes.push(shape);
        }
    }
    register_block(
        content,
        physics,
        registry,
        ("uranium_rod", "Uranium Rod"),
        &rods,
        None,
        Material {
            template: CLUSTER_TEMPLATE,
            hardness: 1.5,
            blast_resistance: 1.5,
            map_color: Some("color_light_green"),
            ..base
        },
    )?;
    content.set_block_entityless(registry, ROD)?;
    place.set(registry, ROD, crate::native_place, crate::can_replace, true)?;
    for (variant, shape) in rods.iter().zip(shapes) {
        let selector = format!("{ROD}[{}]", variant.properties);
        light.set_emission(registry, &selector, 9)?;
        place.set_water_fill(registry, &selector, true)?;
        content.set_state_shapes(registry, &selector, &shape, &shape, None)?;
    }

    let mut standing = Vec::with_capacity(2);
    let mut wall = Vec::with_capacity(8);
    let mut wall_shapes = Vec::with_capacity(8);
    for wet in [false, true] {
        let physical = if wet {
            "minecraft:tube_coral_fan[waterlogged=true]"
        } else {
            "minecraft:torch"
        };
        standing.push(
            whole_block("bioluminescent_torch", physical)
                .with_properties(format!("waterlogged={wet}")),
        );
        for (face, y, outline) in [
            (2, 270, bounds([5, 3, 11], [11, 13, 16])),
            (5, 0, bounds([0, 3, 5], [5, 13, 11])),
            (3, 90, bounds([5, 3, 0], [11, 13, 5])),
            (4, 180, bounds([11, 3, 5], [16, 13, 11])),
        ] {
            let mut variant = whole_block("bioluminescent_wall_torch", physical)
                .with_properties(format!("facing={},waterlogged={wet}", FACES[face].0));
            variant.y = y;
            wall.push(variant);
            wall_shapes.push(outline);
        }
    }
    let material = Material {
        template: "minecraft:torch",
        hardness: 0.0,
        blast_resistance: 0.0,
        map_color: Some("sand"),
        sound_from: "minecraft:oak_planks",
        tool_required: false,
    };
    for (path, name, id, variants, shapes) in [
        (
            "bioluminescent_torch",
            "Bioluminescent Torch",
            TORCH,
            standing,
            vec![bounds([6, 0, 6], [10, 10, 10]); 2],
        ),
        (
            "bioluminescent_wall_torch",
            "Bioluminescent Wall Torch",
            WALL_TORCH,
            wall,
            wall_shapes,
        ),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            material,
        )?;
        content.set_block_entityless(registry, id)?;
        if id == WALL_TORCH {
            content.set_block_itemless(registry, id, Some(TORCH))?;
        } else {
            place.set(registry, id, crate::native_place, crate::can_replace, true)?;
        }
        for (variant, outline) in variants.iter().zip(shapes) {
            let selector = format!("{id}[{}]", variant.properties);
            light.set_emission(registry, &selector, 15)?;
            place.set_water_fill(registry, &selector, true)?;
            content.set_state_shapes(registry, &selector, &[], &[outline], None)?;
        }
    }
    Ok(())
}

fn describe(state: u32) -> Option<(String, String)> {
    let state = CONTENT.get()?.describe_state(state)?;
    let (id, props) = state.strip_suffix(']')?.split_once('[')?;
    Some((id.to_owned(), props.to_owned()))
}

fn mount_face(props: &str) -> Option<usize> {
    let name = props
        .split(',')
        .find_map(|value| value.strip_prefix("facing="))?;
    FACES.iter().position(|&(face, ..)| face == name)
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (id, props) = describe(state)?;
    match id.as_str() {
        RAIL | TORCH => world.center_support(relative(pos, 0), 1),
        WALL_TORCH => {
            let face = mount_face(&props)?;
            Some(world.face_sturdy(relative(pos, face ^ 1), face as u8))
        }
        _ => None,
    }
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (id, _) = describe(context.hit.default_state)?;
    let content = CONTENT.get()?;
    let wet = context.hit.water_source;
    let props = match id.as_str() {
        RAIL => {
            let shape = if ((context.hit.yaw / 90.0 + 0.5).floor() as i32) & 1 == 0 {
                "north_south"
            } else {
                "east_west"
            };
            format!("shape={shape},waterlogged={wet}")
        }
        ROD => {
            let axis = ["y", "y", "z", "z", "x", "x"].get(usize::from(context.hit.clicked_face))?;
            format!("axis={axis},liquid_logged={}", u8::from(wet))
        }
        TORCH => format!("waterlogged={wet}"),
        _ => return None,
    };
    let state = content.state(&format!("{id}[{props}]"))?;
    if survives(context.world, context.hit.position, state) == Some(false) {
        return Some(UNLOADED_STATE);
    }
    Some(state)
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let (id, props) = describe(query.state)?;
    if !matches!(id.as_str(), RAIL | TORCH | WALL_TORCH)
        || survives(query.world, query.position, query.state) != Some(false)
    {
        return None;
    }
    CONTENT.get()?.state(if props.contains("waterlogged=true") {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    })
}
