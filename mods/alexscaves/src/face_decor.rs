use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World, placement},
    items, tags,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, register_block, whole_block},
    neodymium::{FACES, relative},
};

struct Decor {
    path: &'static str,
    name: &'static str,
    edge: f64,
    height: f64,
    food: Option<Food>,
}

const DECOR: [Decor; 3] = [
    Decor {
        path: "bone_nodule",
        name: "Bone Nodule",
        edge: 0.25,
        height: 0.5,
        food: None,
    },
    Decor {
        path: "small_peppermint",
        name: "Small Peppermint",
        edge: 0.125,
        height: 0.375,
        food: Some(Food(3, 0.15)),
    },
    Decor {
        path: "large_peppermint",
        name: "Large Peppermint",
        edge: 0.0,
        height: 0.5,
        food: Some(Food(5, 0.15)),
    },
];
type States = [[[Option<u32>; 2]; 6]; DECOR.len()];
static STATES: OnceLock<States> = OnceLock::new();

fn properties(face: usize, wet: bool) -> String {
    format!("facing={},waterlogged={wet}", FACES[face].0)
}

fn states() -> Option<&'static States> {
    let content = *CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        std::array::from_fn(|block| {
            std::array::from_fn(|face| {
                [false, true].map(|wet| {
                    content.state(&format!(
                        "alexscaves:{}[{}]",
                        DECOR[block].path,
                        properties(face, wet)
                    ))
                })
            })
        })
    }))
}

fn identify(state: u32) -> Option<(usize, usize)> {
    states()?.iter().enumerate().find_map(|(block, faces)| {
        faces
            .iter()
            .position(|pair| pair.contains(&Some(state)))
            .map(|face| (block, face))
    })
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for decor in &DECOR {
        let id = format!("alexscaves:{}", decor.path);
        let bone = decor.food.is_none();
        let (variants, shapes): (Vec<_>, Vec<_>) = [1, 0, 2, 3, 4, 5]
            .into_iter()
            .flat_map(|face| {
                let (facing, direction, x, y) = FACES[face];
                let shape = CollisionBox {
                    min: direction.map(|sign| match sign {
                        1 => 0.0,
                        -1 => 1.0 - decor.height,
                        _ => decor.edge,
                    }),
                    max: direction.map(|sign| match sign {
                        1 => decor.height,
                        -1 => 1.0,
                        _ => 1.0 - decor.edge,
                    }),
                };
                [false, true].map(|wet| {
                    let props = properties(face, wet);
                    let mut variant = whole_block(
                        decor.path,
                        &format!("minecraft:amethyst_cluster[facing={facing},waterlogged={wet}]"),
                    )
                    .with_properties(props);
                    (variant.x, variant.y) = if bone {
                        if face == 3 { (90, 180) } else { (x, y) }
                    } else {
                        [(90, 0), (270, 0), (0, 0), (0, 180), (0, 270), (0, 90)][face]
                    };
                    (variant, shape)
                })
            })
            .unzip();
        register_block(
            content,
            physics,
            registry,
            (decor.path, decor.name),
            &variants,
            None,
            Material {
                template: "minecraft:amethyst_cluster",
                hardness: 2.0,
                blast_resistance: 2.0,
                map_color: Some("sand"),
                sound_from: if bone {
                    "minecraft:bone_block"
                } else {
                    "minecraft:calcite"
                },
                tool_required: true,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        placement.set(registry, &id, crate::native_place, crate::can_replace, true)?;
        for (variant, shape) in variants.iter().zip(shapes) {
            let selector = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &selector, &[shape], &[shape], None)?;
            placement.set_water_fill(registry, &selector, true)?;
            if !bone {
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(PistonReaction::Destroy),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
        if let Some(food) = &decor.food {
            defaults.set(registry, &id, &food.defaults()?)?;
        }
    }
    Ok(())
}

fn bone_supported(world: World<'_>, pos: Pos, face: usize) -> bool {
    let backing = relative(pos, face ^ 1);
    if world.center_support(backing, face as u8) == Some(true) {
        return true;
    }
    let mut state = [UNLOADED_STATE];
    world.read(&[backing], &mut state);
    CONTENT
        .get()
        .and_then(|content| content.describe_state(state[0]))
        .is_some_and(|state| {
            let id = state.split('[').next().unwrap_or(&state);
            tags::require().is_ok_and(|tags| {
                ["minecraft:leaves", "minecraft:slabs", "minecraft:stairs"]
                    .iter()
                    .any(|tag| tags.contains("block", tag, id))
            })
        })
}

pub(crate) fn survives(world: World<'_>, position: Pos, state: u32) -> Option<bool> {
    let (block, face) = identify(state)?;
    Some(DECOR[block].food.is_some() || bone_supported(world, position, face))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (block, _) = identify(context.hit.default_state)?;
    let face = usize::from(context.hit.clicked_face);
    let state = states()?.get(block)?.get(face)?[usize::from(context.hit.water_source)]?;
    survives(context.world, context.hit.position, state)?.then_some(state)
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let (block, face) = identify(update.state)?;
    if DECOR[block].food.is_none()
        && usize::from(update.direction) == face ^ 1
        && !bone_supported(update.world, update.position, face)
    {
        return CONTENT.get()?.state("minecraft:air");
    }
    None
}
