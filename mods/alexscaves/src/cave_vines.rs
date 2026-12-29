use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox, UNLOADED_STATE, UPDATE_ALL, UPDATE_CLIENTS},
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    block_ticks::{self, ScheduledBlock},
    content::{Content, NeighborShape, World, WorldExtension, placement},
    items, stacks,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, Variant, register_block, whole_block},
    neodymium::{FACES, relative},
    primordial_plants::register_pot,
};

pub(crate) const VINE: &str = "alexscaves:archaic_vine";
pub(crate) const VINE_PLANT: &str = "alexscaves:archaic_vine_plant";
const SPONGE: &str = "alexscaves:ping_pong_sponge";
pub(crate) const FLYTRAP: &str = "alexscaves:flytrap";
pub(crate) const POTTED_FLYTRAP: &str = "alexscaves:potted_flytrap";
const LICOROOT: &str = "alexscaves:licoroot_vine";
const PLANT: Material = Material {
    template: "minecraft:short_grass",
    hardness: 0.0,
    blast_resistance: 0.0,
    map_color: Some("color_green"),
    sound_from: "minecraft:vine",
    tool_required: false,
};

const MATURE_VINE: u8 = 25;
const VINE_GROW_DECAY: f64 = 0.826;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    block_ticks::require()?;
    Ok(())
}

struct Flytrap;

impl ScheduledBlock for Flytrap {
    fn tick(world: World<'_>, pos: Pos, state: u32) {
        switch_trap(world, pos, state, true);
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let vine_head = (0..=25)
        .map(|age| {
            whole_block(
                "archaic_vine",
                &format!("minecraft:weeping_vines[age={age}]"),
            )
            .with_properties(format!("age={age}"))
        })
        .collect::<Vec<_>>();
    let flytrap = [true, false].map(|open| {
        whole_block(
            if open {
                "flytrap_open"
            } else {
                "flytrap_closed"
            },
            "minecraft:short_grass",
        )
        .with_properties(format!("open={open}"))
    });
    let sponge = [true, false].map(|top| {
        whole_block(
            if top {
                "ping_pong_sponge_top"
            } else {
                "ping_pong_sponge"
            },
            "minecraft:tube_coral_fan[waterlogged=true]",
        )
        .with_properties(format!("top={top}"))
    });
    for (path, label, variants, material, shape) in [
        (
            "archaic_vine",
            "Archaic Vine",
            vine_head.as_slice(),
            Material {
                template: "minecraft:weeping_vines",
                ..PLANT
            },
            bounds([4.0, 9.0, 4.0], [12.0, 16.0, 12.0]),
        ),
        (
            "archaic_vine_plant",
            "Archaic Vine Plant",
            &[whole_block(
                "archaic_vine_plant",
                "minecraft:weeping_vines_plant",
            )],
            Material {
                template: "minecraft:weeping_vines_plant",
                ..PLANT
            },
            bounds([1.0, 0.0, 1.0], [15.0, 16.0, 15.0]),
        ),
        (
            "flytrap",
            "Flytrap",
            flytrap.as_slice(),
            Material {
                map_color: Some("color_red"),
                sound_from: "minecraft:hanging_roots",
                ..PLANT
            },
            bounds([3.5, 0.0, 3.5], [12.5, 21.0, 12.5]),
        ),
        (
            "ping_pong_sponge",
            "Ping Pong Sponge",
            sponge.as_slice(),
            Material {
                template: "minecraft:tube_coral_fan",
                map_color: Some("snow"),
                sound_from: "minecraft:seagrass",
                ..PLANT
            },
            bounds([3.0, 0.0, 3.0], [13.0, 16.0, 13.0]),
        ),
    ] {
        let id = format!("alexscaves:{path}");
        register_block(
            content,
            physics,
            registry,
            (path, label),
            variants,
            None,
            material,
        )?;
        content.set_block_entityless(registry, &id)?;
        if id == VINE_PLANT {
            content.set_block_itemless(registry, &id, Some(VINE))?;
        } else {
            place.set(
                registry,
                &id,
                crate::native_place,
                crate::can_replace,
                id == SPONGE,
            )?;
        }
        for variant in variants {
            let key = if variant.properties.is_empty() {
                id.clone()
            } else {
                format!("{id}[{}]", variant.properties)
            };
            let shape = if id == SPONGE && variant.properties == "top=false" {
                bounds([6.0, 0.0, 6.0], [10.0, 16.0, 10.0])
            } else {
                shape
            };
            content.set_state_shapes(registry, &key, &[], &[shape], None)?;
        }
    }
    for top in [true, false] {
        light.set_emission(registry, &format!("{SPONGE}[top={top}]"), 5)?;
    }
    let potted = [
        whole_block("potted_flytrap_open", "minecraft:potted_poppy")
            .with_properties("open=true".to_owned()),
        whole_block("potted_flytrap_closed", "minecraft:potted_poppy")
            .with_properties("open=false".to_owned()),
    ];
    register_block(
        content,
        physics,
        registry,
        ("potted_flytrap", "Potted Flytrap"),
        &potted,
        None,
        Material {
            template: "minecraft:potted_poppy",
            map_color: None,
            ..PLANT
        },
    )?;
    content.set_potted_plant(registry, POTTED_FLYTRAP, FLYTRAP)?;
    register_pot(content, physics, registry, "underweed", "Underweed")?;
    let ticks = block_ticks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in [FLYTRAP, POTTED_FLYTRAP] {
        ticks.register::<Flytrap>(registry, id)?;
    }

    let mut variants = Vec::<Variant>::with_capacity(24);
    for face in [1, 0, 2, 3, 4, 5] {
        let (name, _, x, y) = FACES[face];
        let (x, y) = if face == 3 { (90, 180) } else { (x, y) };
        for end in [false, true] {
            for wet in [false, true] {
                let model = if end {
                    "licoroot_vine_top"
                } else {
                    "licoroot_vine"
                };
                let physical = if wet {
                    "minecraft:tube_coral_fan[waterlogged=true]"
                } else {
                    "minecraft:short_grass"
                };
                let mut variant = whole_block(model, physical)
                    .with_properties(format!("end={end},facing={name},waterlogged={wet}"));
                (variant.x, variant.y) = (x, y);
                variants.push(variant);
            }
        }
    }
    register_block(
        content,
        physics,
        registry,
        ("licoroot_vine", "Licoroot Vine"),
        &variants,
        None,
        Material {
            map_color: Some("color_black"),
            sound_from: "minecraft:crimson_planks",
            ..PLANT
        },
    )?;
    content.set_block_entityless(registry, LICOROOT)?;
    place.set(
        registry,
        LICOROOT,
        crate::native_place,
        crate::can_replace,
        true,
    )?;
    for variant in variants {
        let key = format!("{LICOROOT}[{}]", variant.properties);
        let vertical =
            variant.properties.contains("facing=up") || variant.properties.contains("facing=down");
        let shape = if vertical {
            bounds([1.0, 0.0, 1.0], [15.0, 16.0, 15.0])
        } else {
            bounds([0.0, 1.0, 0.0], [16.0, 15.0, 16.0])
        };
        content.set_state_shapes(registry, &key, &[], &[shape], None)?;
        place.set_water_fill(registry, &key, true)?;
        physics.set_state_predicates(
            registry,
            &key,
            StatePredicates {
                piston: Some(PistonReaction::Destroy),
                ..StatePredicates::default()
            },
        )?;
    }
    items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(
            registry,
            LICOROOT,
            &Food(1, 0.1).defaults_with_effects(vec![crate::static_materials::consume_effect(
                "minecraft:nausea",
                200,
                0.1,
            )])?,
        )
}

fn bounds(min: [f64; 3], max: [f64; 3]) -> CollisionBox {
    CollisionBox {
        min: min.map(|value| value / 16.0),
        max: max.map(|value| value / 16.0),
    }
}

fn describe(state: u32) -> Option<(String, String)> {
    let state = CONTENT.get()?.describe_state(state)?;
    Some(match state.split_once('[') {
        Some((id, props)) => (id.to_owned(), props.trim_end_matches(']').to_owned()),
        None => (state, String::new()),
    })
}

fn block(world: World<'_>, pos: Pos) -> Option<(String, String)> {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    describe(state[0])
}

fn has_block(world: World<'_>, pos: Pos, id: &str) -> bool {
    block(world, pos).is_some_and(|(block, _)| block == id)
}

fn face(props: &str) -> Option<usize> {
    props.split(',').find_map(|prop| {
        let facing = prop.strip_prefix("facing=")?;
        FACES.iter().position(|&(name, ..)| name == facing)
    })
}

fn licoroot_state(world: World<'_>, pos: Pos, facing: usize, wet: bool) -> Option<u32> {
    let name = FACES.get(facing)?.0;
    let end = !has_block(world, relative(pos, facing), LICOROOT);
    CONTENT.get()?.state(&format!(
        "{LICOROOT}[end={end},facing={name},waterlogged={wet}]"
    ))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (id, _) = describe(context.hit.default_state)?;
    let world = context.world;
    let pos = context.hit.position;
    let content = CONTENT.get()?;
    let result = match id.as_str() {
        SPONGE if context.hit.water_source => {
            let top = !has_block(world, relative(pos, 1), SPONGE);
            content.state(&format!("{SPONGE}[top={top}]"))
        }
        SPONGE => return Some(UNLOADED_STATE),
        LICOROOT => licoroot_state(
            world,
            pos,
            usize::from(context.hit.clicked_face),
            context.hit.water_source,
        ),
        FLYTRAP | VINE => Some(context.hit.default_state),
        _ => return None,
    }?;
    Some(if survives(world, pos, result) == Some(false) {
        UNLOADED_STATE
    } else {
        result
    })
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (id, props) = describe(state)?;
    Some(match id.as_str() {
        FLYTRAP => block(world, relative(pos, 0))
            .is_some_and(|(id, _)| crate::primordial_plants::bush_soil(&id)),
        VINE | VINE_PLANT => {
            let above = relative(pos, 1);
            world.face_sturdy(above, 0)
                || has_block(world, above, VINE_PLANT)
                || has_block(world, above, VINE)
        }
        SPONGE => {
            let below = relative(pos, 0);
            has_block(world, below, SPONGE)
                || (world.face_sturdy(below, 1)
                    && !has_block(world, below, "minecraft:magma_block"))
        }
        LICOROOT => {
            let facing = face(&props)?;
            let backing = relative(pos, facing ^ 1);
            world.face_sturdy(backing, facing as u8)
                || block(world, backing)
                    .is_some_and(|(id, props)| id == LICOROOT && face(&props) == Some(facing))
        }
        _ => return None,
    })
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let (id, props) = describe(query.state)?;
    let content = CONTENT.get()?;
    let world = query.world;
    let pos = query.position;
    if survives(world, pos, query.state) == Some(false) {
        return content.state(if id == SPONGE || props.contains("waterlogged=true") {
            "minecraft:water[level=0]"
        } else {
            "minecraft:air"
        });
    }
    match id.as_str() {
        SPONGE if query.direction == 1 => {
            let top = !has_block(world, relative(pos, 1), SPONGE);
            content.state(&format!("{SPONGE}[top={top}]"))
        }
        VINE if query.direction == 0
            && (has_block(world, relative(pos, 0), VINE)
                || has_block(world, relative(pos, 0), VINE_PLANT)) =>
        {
            content.state(VINE_PLANT)
        }
        VINE_PLANT
            if query.direction == 0
                && !has_block(world, relative(pos, 0), VINE)
                && !has_block(world, relative(pos, 0), VINE_PLANT) =>
        {
            content.state(&format!("{VINE}[age=0]"))
        }
        LICOROOT => licoroot_state(
            world,
            pos,
            face(&props)?,
            props.contains("waterlogged=true"),
        ),
        _ => None,
    }
    .filter(|&next| next != query.state)
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some((id, props)) = describe(state) else {
        return false;
    };
    if matches!(id.as_str(), VINE | VINE_PLANT) {
        return true;
    }
    if !matches!(id.as_str(), FLYTRAP | POTTED_FLYTRAP) {
        return false;
    }
    let open = props == "open=true";
    if switch_trap(world, pos, state, !open)
        && open
        && let (Ok(ticks), Some(delay)) = (block_ticks::require(), world.random_int(100))
    {
        ticks.schedule(world, pos, 100 + delay as u32);
    }
    true
}

fn switch_trap(world: World<'_>, pos: Pos, state: u32, open: bool) -> bool {
    let Some((id, _)) = describe(state) else {
        return false;
    };
    if !matches!(id.as_str(), FLYTRAP | POTTED_FLYTRAP) {
        return false;
    }
    let Some(next) = CONTENT
        .get()
        .and_then(|api| api.state(&format!("{id}[open={open}]")))
    else {
        return false;
    };
    next != state
        && world.compare_transition(
            BlockUpdate {
                position: pos,
                state: next,
                flags: UPDATE_CLIENTS,
            },
            state,
            None,
        )
}

fn vine_age(properties: &str) -> Option<u8> {
    properties
        .split(',')
        .find_map(|property| property.strip_prefix("age=")?.parse().ok())
        .filter(|&age| age <= MATURE_VINE)
}

fn is_air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

fn next_vine_age(age: u8) -> u8 {
    age.saturating_add(1).min(MATURE_VINE)
}

/// The release overrides Archaic Vine randomTick with a no-op. Only bonemeal
/// enters GrowingPlantHeadBlock's deliberate growth path.
fn grow_vine(world: World<'_>, mut pos: Pos) -> Option<bool> {
    let content = *CONTENT.get()?;
    let bottom = world.min_y()?;
    let head = loop {
        let (id, props) = block(world, pos)?;
        if id == VINE {
            break vine_age(&props)?;
        }
        if id != VINE_PLANT || pos.y <= bottom {
            return Some(false);
        }
        pos = relative(pos, 0);
    };
    if pos.y <= bottom || !block(world, relative(pos, 0)).is_some_and(|(id, _)| is_air(&id)) {
        return Some(false);
    }
    let mut chance = 1.0;
    let mut age = head;
    while pos.y > bottom && world.random_double()? < chance {
        let target = relative(pos, 0);
        let mut loaded = [UNLOADED_STATE];
        world.read(&[target], &mut loaded);
        if !describe(loaded[0]).is_some_and(|(id, _)| is_air(&id)) {
            break;
        }
        age = next_vine_age(age);
        let expected = loaded[0];
        let next = content.state(&format!("{VINE}[age={age}]"))?;
        if !world.compare_transition(
            BlockUpdate {
                position: target,
                state: next,
                flags: UPDATE_ALL,
            },
            expected,
            None,
        ) {
            break;
        }
        // Neighbor-shape dispatch turns the previous head into the supporting body.
        pos = target;
        chance *= VINE_GROW_DECAY;
    }
    Some(true)
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (id, _) = describe(state)?;
    match id.as_str() {
        VINE | VINE_PLANT => Some(grow_vine(world, pos).unwrap_or(false)),
        FLYTRAP => {
            let Some((stacks, item)) = stacks::require()
                .ok()
                .zip(fastnbt::to_bytes(&fastnbt::nbt!({"id": FLYTRAP,"count":1i32})).ok())
            else {
                return Some(false);
            };
            let mut at = pos.center();
            at[1] += 0.15;
            Some(stacks.spawn(world, at, [0.0, 0.15, 0.0], &item).is_some())
        }
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn vine_age_caps_and_air_admission_does_not_treat_liquid_or_replaceable_as_empty() {
    assert_eq!(next_vine_age(24), 25);
    assert_eq!(next_vine_age(25), 25);
    assert!(is_air("minecraft:cave_air"));
    assert!(!is_air("minecraft:water"));
    assert!(!is_air("minecraft:short_grass"));
}
