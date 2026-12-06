use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{ShapeBox, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, NeighborShape, State, World, placement},
};

const BLOCKS: [(&str, &str); 4] = [
    ("azure_neodymium_node", "Azure Neodymium Node"),
    ("scarlet_neodymium_node", "Scarlet Neodymium Node"),
    ("azure_neodymium_pillar", "Azure Neodymium Pillar"),
    ("scarlet_neodymium_pillar", "Scarlet Neodymium Pillar"),
];
pub(crate) const FACES: [(&str, [i32; 3], i16, i16); 6] = [
    ("down", [0, -1, 0], 180, 0),
    ("up", [0, 1, 0], 0, 0),
    ("north", [0, 0, -1], 90, 0),
    ("south", [0, 0, 1], 270, 0),
    ("west", [-1, 0, 0], 90, 270),
    ("east", [1, 0, 0], 90, 90),
];
const NODE_CARRIER: &str = "minecraft:amethyst_cluster";
const PILLAR_CARRIER: &str = "minecraft:amethyst_block";
static STATES: OnceLock<[[[u32; 2]; 6]; 4]> = OnceLock::new();

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (block, (path, name)) in BLOCKS.into_iter().enumerate() {
        let id = format!("alexscaves:{path}");
        let node = block < 2;
        let variants = std::array::from_fn::<_, 12, _>(|i| {
            let (face, direction, x, y) = FACES[(i / 2 + 1) % FACES.len()];
            let flag = (i % 2 == 1) ^ !node;
            let physical = if node {
                format!("{NODE_CARRIER}[facing={face},waterlogged={flag}]")
            } else {
                PILLAR_CARRIER.to_owned()
            };
            let suffix = if node {
                "_0"
            } else if flag {
                "_top"
            } else {
                ""
            };
            let shape = ShapeBox {
                min: direction.map(|d| i16::from(d == 0)),
                max: direction.map(|d| 16 - i16::from(d == 0)),
            };
            (
                properties(node, face, flag),
                physical,
                format!("alexscaves:block/{path}{suffix}"),
                shape,
                x,
                y,
            )
        });
        let states = variants
            .each_ref()
            .map(|(properties, physical, model, shape, x, y)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: *x,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: if node {
                    std::slice::from_ref(shape)
                } else {
                    &[]
                },
            });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: &format!("alexscaves:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(registry, &id)?;
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::cannot_replace,
            node,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: PILLAR_CARRIER,
                hardness: None,
                map_color: Some("snow"),
            },
        )?;
        physics.set(registry, &id, 2.0, 6.0, true, PILLAR_CARRIER)?;
        for (properties, ..) in &variants {
            let selector = format!("{id}[{properties}]");
            light.set_emission(registry, &selector, if node { 3 } else { 2 })?;
            if node {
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
        }
    }
    Ok(())
}

fn properties(node: bool, face: &str, flag: bool) -> String {
    let property = if node { "waterlogged" } else { "top" };
    format!("facing={face},{property}={flag}")
}

fn states() -> Option<&'static [[[u32; 2]; 6]; 4]> {
    let content = *crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        std::array::from_fn(|block| {
            std::array::from_fn(|face| {
                [false, true].map(|flag| {
                    let (path, _) = BLOCKS[block];
                    let properties = properties(block < 2, FACES[face].0, flag);
                    content
                        .state(&format!("alexscaves:{path}[{properties}]"))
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
    states()?
        .iter()
        .enumerate()
        .find_map(|(block, directions)| {
            directions
                .iter()
                .position(|states| states.contains(&state))
                .map(|face| (block, face))
        })
}

pub(crate) fn block_index(id: &str) -> Option<usize> {
    let path = id.strip_prefix("alexscaves:")?;
    BLOCKS.iter().position(|(name, _)| *name == path)
}

pub(crate) fn state(block: usize, face: usize, flag: bool) -> Option<u32> {
    let id = states()?.get(block)?.get(face)?[usize::from(flag)];
    (id != UNLOADED_STATE).then_some(id)
}

pub(crate) fn relative(pos: Pos, face: usize) -> Pos {
    let [x, y, z] = FACES[face].1;
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn has_support(world: World<'_>, pos: Pos, face: usize) -> bool {
    world.face_sturdy(relative(pos, face ^ 1), face as u8)
}

pub(crate) fn place(placement: placement::Context<'_>) -> Option<u32> {
    let hit = placement.hit;
    let (block, _) = identify(hit.default_state)?;
    let face = usize::from(hit.clicked_face);
    if face >= FACES.len() || !has_support(placement.world, hit.position, face) {
        return None;
    }
    let flag = if block < 2 {
        hit.water_source
    } else {
        let mut front = [UNLOADED_STATE];
        placement
            .world
            .read(&[relative(hit.position, face)], &mut front);
        !identify(front[0]).is_some_and(|(front, _)| front == block)
    };
    states()?
        .get(block)?
        .get(face)
        .map(|states| states[usize::from(flag)])
}

pub(crate) fn update(update: &NeighborShape<'_>) -> Option<u32> {
    let (block, face) = identify(update.state)?;
    if block < 2 {
        if usize::from(update.direction) == face ^ 1
            && !has_support(update.world, update.position, face)
        {
            return crate::CONTENT.get()?.state("minecraft:air");
        }
        return None;
    }
    if usize::from(update.direction) != face {
        return None;
    }
    let top = !identify(update.neighbor_state).is_some_and(|(front, _)| front == block);
    Some(states()?[block][face][usize::from(top)])
}
