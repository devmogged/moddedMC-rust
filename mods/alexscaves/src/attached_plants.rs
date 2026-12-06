use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{CollisionBox, Pos, UNLOADED_STATE},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{
        Content, NeighborShape, World,
        placement::{self, Context},
    },
    tags,
};

use crate::{
    CONTENT,
    galena::{Material, Variant, register_block, whole_block},
    neodymium::relative,
};

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const DEFAULT_FIRST: [usize; 6] = [1, 0, 2, 3, 4, 5];

struct Plant {
    id: &'static str,
    name: &'static str,
    material: Material,
    shapes: [([u8; 3], [u8; 3]); 6],
}

const PLANTS: [Plant; 2] = [
    Plant {
        id: "tree_star",
        name: "Tree Star",
        material: Material {
            template: "minecraft:short_grass",
            hardness: 0.0,
            blast_resistance: 0.0,
            map_color: Some("color_green"),
            sound_from: "minecraft:grass_block",
            tool_required: false,
        },
        shapes: [
            ([1, 12, 1], [15, 16, 15]),
            ([1, 0, 1], [15, 4, 15]),
            ([1, 1, 12], [15, 15, 16]),
            ([1, 1, 0], [15, 15, 4]),
            ([12, 1, 1], [16, 15, 15]),
            ([0, 1, 1], [4, 15, 15]),
        ],
    },
    Plant {
        id: "thornwood_branch",
        name: "Thornwood Branch",
        material: Material {
            template: "minecraft:short_grass",
            hardness: 0.0,
            blast_resistance: 0.0,
            map_color: Some("color_gray"),
            sound_from: "minecraft:mangrove_roots",
            tool_required: false,
        },
        shapes: [
            ([1, 7, 1], [15, 16, 15]),
            ([1, 0, 1], [15, 9, 15]),
            ([7, 1, 0], [9, 15, 16]),
            ([7, 1, 0], [9, 15, 16]),
            ([0, 1, 7], [16, 15, 9]),
            ([0, 1, 7], [16, 15, 9]),
        ],
    },
];

static STATE_IDS: OnceLock<[[[u32; 2]; 6]; PLANTS.len()]> = OnceLock::new();

fn properties(face: usize, wet: bool) -> String {
    format!("facing={},waterlogged={wet}", FACES[face])
}

fn states() -> Option<&'static [[[u32; 2]; 6]; PLANTS.len()]> {
    let content = *CONTENT.get()?;
    Some(STATE_IDS.get_or_init(|| {
        PLANTS.each_ref().map(|plant| {
            std::array::from_fn(|face| {
                [false, true].map(|wet| {
                    content
                        .state(&format!(
                            "alexscaves:{}[{}]",
                            plant.id,
                            properties(face, wet)
                        ))
                        .unwrap_or(UNLOADED_STATE)
                })
            })
        })
    }))
}

fn identify(state: u32) -> Option<(usize, usize)> {
    if state == UNLOADED_STATE {
        return None;
    }
    states()?.iter().enumerate().find_map(|(index, faces)| {
        faces
            .iter()
            .position(|ids| ids.contains(&state))
            .map(|face| (index, face))
    })
}

fn variant(plant: &Plant, face: usize, wet: bool) -> Variant {
    let (model, x, y) = if plant.id == "tree_star" {
        let (x, y) = [(180, 0), (0, 0), (90, 0), (270, 0), (90, 270), (90, 90)][face];
        ("tree_star", x, y)
    } else {
        [
            ("thornwood_branch_top", 180, 0),
            ("thornwood_branch_top", 0, 0),
            ("thornwood_branch", 0, 0),
            ("thornwood_branch", 0, 180),
            ("thornwood_branch", 0, 270),
            ("thornwood_branch", 0, 90),
        ][face]
    };
    let mut state = whole_block(
        model,
        &format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
    )
    .with_properties(properties(face, wet));
    state.x = x;
    state.y = y;
    state
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for plant in &PLANTS {
        let id = format!("alexscaves:{}", plant.id);
        let variants: Vec<_> = DEFAULT_FIRST
            .into_iter()
            .flat_map(|face| [false, true].map(|wet| variant(plant, face, wet)))
            .collect();
        register_block(
            content,
            physics,
            registry,
            (plant.id, plant.name),
            &variants,
            None,
            plant.material,
        )?;
        content.set_block_entityless(registry, &id)?;
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::cannot_replace,
            true,
        )?;
        for face in DEFAULT_FIRST {
            let (min, max) = plant.shapes[face];
            let outline = [CollisionBox {
                min: min.map(|p| f64::from(p) / 16.0),
                max: max.map(|p| f64::from(p) / 16.0),
            }];
            for wet in [false, true] {
                let selector = format!("{id}[{}]", properties(face, wet));
                content.set_state_shapes(registry, &selector, &[], &outline, None)?;
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(PistonReaction::Destroy),
                        opacity: Some(0),
                        solid: Some(false),
                        conductor: Some(false),
                        solid_render: Some(false),
                        can_occlude: Some(false),
                    },
                )?;
            }
        }
    }
    Ok(())
}

pub(crate) fn select(context: &Context<'_>) -> Option<u32> {
    let hit = context.hit;
    let (index, _) = identify(hit.default_state)?;
    let face = usize::from(hit.clicked_face);
    let id = states()?.get(index)?.get(face)?[usize::from(hit.water_source)];
    (id != UNLOADED_STATE).then_some(id)
}

fn has_support(
    world: World<'_>,
    pos: Pos,
    index: usize,
    face: usize,
    support: Option<u32>,
) -> bool {
    let support_pos = relative(pos, face ^ 1);
    if world.face_sturdy(support_pos, face as u8) {
        return true;
    }
    let support = support.unwrap_or_else(|| {
        let mut state = [UNLOADED_STATE];
        world.read(&[support_pos], &mut state);
        state[0]
    });
    if PLANTS[index].id == "thornwood_branch" {
        return face >= 2 && identify(support).is_some_and(|(other, _)| index == other);
    }
    let Some(state) = CONTENT
        .get()
        .and_then(|content| content.describe_state(support))
    else {
        return false;
    };
    let name = state.split('[').next().unwrap_or(&state);
    tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:leaves", name))
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (index, face) = identify(state)?;
    Some(has_support(world, pos, index, face, None))
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let (index, face) = identify(update.state)?;
    if usize::from(update.direction) == face ^ 1
        && !has_support(
            update.world,
            update.position,
            index,
            face,
            Some(update.neighbor_state),
        )
    {
        return CONTENT.get()?.state("minecraft:air");
    }
    None
}
