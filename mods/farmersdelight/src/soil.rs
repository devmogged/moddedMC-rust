use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, ContentEvent, NEIGHBOR_CHANGED},
    block_physics,
    content::{Block, Content, Placement, State, World, WorldExtension},
    effects::{self, Effects},
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock, UseOnBlock, UseResult},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;

use crate::{
    crops::{at, update},
    pot::Stack,
};

pub(super) const COMPOST: &str = "farmersdelight:organic_compost";
const SOIL: &str = "farmersdelight:rich_soil";
pub(super) const FARMLAND: &str = "farmersdelight:rich_soil_farmland";
const BROWN: &str = "farmersdelight:brown_mushroom_colony";
const RED: &str = "farmersdelight:red_mushroom_colony";
pub(super) const TICKING: [&str; 5] = [COMPOST, SOIL, FARMLAND, BROWN, RED];
const MAX_COMPOST: usize = 7;
const MAX_MOISTURE: usize = 7;
const MAX_COLONY_AGE: usize = 3;
const GROW_LIGHT_LIMIT: u8 = 13;

struct Host {
    tags: Tags,
    stacks: ItemStacks,
    effects: Effects,
}

static HOST: OnceLock<Host> = OnceLock::new();

struct States {
    compost: [Option<u32>; MAX_COMPOST + 1],
    soil: Option<u32>,
    farmland: [Option<u32>; MAX_MOISTURE + 1],
    colonies: [[Option<u32>; MAX_COLONY_AGE + 1]; 2],
}

static STATES: OnceLock<States> = OnceLock::new();
const MUSHROOMS: [&str; 2] = ["minecraft:brown_mushroom", "minecraft:red_mushroom"];

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    block_physics::require()?;
    for extension in [
        WorldExtension::SkyLight,
        WorldExtension::RawBrightness,
        WorldExtension::FaceSturdy,
        WorldExtension::BlockSolid,
        WorldExtension::FluidId,
        WorldExtension::WeatherState,
        WorldExtension::Surface,
        WorldExtension::CompareTransition,
        WorldExtension::RandomDistributions,
    ] {
        content.require_extension(extension)?;
    }
    content.require_state_shapes()?;
    let _ = HOST.set(Host {
        tags: tags::require()?,
        stacks: stacks::require()?,
        effects: effects::require()?,
    });
    Ok(())
}

fn states() -> Option<&'static States> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        States {
            compost: std::array::from_fn(|stage| {
                content.state(&format!("{COMPOST}[composting={stage}]"))
            }),
            soil: content.state(SOIL),
            farmland: std::array::from_fn(|moisture| {
                content.state(&format!("{FARMLAND}[moisture={moisture}]"))
            }),
            colonies: [BROWN, RED]
                .map(|id| std::array::from_fn(|age| content.state(&format!("{id}[age={age}]")))),
        }
    }))
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    }
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let props = std::array::from_fn::<_, { MAX_COMPOST + 1 }, _>(|i| format!("composting={i}"));
    let models = std::array::from_fn::<_, { MAX_COMPOST + 1 }, _>(|i| {
        format!("farmersdelight:block/organic_compost_stage{}", i / 2)
    });
    let variants: Vec<_> = props
        .iter()
        .zip(&models)
        .map(|(prop, model)| state(prop, "minecraft:coarse_dirt", model))
        .collect();
    content.add_block(
        reg,
        &Block {
            id: COMPOST,
            display_name: "Organic Compost",
            entity: "",
            item_model: "farmersdelight:item/organic_compost",
            states: &variants,
        },
        None,
    )?;
    // The release changes the dirt copy to strength(1.2) and SoundType.CROP.
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, COMPOST, 1.2, 1.2, false, "minecraft:wheat")?;
    content.add_block(
        reg,
        &Block {
            id: SOIL,
            display_name: "Rich Soil",
            entity: "",
            item_model: "farmersdelight:item/rich_soil",
            states: &[state(
                "",
                "minecraft:dirt",
                "farmersdelight:block/rich_soil",
            )],
        },
        None,
    )?;
    let props = std::array::from_fn::<_, { MAX_MOISTURE + 1 }, _>(|i| format!("moisture={i}"));
    let physical = std::array::from_fn::<_, { MAX_MOISTURE + 1 }, _>(|i| {
        format!("minecraft:farmland[moisture={i}]")
    });
    let variants: Vec<_> = props
        .iter()
        .zip(&physical)
        .enumerate()
        .map(|(moisture, (prop, physical))| {
            state(
                prop,
                physical,
                if moisture == MAX_MOISTURE {
                    "farmersdelight:block/rich_soil_farmland_moist"
                } else {
                    "farmersdelight:block/rich_soil_farmland"
                },
            )
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: FARMLAND,
            display_name: "Rich Soil Farmland",
            entity: "",
            item_model: "farmersdelight:item/rich_soil_farmland",
            states: &variants,
        },
        None,
    )?;

    let props = ["age=0", "age=1", "age=2", "age=3"];
    for (id, name, physical) in [
        (BROWN, "Brown Mushroom Colony", MUSHROOMS[0]),
        (RED, "Red Mushroom Colony", MUSHROOMS[1]),
    ] {
        let path = id
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?
            .1;
        let models = std::array::from_fn::<_, { MAX_COLONY_AGE + 1 }, _>(|age| {
            format!("farmersdelight:block/{path}_stage{age}")
        });
        let variants: Vec<_> = props
            .iter()
            .zip(&models)
            .map(|(prop, model)| state(prop, physical, model))
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &variants,
            },
            Some(crate::place_block),
        )?;
        for (age, prop) in props.iter().enumerate() {
            let min = (4 - age) as f64 / 16.0;
            let max = (12 + age) as f64 / 16.0;
            let outline = CollisionBox {
                min: [min, 0.0, min],
                max: [max, (8 + age * 2) as f64 / 16.0, max],
            };
            content.set_state_shapes(reg, &format!("{id}[{prop}]"), &[], &[outline], None)?;
        }
    }
    Ok(())
}

fn block(state: u32) -> Option<String> {
    let mut name = crate::CONTENT.get()?.describe_state(state)?;
    if let Some(index) = name.find('[') {
        name.truncate(index);
    }
    Some(name)
}

fn above(pos: Pos) -> Pos {
    Pos {
        y: pos.y + 1,
        ..pos
    }
}

fn below(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

fn colony(ids: &States, state: u32) -> Option<(usize, usize)> {
    ids.colonies.iter().enumerate().find_map(|(kind, ages)| {
        ages.iter()
            .position(|&id| id == Some(state))
            .map(|age| (kind, age))
    })
}

pub(super) fn moisture(state: u32) -> Option<usize> {
    states()?.farmland.iter().position(|&id| id == Some(state))
}

fn root_support(world: World<'_>, pos: Pos) -> bool {
    let Some(host) = HOST.get() else { return false };
    let floor = below(pos);
    let native = at(world, floor).and_then(block).is_some_and(|id| {
        host.tags
            .contains("block", "minecraft:mushroom_grow_block", &id)
    });
    native
        || world
            .raw_brightness(pos, 0)
            .is_some_and(|light| light < GROW_LIGHT_LIMIT)
            && world.face_sturdy(floor, 1)
}

fn farmland_survives(world: World<'_>, pos: Pos) -> bool {
    let above = above(pos);
    world.block_solid(above) != Some(true)
        || at(world, above).and_then(block).is_some_and(|id| {
            matches!(id.as_str(), "minecraft:melon" | "minecraft:pumpkin")
                || HOST.get().is_some_and(|host| {
                    host.tags
                        .contains("block", "minecraft:maintains_farmland", &id)
                })
        })
}

// The placement selector can only return variants of the original block.
pub(super) fn placed(context: &BlockItemPlaced<'_>) -> Option<()> {
    moisture(context.state)?;
    if !farmland_survives(context.world, context.position) {
        context.world.compare_transition(
            update(context.position, states()?.soil?),
            context.state,
            None,
        );
    }
    Some(())
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let ids = states()?;
    let (kind, _) = colony(ids, context.state)?;
    root_support(context.world, context.position)
        .then_some(ids.colonies[kind][0])
        .flatten()
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    colony(states()?, state).map(|_| root_support(world, pos))
}

pub(super) fn comparator(state: u32) -> Option<u8> {
    let stage = states()?.compost.iter().position(|&id| id == Some(state))?;
    u8::try_from(MAX_COMPOST + 1 - stage).ok()
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(ids) = states() else { return };
    for event in events {
        if event.reason != NEIGHBOR_CHANGED {
            continue;
        }
        let is_moisture = moisture(event.state).is_some();
        let is_colony = !is_moisture && colony(ids, event.state).is_some();
        if (!is_moisture && !is_colony) || at(world, event.position) != Some(event.state) {
            continue;
        }
        if is_moisture && !farmland_survives(world, event.position) {
            if let Some(soil) = ids.soil {
                world.compare_transition(update(event.position, soil), event.state, None);
            }
        } else if is_colony && !root_support(world, event.position) {
            world.destroy(event.position, true);
        }
    }
}

fn compost(
    world: World<'_>,
    pos: Pos,
    stage: usize,
    state: u32,
    ids: &States,
    host: &Host,
) -> Option<()> {
    let positions = std::array::from_fn::<_, 27, _>(|index| Pos {
        x: pos.x + (index % 3) as i32 - 1,
        y: pos.y + (index / 3 % 3) as i32 - 1,
        z: pos.z + (index / 9) as i32 - 1,
    });
    let mut states = [0; 27];
    if !world.read(&positions, &mut states) {
        return None;
    }
    let activators = states
        .into_iter()
        .filter_map(block)
        .filter(|id| {
            host.tags
                .contains("block", "farmersdelight:compost_activators", id)
        })
        .count();
    let wet = positions
        .iter()
        .any(|&neighbor| world.fluid_id(neighbor).as_deref() == Some("minecraft:water"));
    let bright = positions.iter().any(|&neighbor| {
        world
            .sky_light(above(neighbor))
            .is_some_and(|light| light > 12)
    });
    if let Some(next) =
        compost_next_state(ids, stage, activators, bright, wet, || world.random_float())
    {
        world.compare_transition(update(pos, next), state, None);
    }
    Some(())
}

fn compost_chance(activators: usize, bright: bool, wet: bool) -> f32 {
    // Keep Java float rounding: each activator is added separately, then sky and water.
    let chance = (0..activators).fold(0.0_f32, |chance, _| chance + 0.02);
    chance + if bright { 0.1 } else { 0.05 } + if wet { 0.1 } else { 0.0 }
}

fn compost_next_state(
    ids: &States,
    stage: usize,
    activators: usize,
    bright: bool,
    wet: bool,
    draw: impl FnOnce() -> Option<f32>,
) -> Option<u32> {
    let chance = compost_chance(activators, bright, wet);
    if compost_roll(chance, draw) {
        if stage == MAX_COMPOST {
            return ids.soil;
        }
        return ids.compost.get(stage + 1).copied().flatten();
    }
    None
}

fn compost_roll(chance: f32, draw: impl FnOnce() -> Option<f32>) -> bool {
    draw().is_some_and(|roll| (0.0..1.0).contains(&roll) && roll <= chance)
}

fn boost(world: World<'_>, pos: Pos, host: &Host) {
    let chance = crate::config::get().farming.rich_soil_boost_chance;
    if chance == 0.0 || f64::from(rand::rng().random::<f32>()) > chance {
        return;
    }
    for (candidate, hanging) in [(above(pos), false), (below(pos), true)] {
        let Some(state) = at(world, candidate) else {
            continue;
        };
        let Some(block) = block(state) else { continue };
        let growing_under =
            host.tags
                .contains("block", "farmersdelight:planted_from_below", &block);
        if growing_under != hanging
            || host
                .tags
                .contains("block", "farmersdelight:unaffected_by_rich_soil", &block)
        {
            continue;
        }
        if crate::crops::boost(world, candidate, state) || world.bonemeal(candidate, state) {
            host.effects.particles(
                world,
                "minecraft:happy_villager",
                center(candidate),
                [0.3, 0.2, 0.3],
                0.05,
                5,
            );
            return;
        }
    }
}

fn moist(world: World<'_>, pos: Pos) -> bool {
    if world.weather_state().is_some_and(|weather| weather.raining)
        && world
            .surface_height(pos.x, pos.z, moddedmc_api::abi::heightmap::MOTION_BLOCKING)
            .is_some_and(|y| y <= pos.y + 1)
    {
        return true;
    }
    (0..=1).any(|y| {
        (-4..=4).any(|x| {
            (-4..=4).any(|z| {
                world
                    .fluid_id(Pos {
                        x: pos.x + x,
                        y: pos.y + y,
                        z: pos.z + z,
                    })
                    .as_deref()
                    == Some("minecraft:water")
            })
        })
    })
}

pub(super) fn random(world: World<'_>, pos: Pos, state: u32) -> Option<()> {
    let ids = states()?;
    let host = HOST.get()?;
    if let Some(stage) = ids.compost.iter().position(|&id| id == Some(state)) {
        return compost(world, pos, stage, state, ids, host);
    }
    if ids.soil == Some(state) {
        let top = above(pos);
        if let Some((current, kind)) = at(world, top).and_then(|state| {
            let id = block(state)?;
            Some((
                state,
                MUSHROOMS.iter().position(|&mushroom| mushroom == id)?,
            ))
        }) {
            world.compare_transition(update(top, ids.colonies[kind][0]?), current, None);
        } else {
            boost(world, pos, host);
        }
    } else if let Some(moisture) = ids.farmland.iter().position(|&id| id == Some(state)) {
        if moist(world, pos) {
            if moisture == MAX_MOISTURE {
                boost(world, pos, host);
            } else {
                world.compare_state(pos, state, ids.farmland[MAX_MOISTURE]?);
            }
        } else if moisture > 0 {
            world.compare_state(pos, state, ids.farmland[moisture - 1]?);
        }
    } else if let Some((kind, age)) = colony(ids, state) {
        if age < MAX_COLONY_AGE
            && at(world, below(pos)).and_then(block).is_some_and(|floor| {
                host.tags.contains(
                    "block",
                    "farmersdelight:mushroom_colony_growable_on",
                    &floor,
                )
            })
            && rand::rng().random_range(0..4) == 0
        {
            world.compare_state(pos, state, ids.colonies[kind][age + 1]?);
        }
    } else {
        return None;
    }
    Some(())
}

pub(super) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let ids = states()?;
    let (kind, age) = colony(ids, state)?;
    if age == MAX_COLONY_AGE {
        return Some(false);
    }
    let next = (age + rand::rng().random_range(1..=2)).min(MAX_COLONY_AGE);
    Some(world.compare_state(pos, state, ids.colonies[kind][next]?))
}

fn allows_tilling_above(id: Option<&str>) -> bool {
    // The release checks BlockState.isAir(), not specifically the default air block.
    matches!(
        id,
        Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
    )
}

pub(super) fn till(args: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let ids = states()?;
    let pos = args.position;
    let before = at(args.world, pos)?;
    if ids.soil != Some(before)
        || !args.item.ends_with("_hoe")
        || !allows_tilling_above(at(args.world, above(pos)).and_then(block).as_deref())
    {
        return None;
    }
    let host = HOST.get()?;
    if !args
        .world
        .compare_transition(update(pos, ids.farmland[0]?), before, None)
    {
        return Some(UseResult::Fail);
    }
    if !args.creative
        && let Some(bytes) = args.stack.read()
        && let Some(next) = host.stacks.damage(&bytes, 1)
    {
        args.stack.write(&next);
    }
    host.effects.play_sound(
        args.world,
        center(pos),
        "minecraft:item.hoe.till",
        effects::SOUND_BLOCKS,
        1.0,
        1.0,
    );
    Some(UseResult::Success)
}

pub(super) fn use_colony(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let ids = states()?;
    let (kind, age) = colony(ids, args.state)?;
    if age == 0 {
        return None;
    }
    let host = HOST.get()?;
    let bytes = args.stack.read()?;
    let item = Stack::read(&bytes)?;
    let shears =
        item.id == "minecraft:shears" || host.tags.contains("item", "c:tools/shear", &item.id);
    let knife = host.tags.contains("item", "c:tools/knife", &item.id);
    if !shears && !knife {
        return None;
    }
    let count = if shears { 1 } else { age };
    if !args
        .world
        .compare_state(args.position, args.state, ids.colonies[kind][age - count]?)
    {
        return Some(BlockUseResult::Fail);
    }
    let drop = Stack::plain(MUSHROOMS[kind])
        .with_count(u32::try_from(count).ok()?)
        .bytes()?;
    let position = center(args.position);
    host.stacks
        .spawn(args.world, position, [0.0, 0.125, 0.0], &drop);
    if !args.creative
        && let Some(next) = host.stacks.damage(&bytes, 1)
    {
        args.stack.write(&next);
    }
    let sound = if shears {
        "minecraft:entity.sheep.shear"
    } else {
        "minecraft:block.grass.break"
    };
    host.effects
        .play_sound(args.world, position, sound, effects::SOUND_BLOCKS, 1.0, 1.0);
    Some(BlockUseResult::Success)
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_COMPOST, States, allows_tilling_above, compost_chance, compost_next_state, compost_roll,
    };

    #[test]
    fn rich_soil_tilling_checks_all_builtin_air_and_rejects_unknown_states() {
        for air in ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"] {
            assert!(allows_tilling_above(Some(air)));
        }
        for blocked in [
            None,
            Some("minecraft:glass"),
            Some("minecraft:water"),
            Some("test:cave_air"),
        ] {
            assert!(!allows_tilling_above(blocked));
        }
    }

    #[test]
    fn compost_world_roll_is_inclusive_and_drawn_once() {
        let chance = 0.05_f32;
        let mut calls = 0;
        for (roll, expected) in [
            (Some(0.0), true),
            (Some(chance), true),
            (Some(f32::from_bits(chance.to_bits() + 1)), false),
            (Some(-0.01), false),
            (Some(1.0), false),
            (Some(f32::NAN), false),
            (Some(f32::INFINITY), false),
            (None, false),
        ] {
            let before = calls;
            assert_eq!(
                compost_roll(chance, || {
                    calls += 1;
                    roll
                }),
                expected
            );
            assert_eq!(calls, before + 1);
        }
    }

    fn states() -> States {
        States {
            compost: [
                Some(10),
                Some(11),
                Some(12),
                Some(13),
                Some(14),
                Some(15),
                Some(16),
                Some(17),
            ],
            soil: Some(99),
            farmland: [None; 8],
            colonies: [[None; 4]; 2],
        }
    }

    #[test]
    fn compost_draw_is_inclusive_and_advances_only_the_expected_state() {
        let states = states();
        let mut calls = 0;
        let next = compost_next_state(&states, 2, 0, false, false, || {
            calls += 1;
            Some(0.05)
        });
        assert_eq!(next, Some(13));
        assert_eq!(calls, 1);
        let above_threshold = f32::from_bits(0.05_f32.to_bits() + 1);
        assert_eq!(
            compost_next_state(&states, 2, 0, false, false, || Some(above_threshold)),
            None
        );
        for roll in [None, Some(f32::NAN), Some(-0.01), Some(1.0)] {
            assert_eq!(
                compost_next_state(&states, 2, 0, false, false, || roll),
                None
            );
        }
        assert_eq!(
            compost_next_state(&states, MAX_COMPOST, 0, false, false, || Some(0.05)),
            Some(99)
        );
    }

    #[test]
    fn compost_water_sky_and_neighbor_activators_are_separate_terms() {
        let states = states();
        assert_eq!(compost_chance(0, false, false), 0.05);
        assert_eq!(compost_chance(0, true, false), 0.1);
        assert_eq!(compost_chance(0, true, true), 0.1_f32 + 0.1);
        let at_activator = || Some(0.065);
        assert_eq!(
            compost_next_state(&states, 2, 0, false, false, at_activator),
            None
        );
        assert_eq!(
            compost_next_state(&states, 2, 1, false, false, at_activator),
            Some(13)
        );
    }
}
