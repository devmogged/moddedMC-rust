use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{Content, NeighborShape, World, placement},
    items,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, register_passive_block, whole_block},
    neodymium::{FACES, relative},
};

const SUNDROP: &str = "alexscaves:sundrop";
const BERRY: &str = "alexscaves:giant_sweetberry";
const RING: &str = "alexscaves:gummy_ring_";
const CANDY: Material = Material {
    template: "minecraft:slime_block",
    hardness: 2.0,
    blast_resistance: 2.0,
    map_color: Some("color_red"),
    sound_from: "minecraft:slime_block",
    tool_required: false,
};

const BERRY_COLLISION: CollisionBox = CollisionBox {
    min: [5.0 / 16.0, 0.0, 5.0 / 16.0],
    max: [11.0 / 16.0, 6.0 / 16.0, 11.0 / 16.0],
};
const BERRY_OUTLINE: CollisionBox = CollisionBox {
    max: [11.0 / 16.0, 15.0 / 16.0, 11.0 / 16.0],
    ..BERRY_COLLISION
};

fn ring_properties(face: usize, floating: bool, liquid: u8) -> String {
    format!(
        "facing={},floating={floating},liquid_logged={liquid}",
        FACES[face].0
    )
}

fn ring_boxes(face: usize, floating: bool) -> Vec<CollisionBox> {
    let axis = FACES[face]
        .1
        .iter()
        .position(|&value| value != 0)
        .unwrap_or(1);
    let (min, max) = match face {
        0 => (0.5, 1.0),
        1 if floating => (-0.25, 0.25),
        1 => (0.0, 0.5),
        2 | 4 => (0.5, 1.0),
        _ => (0.0, 0.5),
    };
    let [a, b] = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let mut base = CollisionBox {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    base.min[axis] = min;
    base.max[axis] = max;
    // The release's down-facing hole has zero height.
    if face == 0 {
        return vec![base];
    }
    let inner_min = 5.0 / 16.0;
    let inner_max = 11.0 / 16.0;
    let mut bars = [base; 4];
    bars[0].max[a] = inner_min;
    bars[1].min[a] = inner_max;
    bars[2].min[a] = inner_min;
    bars[2].max[a] = inner_max;
    bars[2].max[b] = inner_min;
    bars[3].min[a] = inner_min;
    bars[3].max[a] = inner_max;
    bars[3].min[b] = inner_max;
    bars.to_vec()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let sun = [1, 0, 2, 3, 4, 5].map(|face| {
        let (name, _, x, y) = FACES[face];
        let mut variant = whole_block("sundrop", "minecraft:slime_block")
            .with_properties(format!("facing={name}"));
        (variant.x, variant.y) = (x, y);
        variant
    });
    register_passive_block(
        content,
        physics,
        registry,
        ("sundrop", "Sundrop"),
        &sun,
        None,
        Material {
            blast_resistance: 5.0,
            map_color: Some("color_yellow"),
            ..CANDY
        },
    )?;
    let (living, nonliving) = crate::release_block_landings::REBOUND;
    physics.set_landing_bounce(registry, SUNDROP, living, nonliving)?;
    physics.set_landing_damage_multiplier(
        registry,
        SUNDROP,
        crate::release_block_landings::FALL.1,
    )?;
    content.set_block_entityless(registry, SUNDROP)?;
    place.set(
        registry,
        SUNDROP,
        crate::native_place,
        crate::can_replace,
        false,
    )?;
    for variant in &sun {
        light.set_emission(registry, &format!("{SUNDROP}[{}]", variant.properties), 15)?;
    }
    defaults.set(registry, SUNDROP, &Food(5, 0.2).defaults()?)?;

    let mut berries = Vec::with_capacity(16);
    for rotation in 0..8 {
        for wet in [false, true] {
            let physical = format!("minecraft:amethyst_cluster[facing=up,waterlogged={wet}]");
            let model = if rotation % 2 == 0 {
                "giant_sweetberry"
            } else {
                "giant_sweetberry_ne"
            };
            let mut variant = whole_block(model, &physical)
                .with_properties(format!("rotation={rotation},waterlogged={wet}"));
            variant.y = (rotation / 2) * 90;
            berries.push(variant);
        }
    }
    register_passive_block(
        content,
        physics,
        registry,
        ("giant_sweetberry", "Giant Sweetberry"),
        &berries,
        None,
        Material {
            template: "minecraft:amethyst_cluster",
            hardness: 1.0,
            blast_resistance: 1.0,
            sound_from: "minecraft:grass_block",
            ..CANDY
        },
    )?;
    content.set_block_entityless(registry, BERRY)?;
    place.set(
        registry,
        BERRY,
        crate::native_place,
        crate::can_replace,
        true,
    )?;
    for variant in berries {
        let key = format!("{BERRY}[{}]", variant.properties);
        content.set_state_shapes(registry, &key, &[BERRY_COLLISION], &[BERRY_OUTLINE], None)?;
        place.set_water_fill(registry, &key, true)?;
    }
    defaults.set(registry, BERRY, &Food(5, 0.2).defaults()?)?;

    for (color, label) in [
        ("red", "Red"),
        ("green", "Green"),
        ("yellow", "Yellow"),
        ("blue", "Blue"),
        ("pink", "Pink"),
    ] {
        let id = format!("{RING}{color}");
        let path = format!("gummy_ring_{color}");
        let mut variants = Vec::with_capacity(36);
        let mut shapes = Vec::with_capacity(36);
        for face in [1, 0, 2, 3, 4, 5] {
            let (_, _, x, y) = FACES[face];
            let (x, y) = if face == 3 { (90, 180) } else { (x, y) };
            for floating in [false, true] {
                let model = if floating {
                    format!("{path}_floating")
                } else {
                    path.clone()
                };
                for liquid in 0..=2 {
                    let physical = format!(
                        "minecraft:amethyst_cluster[facing=up,waterlogged={}]",
                        liquid == 1
                    );
                    let mut variant = whole_block(&model, &physical)
                        .with_properties(ring_properties(face, floating, liquid));
                    (variant.x, variant.y) = (x, y);
                    variants.push(variant);
                    shapes.push(ring_boxes(face, floating));
                }
            }
        }
        register_passive_block(
            content,
            physics,
            registry,
            (&path, &format!("{label} Gummy Ring")),
            &variants,
            None,
            Material {
                template: "minecraft:amethyst_cluster",
                ..CANDY
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        for face in 0..FACES.len() {
            for floating in [false, true] {
                crate::retained_terrain::register(
                    registry,
                    &id,
                    crate::retained_terrain::SODA,
                    |liquid| ring_properties(face, floating, liquid),
                )?;
            }
        }
        place.set(registry, &id, crate::native_place, crate::can_replace, true)?;
        for (variant, shape) in variants.iter().zip(shapes) {
            let key = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &key, &shape, &shape, None)?;
            place.set_water_fill(registry, &key, true)?;
        }
        defaults.set(registry, &id, &Food(3, 0.15).defaults()?)?;
    }
    Ok(())
}

fn ring_state(id: &str, world: World<'_>, pos: Pos, face: usize, liquid: u8) -> Option<u32> {
    let floating = if liquid == 0 && face == 1 {
        world.fluid_id(relative(pos, 0))? != "minecraft:empty"
    } else {
        false
    };
    CONTENT.get()?.state(&format!(
        "{id}[{}]",
        ring_properties(face, floating, liquid)
    ))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(context.hit.default_state)?;
    let (id, _) = state.split_once('[')?;
    let face = usize::from(context.hit.clicked_face);
    let wet = context.hit.water_source;
    let pos = context.hit.position;
    let world = context.world;
    match id {
        SUNDROP => content.state(&format!("{id}[facing={}]", FACES.get(face)?.0)),
        BERRY if world.face_sturdy(relative(pos, 0), 1) => {
            let rotation = ((context.hit.yaw / 45.0 + 0.5).floor() as i32).rem_euclid(8);
            content.state(&format!("{id}[rotation={rotation},waterlogged={wet}]"))
        }
        BERRY => Some(UNLOADED_STATE),
        id if id.starts_with(RING) => ring_state(
            id,
            world,
            pos,
            face,
            crate::retained_terrain::placing(context, crate::retained_terrain::SODA),
        ),
        _ => None,
    }
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let described = CONTENT.get()?.describe_state(state)?;
    described
        .starts_with("alexscaves:giant_sweetberry[")
        .then(|| world.face_sturdy(relative(pos, 0), 1))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(query.state)?;
    let (id, props) = state.strip_suffix(']')?.split_once('[')?;
    if id == BERRY
        && query.direction == 0
        && !query.world.face_sturdy(relative(query.position, 0), 1)
    {
        return content.state(if props.contains("waterlogged=true") {
            "minecraft:water[level=0]"
        } else {
            "minecraft:air"
        });
    }
    if id.starts_with(RING) {
        let name = props
            .split(',')
            .find_map(|property| property.strip_prefix("facing="))?;
        let face = FACES.iter().position(|&(facing, ..)| facing == name)?;
        let liquid = props
            .split(',')
            .find_map(|property| property.strip_prefix("liquid_logged="))?
            .parse()
            .ok()?;
        return ring_state(id, query.world, query.position, face, liquid)
            .filter(|&next| next != query.state);
    }
    None
}
