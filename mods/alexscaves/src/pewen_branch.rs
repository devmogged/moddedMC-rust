use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::BlockPhysics,
    content::{Content, NeighborShape, World, placement},
};

use crate::{
    CONTENT,
    galena::{Material, register_block, whole_block},
};

const ID: &str = "alexscaves:pewen_branch";
pub(crate) const OFFSETS: [(i32, i32); 8] = [
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
];
const FULL: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};

fn properties(rotation: usize, pines: bool, wet: bool) -> String {
    format!("pines={pines},rotation={rotation},waterlogged={wet}")
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const TEMPLATE: &str = "minecraft:amethyst_cluster";
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let mut variants = Vec::with_capacity(32);
    let mut shapes = Vec::with_capacity(32);
    for rotation in 0..8 {
        for pines in [true, false] {
            let diagonal = rotation % 2 == 1;
            let model = match (diagonal, pines) {
                (false, false) => "pewen_branch",
                (false, true) => "pewen_branch_pines",
                (true, false) => "pewen_branch_ne",
                (true, true) => "pewen_branch_ne_pines",
            };
            let (x, z) = match rotation % 4 {
                0 => (0.375, 0.0),
                2 => (0.0, 0.375),
                _ => (0.0, 0.0),
            };
            let shape = CollisionBox {
                min: [x, 0.125, z],
                max: [1.0 - x, 0.375, 1.0 - z],
            };
            for wet in [false, true] {
                let physical = format!("{TEMPLATE}[facing=up,waterlogged={wet}]");
                let mut variant =
                    whole_block(model, &physical).with_properties(properties(rotation, pines, wet));
                variant.y = (rotation / 2) as i16 * 90;
                variants.push(variant);
                shapes.push(shape);
            }
        }
    }
    register_block(
        content,
        physics,
        registry,
        ("pewen_branch", "Pewen Branch"),
        &variants,
        None,
        Material {
            template: TEMPLATE,
            hardness: 1.0,
            blast_resistance: 1.0,
            map_color: Some("color_green"),
            sound_from: "minecraft:grass_block",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, ID)?;
    place.set(registry, ID, crate::native_place, crate::can_replace, true)?;
    for (variant, shape) in variants.iter().zip(shapes) {
        let selector = format!("{ID}[{}]", variant.properties);
        content.set_state_shapes(registry, &selector, &[shape], &[shape], None)?;
        place.set_water_fill(registry, &selector, true)?;
    }
    Ok(())
}

fn describe(state: u32) -> Option<(usize, bool)> {
    let value = CONTENT.get()?.describe_state(state)?;
    let mut props = value
        .strip_prefix("alexscaves:pewen_branch[")?
        .strip_suffix(']')?
        .split(',');
    let rotation = props.nth(1)?.strip_prefix("rotation=")?.parse().ok()?;
    let wet = props.next()?.strip_prefix("waterlogged=")?.parse().ok()?;
    Some((rotation, wet))
}

fn branch_at(world: World<'_>, pos: Pos) -> bool {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    describe(state[0]).is_some()
}

fn neighbor(pos: Pos, rotation: usize) -> Pos {
    let (x, z) = OFFSETS[rotation];
    Pos {
        x: pos.x + x,
        z: pos.z + z,
        ..pos
    }
}

fn supported(world: World<'_>, pos: Pos, rotation: usize) -> bool {
    let base = neighbor(pos, rotation);
    branch_at(world, base)
        || world
            .collision_shape(base)
            .is_some_and(|shape| shape == [FULL])
}

fn branch_state(world: World<'_>, pos: Pos, rotation: usize, wet: bool) -> Option<u32> {
    let pines = !branch_at(world, neighbor(pos, (rotation + 4) % 8));
    CONTENT
        .get()?
        .state(&format!("{ID}[{}]", properties(rotation, pines, wet)))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    describe(context.hit.default_state)?;
    let start = ((context.hit.yaw / 45.0 + 0.5).floor() as i32).rem_euclid(8) as usize;
    let pos = context.hit.position;
    let world = context.world;
    let Some(rotation) = (0..8)
        .map(|offset| (start + offset) % 8)
        .find(|&rotation| supported(world, pos, rotation))
    else {
        return Some(UNLOADED_STATE);
    };
    branch_state(world, pos, rotation, context.hit.water_source)
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (rotation, _) = describe(state)?;
    Some(supported(world, pos, rotation))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let (rotation, wet) = describe(query.state)?;
    if !supported(query.world, query.position, rotation) {
        return CONTENT.get()?.state(if wet {
            "minecraft:water[level=0]"
        } else {
            "minecraft:air"
        });
    }
    branch_state(query.world, query.position, rotation, wet).filter(|&next| next != query.state)
}
