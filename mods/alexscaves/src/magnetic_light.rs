use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World, placement},
    tags,
};

use crate::{
    CONTENT,
    galena::{Material, Variant, register_block},
    neodymium::{FACES, relative},
};

const ID: &str = "alexscaves:magnetic_light";

type States = [[Option<u32>; 2]; 6];
static STATES: OnceLock<States> = OnceLock::new();

fn properties(face: usize, wet: bool) -> String {
    format!("facing={},waterlogged={wet}", FACES[face].0)
}

fn states() -> Option<&'static States> {
    let content = *CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        std::array::from_fn(|face| {
            [false, true].map(|wet| content.state(&format!("{ID}[{}]", properties(face, wet))))
        })
    }))
}

fn face_of(state: u32) -> Option<usize> {
    states()?
        .iter()
        .position(|pair| pair.contains(&Some(state)))
}

fn supported(world: World<'_>, pos: Pos, face: usize) -> bool {
    let backing = relative(pos, face ^ 1);
    if world.center_support(backing, face as u8) == Some(true) {
        return true;
    }
    let mut state = [moddedmc_api::abi::UNLOADED_STATE];
    world.read(&[backing], &mut state);
    CONTENT
        .get()
        .and_then(|content| content.describe_state(state[0]))
        .is_some_and(|description| {
            let id = description.split('[').next().unwrap_or(&description);
            tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:leaves", id))
        })
}

pub(crate) fn survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    Some(supported(world, pos, face_of(state)?))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    face_of(context.hit.default_state)?;
    let face = usize::from(context.hit.clicked_face);
    if face >= FACES.len() || !supported(context.world, context.hit.position, face) {
        return None;
    }
    *states()?
        .get(face)?
        .get(usize::from(context.hit.water_source))?
}

pub(crate) fn update(query: &NeighborShape<'_>) -> Option<u32> {
    let face = face_of(query.state)?;
    if usize::from(query.direction) == face ^ 1 && !supported(query.world, query.position, face) {
        CONTENT.get()?.state("minecraft:air")
    } else {
        None
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let variants = [1, 0, 2, 3, 4, 5].into_iter().flat_map(|face| {
        let (facing, direction, x, y) = FACES[face];
        let (x, y) = if facing == "south" { (90, 180) } else { (x, y) };
        let shape = CollisionBox {
            min: direction.map(|d| match d {
                1 => 0.0,
                _ => 6.0 / 16.0,
            }),
            max: direction.map(|d| match d {
                -1 => 1.0,
                _ => 10.0 / 16.0,
            }),
        };
        [false, true].map(|wet| {
            (
                Variant {
                    properties: properties(face, wet),
                    physical: format!(
                        "minecraft:amethyst_cluster[facing={facing},waterlogged={wet}]"
                    ),
                    model: "alexscaves:block/magnetic_light".to_owned(),
                    x,
                    y,
                },
                shape,
            )
        })
    });
    let (variants, shapes): (Vec<_>, Vec<_>) = variants.unzip();
    register_block(
        content,
        physics,
        registry,
        ("magnetic_light", "Magnetic Light"),
        &variants,
        None,
        Material {
            template: "minecraft:amethyst_cluster",
            hardness: 0.5,
            blast_resistance: 0.5,
            map_color: Some("color_gray"),
            sound_from: "minecraft:iron_block",
            tool_required: true,
        },
    )?;
    content.set_block_entityless(registry, ID)?;
    placement.set(
        registry,
        ID,
        crate::native_place,
        crate::cannot_replace,
        true,
    )?;
    for (variant, shape) in variants.iter().zip(shapes) {
        let selector = format!("{ID}[{}]", variant.properties);
        content.set_state_shapes(registry, &selector, &[shape], &[shape], None)?;
        light.set_emission(registry, &selector, 12)?;
        placement.set_water_fill(registry, &selector, true)?;
        physics.set_state_predicates(
            registry,
            &selector,
            StatePredicates {
                piston: Some(PistonReaction::Destroy),
                opacity: Some(0),
                conductor: Some(false),
                solid_render: Some(false),
                can_occlude: Some(false),
                ..StatePredicates::default()
            },
        )?;
    }
    Ok(())
}
