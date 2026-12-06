use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_physics::BlockPhysics,
    block_ticks::{self, BlockTicks, ScheduledBlock},
    content::{Content, NeighborShape, World, placement},
};

use crate::{
    CONTENT,
    catalog::{ABYSSMARINE, axis_variants, walls},
    galena::{Variant, register_block, slabs, stair_variants, whole_block},
    neodymium::relative,
};

const MAX_DISTANCE: u8 = 15;
const UPDATE_DELAY: u32 = 2;
const ALTAR: &str = "alexscaves:abyssal_altar";
const BRICKS: &str = "abyssmarine_bricks";
const TILES: &str = "abyssmarine_tiles";
const PILLAR: &str = "abyssmarine_pillar";
const SLAB: &str = "abyssmarine_brick_slab";
const STAIRS: &str = "abyssmarine_brick_stairs";
const WALL: &str = "abyssmarine_brick_wall";
static TICKS: OnceLock<BlockTicks> = OnceLock::new();

struct Abyssmarine;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TICKS.set(block_ticks::require()?);
    Ok(())
}

fn properties(active: bool, distance: u8, geometry: &str) -> String {
    let mut result = format!("active={active},distance={distance}");
    for property in geometry.split(',').filter(|property| {
        !property.is_empty()
            && !property.starts_with("active=")
            && !property.starts_with("distance=")
    }) {
        result.push(',');
        result.push_str(property);
    }
    result
}

fn variants(shapes: &[Variant]) -> Vec<Variant> {
    let mut states = Vec::with_capacity(2 * usize::from(MAX_DISTANCE) * shapes.len());
    for shape in shapes {
        let base = shape
            .model
            .strip_prefix("alexscaves:block/")
            .unwrap_or(&shape.model);
        for active in [false, true] {
            let model = if active {
                format!("{base}_glow")
            } else {
                base.to_owned()
            };
            for distance in (1..=MAX_DISTANCE).rev() {
                let mut state = whole_block(&model, &shape.physical).with_properties(properties(
                    active,
                    distance,
                    &shape.properties,
                ));
                (state.x, state.y) = (shape.x, shape.y);
                states.push(state);
            }
        }
    }
    states
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let ticks = TICKS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, label, shapes, native_shape) in [
        (
            BRICKS,
            "Abyssmarine Bricks",
            vec![whole_block(BRICKS, "minecraft:stone")],
            false,
        ),
        (
            TILES,
            "Abyssmarine Tiles",
            vec![whole_block(TILES, "minecraft:stone")],
            false,
        ),
        (
            PILLAR,
            "Abyssmarine Pillar",
            axis_variants(PILLAR, PILLAR).into(),
            false,
        ),
        (SLAB, "Abyssmarine Brick Slab", slabs(SLAB, BRICKS), true),
        (
            STAIRS,
            "Abyssmarine Brick Stairs",
            stair_variants(STAIRS),
            true,
        ),
        (WALL, "Abyssmarine Brick Wall", walls(WALL), true),
    ] {
        let id = format!("alexscaves:{path}");
        register_block(
            content,
            physics,
            registry,
            (path, label),
            &variants(&shapes),
            None,
            ABYSSMARINE,
        )?;
        content.set_block_entityless(registry, &id)?;
        ticks.register::<Abyssmarine>(registry, &id)?;
        if !native_shape {
            place.set(
                registry,
                &id,
                crate::native_place,
                crate::can_replace,
                false,
            )?;
        }
    }
    Ok(())
}

fn describe(state: &str) -> Option<(&str, &str, u8)> {
    let (id, props) = state.strip_suffix(']')?.split_once('[')?;
    let path = id.strip_prefix("alexscaves:")?;
    if !matches!(path, BRICKS | TILES | PILLAR | SLAB | STAIRS | WALL) {
        return None;
    }
    let distance = props
        .split(',')
        .find_map(|value| value.strip_prefix("distance="))?;
    Some((id, props, distance.parse().ok()?))
}

fn distance_at(content: Content, state: u32) -> u8 {
    let Some(description) = content.describe_state(state) else {
        return MAX_DISTANCE;
    };
    if description
        .strip_prefix(ALTAR)
        .is_some_and(|props| props.starts_with("[active=true,"))
    {
        0
    } else {
        describe(&description).map_or(MAX_DISTANCE, |(_, _, distance)| distance)
    }
}

fn distance(world: World<'_>, pos: Pos, content: Content) -> u8 {
    let neighbors = [0, 1, 2, 3, 4, 5].map(|face| relative(pos, face));
    let mut states = [UNLOADED_STATE; 6];
    world.read(&neighbors, &mut states);
    states
        .into_iter()
        .map(|state| distance_at(content, state) + 1)
        .fold(MAX_DISTANCE, u8::min)
}

fn select_state(content: Content, id: &str, orientation: &str, distance: u8) -> Option<u32> {
    content.state(&format!(
        "{id}[{}]",
        properties(distance < MAX_DISTANCE, distance, orientation)
    ))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let state = content.describe_state(context.hit.default_state)?;
    let (id, properties, _) = describe(&state)?;
    let orientation = if !properties.contains("axis=") {
        ""
    } else {
        *["axis=y", "axis=y", "axis=z", "axis=z", "axis=x", "axis=x"]
            .get(usize::from(context.hit.clicked_face))?
    };
    select_state(
        content,
        id,
        orientation,
        distance(context.world, context.hit.position, content),
    )
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) {
    let Some((&content, &ticks)) = CONTENT.get().zip(TICKS.get()) else {
        return;
    };
    let Some(state) = content.describe_state(query.state) else {
        return;
    };
    let Some((_, _, current)) = describe(&state) else {
        return;
    };
    if current != 1 || distance_at(content, query.neighbor_state) != 0 {
        ticks.schedule(query.world, query.position, UPDATE_DELAY);
    }
}

impl ScheduledBlock for Abyssmarine {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some(&content) = CONTENT.get() else {
            return;
        };
        let Some(description) = content.describe_state(state) else {
            return;
        };
        let Some((id, orientation, _)) = describe(&description) else {
            return;
        };
        if let Some(next) = select_state(content, id, orientation, distance(world, pos, content))
            && next != state
        {
            world.compare_state(pos, state, next);
        }
    }
}
