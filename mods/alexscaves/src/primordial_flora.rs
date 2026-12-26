use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox, UNLOADED_STATE, UPDATE_ALL, UPDATE_KNOWN_SHAPE},
    block_physics::BlockPhysics,
    content::{
        Content, NeighborShape, World, WorldExtension,
        placement::{self, Context, UpperPlacement},
    },
    entities::Entity,
    interaction::{self, InteractionExtension},
    items, stacks, tags,
};

use crate::{
    CONTENT,
    galena::{Material, register_passive_block, whole_block},
    neodymium::relative,
    primordial_plants::{bush_soil, register_pot},
};

const FERN: &str = "alexscaves:curly_fern";
pub(crate) const FIDDLEHEAD: &str = "alexscaves:fiddlehead";
const CYCAD: &str = "alexscaves:cycad";
const LEAVES: &str = "alexscaves:ancient_leaves";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const FERN_HALVES: [(&str, &str); 2] = [("lower", "bottom"), ("upper", "top")];
const MAX_LEAF_DISTANCE: u32 = 7;

struct States {
    fern: [[u32; 2]; 4],
    cycad: [u32; 2],
    leaves: [[[u32; 2]; 2]; MAX_LEAF_DISTANCE as usize],
    fiddlehead: u32,
    air: u32,
}

static STATES: OnceLock<States> = OnceLock::new();

fn bend(index: usize, half: usize) -> String {
    format!("half={},facing={}", FERN_HALVES[half].0, FACINGS[index])
}

fn leaf_properties(distance: u32, persistent: bool, wet: bool) -> String {
    format!("distance={distance},persistent={persistent},waterlogged={wet}")
}

fn states() -> Option<&'static States> {
    let content = *CONTENT.get()?;
    let get = |id: &str| content.state(id).unwrap_or(UNLOADED_STATE);
    Some(STATES.get_or_init(|| States {
        fern: std::array::from_fn(|facing| {
            std::array::from_fn(|half| get(&format!("{FERN}[{}]", bend(facing, half))))
        }),
        cycad: [false, true].map(|top| get(&format!("{CYCAD}[top={top}]"))),
        leaves: std::array::from_fn(|index| {
            [false, true].map(|persistent| {
                [false, true].map(|wet| {
                    get(&format!(
                        "{LEAVES}[{}]",
                        leaf_properties(index as u32 + 1, persistent, wet)
                    ))
                })
            })
        }),
        fiddlehead: get(FIDDLEHEAD),
        air: get("minecraft:air"),
    }))
}

pub(crate) fn require(content: Content) -> Result<(), moddedmc_api::InterfaceUnavailable> {
    placement::require_double_height()?;
    content.require_random_tick()?;
    content.require_extension(WorldExtension::Random)?;
    items::require_compostability()?;
    stacks::require()?;
    interaction::require()?.require_extension(InteractionExtension::Bonemeal)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fern = (0..FACINGS.len())
        .flat_map(|facing| {
            FERN_HALVES.map(|(half, model)| {
                let mut variant = whole_block(
                    &format!("curly_fern_{model}"),
                    &format!("minecraft:tall_grass[half={half}]"),
                )
                .with_properties(format!("half={half},facing={}", FACINGS[facing]));
                variant.y = facing as i16 * 90;
                variant
            })
        })
        .collect::<Vec<_>>();
    register_passive_block(
        content,
        physics,
        registry,
        ("curly_fern", "Curly Fern"),
        &fern,
        None,
        Material {
            template: "minecraft:tall_grass",
            hardness: 0.0,
            blast_resistance: 0.0,
            map_color: Some("grass"),
            sound_from: "minecraft:grass_block",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, FERN)?;
    placement.set(
        registry,
        FERN,
        crate::native_place,
        crate::can_replace,
        false,
    )?;
    placement::require_double_height()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, FERN, upper_fern)?;
    register_pot(content, physics, registry, "curly_fern", "Curly Fern")?;

    const TRUNK: CollisionBox = CollisionBox {
        min: [0.25, 0.0, 0.25],
        max: [0.75, 1.0, 0.75],
    };
    const CROWN: [CollisionBox; 3] = [
        CollisionBox {
            max: [0.75, 0.5, 0.75],
            ..TRUNK
        },
        CollisionBox {
            min: [0.3125, 0.5, 0.3125],
            max: [0.6875, 1.0, 0.6875],
        },
        CollisionBox {
            min: [0.0, 0.5, 0.0],
            max: [1.0, 0.625, 1.0],
        },
    ];
    register_passive_block(
        content,
        physics,
        registry,
        ("cycad", "Cycad"),
        &[(true, "cycad_top"), (false, "cycad_trunk")].map(|(top, model)| {
            whole_block(model, "minecraft:oak_fence").with_properties(format!("top={top}"))
        }),
        None,
        Material {
            template: "minecraft:oak_fence",
            hardness: 1.0,
            blast_resistance: 2.0,
            map_color: Some("color_light_green"),
            sound_from: "minecraft:oak_planks",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, CYCAD)?;
    for (top, shape) in [(false, &[TRUNK][..]), (true, &CROWN[..])] {
        content.set_state_shapes(registry, &format!("{CYCAD}[top={top}]"), shape, shape, None)?;
    }
    placement.set(
        registry,
        CYCAD,
        crate::native_place,
        crate::can_replace,
        false,
    )?;
    register_pot(content, physics, registry, "cycad", "Cycad")?;
    register_pot(
        content,
        physics,
        registry,
        "thornwood_branch",
        "Thornwood Branch",
    )?;

    let leaves = (1..=MAX_LEAF_DISTANCE)
        .rev()
        .flat_map(|distance| {
            [false, true].into_iter().flat_map(move |persistent| {
                [false, true].map(|wet| {
                    let properties = leaf_properties(distance, persistent, wet);
                    whole_block(
                        "ancient_leaves",
                        &format!("minecraft:oak_leaves[{properties}]"),
                    )
                    .with_properties(properties)
                })
            })
        })
        .collect::<Vec<_>>();
    register_passive_block(
        content,
        physics,
        registry,
        ("ancient_leaves", "Ancient Leaves"),
        &leaves,
        None,
        Material {
            template: "minecraft:oak_leaves",
            hardness: 0.2,
            blast_resistance: 0.2,
            map_color: Some("grass"),
            sound_from: "minecraft:grass_block",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, LEAVES)?;
    placement.set(
        registry,
        LEAVES,
        crate::native_place,
        crate::can_replace,
        true,
    )?;
    for leaf in leaves {
        placement.set_water_fill(registry, &format!("{LEAVES}[{}]", leaf.properties), true)?;
    }
    let compost =
        items::require_compostability().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (item, chance) in [
        ("alexscaves:pewen_sapling", 0.3),
        ("alexscaves:pewen_pines", 0.3),
        (LEAVES, 0.3),
        (FIDDLEHEAD, 0.4),
        (FERN, 0.3),
        (CYCAD, 0.65),
        ("alexscaves:tree_star", 0.65),
    ] {
        compost.register(registry, item, chance)?;
    }
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_bonemeal(registry, bonemeal)?;
    let mut blocks = vec![
        LEAVES,
        crate::cave_vines::FLYTRAP,
        crate::cave_vines::POTTED_FLYTRAP,
        crate::cave_vines::VINE,
        crate::cave_vines::VINE_PLANT,
        crate::pewen_tree::SAPLING,
        FIDDLEHEAD,
        crate::ambersol::AMBERSOL,
        crate::dinosaur_chops::RAW,
        crate::dinosaur_chops::COOKED,
        crate::candy_decor::FROSTED,
        "alexscaves:mussel",
    ];
    blocks.extend(crate::cave_eggs::incubating());
    if crate::tephra::enable_support() {
        blocks.push(crate::tephra::fissure::ID);
    }
    content.on_random_tick(registry, &blocks, random_tick)
}

fn read(world: World<'_>, pos: Pos) -> u32 {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    state[0]
}

fn is_soil(state: u32) -> bool {
    CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|state| bush_soil(state.split('[').next().unwrap_or(&state)))
}

fn fern_at(states: &States, state: u32) -> Option<(usize, usize)> {
    if state == UNLOADED_STATE {
        return None;
    }
    states.fern.iter().enumerate().find_map(|(facing, halves)| {
        halves
            .iter()
            .position(|&half| half == state)
            .map(|half| (facing, half))
    })
}

fn leaf_at(states: &States, state: u32) -> Option<(u32, usize, usize)> {
    if state == UNLOADED_STATE {
        return None;
    }
    for (distance, choices) in states.leaves.iter().enumerate() {
        for (persistent, water) in choices.iter().enumerate() {
            if let Some(wet) = water.iter().position(|&id| id == state) {
                return Some((distance as u32 + 1, persistent, wet));
            }
        }
    }
    None
}

fn leaf_distance(world: World<'_>, pos: Pos) -> Option<usize> {
    let content = *CONTENT.get()?;
    let tags = tags::require().ok()?;
    let mut neighbors = [UNLOADED_STATE; 6];
    world.read(
        &std::array::from_fn::<_, 6, _>(|face| relative(pos, face)),
        &mut neighbors,
    );
    let mut distance = MAX_LEAF_DISTANCE;
    for state in neighbors {
        let Some(description) = content.describe_state(state) else {
            continue;
        };
        let (id, properties) = description.split_once('[').unwrap_or((&description, ""));
        if tags.contains("block", "minecraft:logs", id) {
            return Some(0);
        }
        if tags.contains("block", "minecraft:leaves", id)
            && let Some(neighbor) = properties
                .trim_end_matches(']')
                .split(',')
                .find_map(|part| part.strip_prefix("distance=")?.parse::<u32>().ok())
        {
            distance = distance.min(neighbor.saturating_add(1));
        }
    }
    if neighbors.contains(&UNLOADED_STATE) {
        return None;
    }
    Some((distance.saturating_sub(1)) as usize)
}

pub(crate) fn select(context: &Context<'_>) -> Option<u32> {
    let states = states()?;
    let hit = context.hit;
    if fern_at(states, hit.default_state).is_some() {
        let facing = (hit.yaw / 90.0 + 0.5).floor() as i32;
        return Some(states.fern[facing.rem_euclid(4) as usize][0]);
    }
    if states.cycad.contains(&hit.default_state) {
        let above = read(context.world, relative(hit.position, 1));
        return Some(states.cycad[usize::from(!states.cycad.contains(&above))]);
    }
    if leaf_at(states, hit.default_state).is_some() {
        let distance =
            leaf_distance(context.world, hit.position).unwrap_or(states.leaves.len() - 1);
        return Some(states.leaves[distance][1][usize::from(hit.water_source)]);
    }
    None
}

fn upper_fern(placement: UpperPlacement<'_>) -> Option<u32> {
    let states = states()?;
    let (facing, half) = fern_at(states, placement.lower_state)?;
    (half == 0).then_some(states.fern[facing][1])
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let states = states()?;
    if let Some((facing, half)) = fern_at(states, state) {
        let below = read(world, relative(pos, 0));
        return Some(if half == 0 {
            is_soil(below) || fiddlehead_soil(below)
        } else {
            below == states.fern[facing][0]
        });
    }
    if states.cycad.contains(&state) {
        let below = read(world, relative(pos, 0));
        return Some(states.cycad.contains(&below) || is_soil(below));
    }
    None
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let states = states()?;
    if let Some((facing, half)) = fern_at(states, update.state) {
        let broken = match (half, update.direction) {
            (0, 1) => update.neighbor_state != states.fern[facing][1],
            (_, 0) => survives(update.world, update.position, update.state) == Some(false),
            _ => false,
        };
        return broken.then_some(states.air);
    }
    if states.cycad.contains(&update.state) {
        if update.direction == 0
            && survives(update.world, update.position, update.state) == Some(false)
        {
            return Some(states.air);
        }
        // CycadBlock recomputes TOP on every update. Falling through to the
        // fence carrier here can replace an unchanged trunk with a crown.
        let above = if update.direction == 1 {
            update.neighbor_state
        } else {
            read(update.world, relative(update.position, 1))
        };
        return Some(states.cycad[usize::from(!states.cycad.contains(&above))]);
    }
    if let Some((_, persistent, wet)) = leaf_at(states, update.state) {
        let next = states.leaves[leaf_distance(update.world, update.position)?][persistent][wet];
        return (next != update.state).then_some(next);
    }
    None
}

fn fiddlehead_soil(state: u32) -> bool {
    CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|block| {
            matches!(
                block.split('[').next(),
                Some("minecraft:grass_block" | "minecraft:moss_block")
            )
        })
}

fn grow_fiddlehead(world: World<'_>, pos: Pos, state: u32) {
    let (Some(states), Some(content)) = (states(), CONTENT.get()) else {
        return;
    };
    if world.random_int(7) != Some(0) || !fiddlehead_soil(read(world, relative(pos, 0))) {
        return;
    }
    let above = relative(pos, 1);
    let upper = read(world, above);
    if read(world, pos) != state
        || !(upper == states.air
            || content.describe_state(upper).is_some_and(|id| {
                matches!(id.as_str(), "minecraft:cave_air" | "minecraft:void_air")
            }))
    {
        return;
    }
    let Some(fern) = world
        .random_int(4)
        .and_then(|facing| states.fern.get(facing as usize))
    else {
        return;
    };
    // Both states are known as one double plant. Avoid resolving the temporary
    // unmatched half between the two adjacent native block updates.
    world.write(&[
        BlockUpdate {
            position: pos,
            state: fern[0],
            flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
        },
        BlockUpdate {
            position: above,
            state: fern[1],
            flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
        },
    ]);
}

fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    if crate::tephra::fissure::random_tick(world, pos, state) {
        return;
    }
    if states().is_some_and(|states| states.fiddlehead == state) {
        grow_fiddlehead(world, pos, state);
    } else if states().is_some_and(|states| leaf_at(states, state).is_some()) {
        decay_leaves(world, pos, state);
    } else if !crate::ambersol::random_tick(world, pos, state)
        && !crate::cave_eggs::random_tick(world, pos, state)
        && !crate::cave_vines::random_tick(world, pos, state)
        && !crate::pewen_tree::random_tick(world, pos, state)
    {
        crate::candy_decor::unfrost_loaded(world, pos, state);
        crate::dinosaur_chops::random_tick(world, pos, state);
        crate::cave_clusters::random_mussel_tick(world, pos, state);
    }
}

fn decay_leaves(world: World<'_>, pos: Pos, state: u32) {
    let Some(states) = states() else {
        return;
    };
    if matches!(leaf_at(states, state), Some((MAX_LEAF_DISTANCE, 0, _)))
        && leaf_distance(world, pos) == Some(states.leaves.len() - 1)
    {
        world.destroy(pos, true);
    }
}

fn bonemeal(world: World<'_>, _actor: Option<Entity<'_>>, pos: Pos, state: u32) -> bool {
    if let Some(result) = crate::licoroot_growth::bonemeal(world, pos, state)
        .or_else(|| crate::cave_vines::bonemeal(world, pos, state))
        .or_else(|| crate::pewen_tree::bonemeal(world, pos, state))
    {
        return result;
    }
    let Some(states) = states() else {
        return false;
    };
    if fern_at(states, state).is_some() {
        let Ok(stacks) = stacks::require() else {
            return false;
        };
        let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id": FERN, "count": 1i32})) else {
            return false;
        };
        stacks.spawn(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            [0.0, 0.15, 0.0],
            &stack,
        );
        return true;
    }
    if state != states.cycad[1] {
        return false;
    }
    let mut below = pos;
    for _ in 1..4 {
        below = relative(below, 0);
        if !states.cycad.contains(&read(world, below)) {
            if world.random_int(2) == Some(0) {
                grow_cycad(world, pos, states);
            }
            return true;
        }
    }
    false
}

fn grow_cycad(world: World<'_>, pos: Pos, states: &States) {
    let above = relative(pos, 1);
    let previous = read(world, above);
    let replaceable = CONTENT
        .get()
        .and_then(|content| content.describe_state(previous))
        .is_some_and(|state| {
            let id = state.split('[').next().unwrap_or(&state);
            tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:replaceable", id))
        });
    if previous == states.air || replaceable {
        world.write(&[BlockUpdate {
            position: above,
            state: states.cycad[1],
            flags: UPDATE_ALL,
        }]);
    }
}
