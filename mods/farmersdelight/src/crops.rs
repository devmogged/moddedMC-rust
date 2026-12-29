pub(super) mod ropes;

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_physics,
    content::{Block, BlockUpdate, Content, ContentEvent, State, World, WorldExtension},
    effects::{self, Effects},
    fluid_world::{self, FluidWorld},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, UseBlock, UseOnBlock, UseResult,
    },
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;
use serde::Deserialize;

static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static FLUIDS: OnceLock<FluidWorld> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static STATES: OnceLock<States> = OnceLock::new();

const ONION: usize = 0;
const CABBAGE: usize = 1;
const RICE: usize = 2;
const PANICLES: usize = 3;
const BUDDING: usize = 4;
const TOMATO: usize = 5;
const HANGING: usize = 6;
const MAX_AGE: [u8; 7] = [7, 7, 3, 3, 3, 3, 3];
// RiceBlock and RicePaniclesBlock share the same inset and height at each age.
const RICE_OUTLINE: [(f64, f64); 4] = [(3., 8.), (3., 10.), (2., 12.), (1., 16.)];
const TOMATO_OUTLINE: CollisionBox = CollisionBox {
    min: [2. / 16., 0., 2. / 16.],
    max: [14. / 16., 1., 14. / 16.],
};

const NAMES: [&str; 7] = [
    "farmersdelight:onions",
    "farmersdelight:cabbages",
    "farmersdelight:rice",
    "farmersdelight:rice_panicles",
    "farmersdelight:budding_tomatoes",
    "farmersdelight:tomatoes",
    "farmersdelight:tomatoes_on_rope",
];

const MODELS: [&str; 7] = [
    "farmersdelight:item/onion",
    "farmersdelight:item/cabbage_seeds",
    "farmersdelight:item/rice",
    "farmersdelight:item/rice_panicle",
    "farmersdelight:item/tomato_seeds",
    "farmersdelight:item/tomato_seeds",
    "farmersdelight:item/tomato_seeds",
];

const VARIANTS: [&str; 7] = [
    include_str!("../resources/assets/farmersdelight/blockstates/onions.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/cabbages.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/rice.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/rice_panicles.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/budding_tomatoes.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/tomatoes.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/tomatoes_on_rope.json"),
];

#[derive(Deserialize)]
struct Variant {
    model: String,
}

#[derive(Deserialize)]
struct BlockStates {
    variants: std::collections::BTreeMap<String, Variant>,
}

#[derive(Clone, Copy)]
struct Crop {
    kind: usize,
    age: u8,
    alternate: bool,
}

struct States {
    crops: HashMap<u32, Crop>,
    by_age: [[u32; 8]; NAMES.len()],
    rice_supporting: [u32; 4],
    unripe_ropelogged_tomato: Option<u32>,
    farmland: [Option<u32>; 8],
    rope: [Option<u32>; 64],
    air: u32,
    panicle_air: [Option<u32>; 3],
}

fn states() -> Option<&'static States> {
    let content = *super::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        let mut crops = HashMap::new();
        let mut by_age = [[moddedmc_api::abi::UNLOADED_STATE; 8]; NAMES.len()];
        let mut rice_supporting = [moddedmc_api::abi::UNLOADED_STATE; 4];
        for (kind, block) in NAMES.iter().enumerate() {
            let max = if kind == BUDDING { 4 } else { MAX_AGE[kind] };
            for age in 0..=max {
                for &alternate in if matches!(kind, RICE | TOMATO) {
                    &[false, true][..]
                } else {
                    &[false][..]
                } {
                    let suffix = match kind {
                        RICE => format!("age={age},supporting={alternate}"),
                        TOMATO => format!("age={age},ropelogged={alternate}"),
                        _ => format!("age={age}"),
                    };
                    if let Some(state) = content.state(&format!("{block}[{suffix}]")) {
                        crops.insert(
                            state,
                            Crop {
                                kind,
                                age,
                                alternate,
                            },
                        );
                        if alternate && kind == RICE {
                            rice_supporting[usize::from(age)] = state;
                        } else if !alternate {
                            by_age[kind][usize::from(age)] = state;
                        }
                    }
                }
            }
        }
        States {
            crops,
            by_age,
            rice_supporting,
            unripe_ropelogged_tomato: content
                .state("farmersdelight:tomatoes[age=0,ropelogged=true]"),
            farmland: std::array::from_fn(|i| {
                content.state(&format!("minecraft:farmland[moisture={i}]"))
            }),
            rope: std::array::from_fn(|bits| content.state(&ropes::selector(bits))),
            air: content.state("minecraft:air").unwrap_or_default(),
            panicle_air: ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
                .map(|name| content.state(name)),
        }
    }))
}

pub fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    moddedmc_api::items::require_block_defaults()?;
    block_physics::require()?;
    content.require_state_shapes()?;
    content.require_block_entityless()?;
    content.require_block_itemless()?;
    content.require_random_tick()?;
    content.require_extension(WorldExtension::RawBrightness)?;
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::CompareState)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    content.require_extension(WorldExtension::RingBell)?;
    content.require_sneak_use()?;
    ropes::start()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::VanillaItemUse)?;
    interaction.require_extension(InteractionExtension::Bonemeal)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PlaceHeldBlock)?;
    interaction.require_extension(InteractionExtension::PlayerDestroyed)?;
    let _ = INTERACTION.set(interaction);
    let _ = FLUIDS.set(fluid_world::require()?);
    let _ = TAGS.set(tags::require()?);
    let _ = STACKS.set(stacks::require()?);
    let _ = EFFECTS.set(effects::require()?);
    Ok(())
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    ropes::register(content, registry)?;
    for (kind, name) in [
        "Onions",
        "Cabbages",
        "Rice",
        "Rice Panicles",
        "Budding Tomatoes",
        "Tomatoes",
        "Tomatoes on Rope",
    ]
    .into_iter()
    .enumerate()
    {
        let data: BlockStates = serde_json::from_str(VARIANTS[kind])
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let variants: Vec<_> = data
            .variants
            .iter()
            .map(|(properties, variant)| State {
                properties,
                physical: if kind == RICE {
                    "minecraft:small_dripleaf[waterlogged=true]"
                } else if kind == HANGING {
                    "minecraft:weeping_vines_plant"
                } else {
                    "minecraft:wheat"
                },
                model: &variant.model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: NAMES[kind],
                display_name: name,
                entity: "",
                item_model: MODELS[kind],
                states: &variants,
            },
            None,
        )?;
        if kind == RICE {
            // Rice is the owned block item and supplies two villager food points.
            // Rice panicles can be picked up, but provide no food component.
            let defaults = fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:villager_food": {"nutrition": 2i32}}
            });
            let bytes =
                fastnbt::to_bytes(&defaults).map_err(|_| RegistrationError::InvalidDefinition)?;
            moddedmc_api::items::require_block_defaults()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, NAMES[RICE], &bytes)?;
            // Only the submerged stalk overrides wheat strength, not the panicles.
            block_physics::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, NAMES[RICE], 0.2, 0.2, false, "minecraft:wheat")?;
        }
        // Age, rope and support are block state properties. No crop stores a block entity.
        content.set_block_entityless(registry, NAMES[kind])?;
        // Rice already has the same block and item ID.
        if kind != RICE {
            let planting_item = match kind {
                ONION => Some("farmersdelight:onion"),
                CABBAGE => Some("farmersdelight:cabbage_seeds"),
                BUDDING => Some("farmersdelight:tomato_seeds"),
                _ => None,
            };
            content.set_block_itemless(registry, NAMES[kind], planting_item)?;
        }
        // The original crops have no collision but do have selection geometry.
        // Explicit empty collision also keeps their client carriers transparent
        // when a live block update causes skylight to be recalculated.
        for properties in data.variants.keys() {
            let outline = if matches!(kind, TOMATO | HANGING) {
                TOMATO_OUTLINE
            } else {
                let age = properties
                    .strip_prefix("age=")
                    .and_then(|properties| properties.split(',').next())
                    .and_then(|age| age.parse::<usize>().ok())
                    .ok_or(RegistrationError::InvalidDefinition)?;
                let (inset, height) = match kind {
                    ONION => Some((0., 2. + age as f64)),
                    RICE | PANICLES => RICE_OUTLINE.get(age).copied(),
                    CABBAGE => [2., 3., 5., 7., 8., 9., 9., 10.]
                        .get(age)
                        .map(|height| (0., *height)),
                    _ => [2., 6., 10., 14., 14.].get(age).map(|height| (0., *height)),
                }
                .ok_or(RegistrationError::InvalidDefinition)?;
                let inset = inset / 16.;
                CollisionBox {
                    min: [inset, 0., inset],
                    max: [1. - inset, height / 16., 1. - inset],
                }
            };
            content.set_state_shapes(
                registry,
                &format!("{}[{properties}]", NAMES[kind]),
                &[],
                &[outline],
                None,
            )?;
        }
    }
    let ticking: Vec<_> = NAMES.into_iter().chain(crate::soil::TICKING).collect();
    content.on_random_tick(registry, &ticking, random_tick)?;
    content.on_tick_with_external_nbt(registry, check_support_with_external_nbt)?;
    let interaction = INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    interaction.on_use_on_block(registry, plant)?;
    interaction.on_use_block(registry, harvest)?;
    interaction.on_player_destroyed(registry, ropes::player_destroyed)?;
    interaction.on_vanilla_use_on_block(registry, |args| {
        crate::pies::place_pumpkin_pie(args)
            .or_else(|| crate::soil::till(args))
            .unwrap_or(UseResult::Pass)
    })?;
    // Both players and dispensers enter here. The host handles consumption and feedback.
    interaction.on_bonemeal(registry, |world, _, pos, state| {
        crate::soil::bonemeal(world, pos, state)
            .or_else(|| crate::wild::bonemeal(world, pos, state))
            .unwrap_or_else(|| boost(world, pos, state))
    })
}

pub(super) fn at(world: World<'_>, position: Pos) -> Option<u32> {
    let mut out = [moddedmc_api::abi::UNLOADED_STATE];
    (world.read(&[position], &mut out) && out[0] != moddedmc_api::abi::UNLOADED_STATE)
        .then_some(out[0])
}

pub(super) fn offset(pos: Pos, x: i32, y: i32, z: i32) -> Pos {
    pos.offset(x, y, z)
}

pub(super) fn update(position: Pos, state: u32) -> BlockUpdate {
    BlockUpdate {
        position,
        state,
        flags: moddedmc_api::abi::UPDATE_ALL,
    }
}

fn farmland(ids: &States, state: u32) -> bool {
    ids.farmland.contains(&Some(state)) || crate::soil::moisture(state).is_some()
}

fn supports(world: World<'_>, pos: Pos, kind: usize, ids: &States) -> bool {
    let Some(below) = at(world, offset(pos, 0, -1, 0)) else {
        return false;
    };
    if kind == PANICLES {
        return ids.crops.get(&below).is_some_and(|crop| crop.kind == RICE);
    }
    if matches!(kind, TOMATO | HANGING)
        && ids
            .crops
            .get(&below)
            .is_some_and(|crop| matches!(crop.kind, TOMATO | HANGING))
    {
        return true;
    }
    if farmland(ids, below) {
        return true;
    }
    kind == RICE
        && super::CONTENT
            .get()
            .and_then(|content| content.describe_state(below))
            .zip(TAGS.get())
            .is_some_and(|(name, tags)| {
                tags.contains(
                    "block",
                    "farmersdelight:dirt",
                    name.split('[').next().unwrap_or(&name),
                )
            })
}

fn plant(args: &mut UseOnBlock<'_>) -> UseResult {
    if let Some(result) = crate::pies::place_pumpkin_pie(args) {
        return result;
    }
    if let Some(result) = crate::skillet::use_on_block(args) {
        return result;
    }
    let kind = match args.item {
        "farmersdelight:onion" => ONION,
        "farmersdelight:cabbage_seeds" => CABBAGE,
        "farmersdelight:rice" => RICE,
        "farmersdelight:tomato_seeds" => BUDDING,
        _ => return UseResult::Pass,
    };
    let Some(ids) = states() else {
        return UseResult::Fail;
    };
    let pos = offset(args.position, 0, 1, 0);
    let valid_target = if kind == RICE {
        FLUIDS
            .get()
            .and_then(|fluids| fluids.inspect(args.world, pos))
            .is_some_and(|fluid| {
                fluid.liquid_block
                    && fluid.source
                    && fluid.fluid.as_deref() == Some("minecraft:water")
            })
    } else {
        at(args.world, pos) == Some(ids.air)
    };
    if args.face != 1
        || !valid_target
        || !supports(args.world, pos, kind, ids)
        || (kind != RICE
            && !args
                .world
                .raw_brightness(pos, 0)
                .is_some_and(|light| light >= 8))
    {
        return if kind == ONION {
            UseResult::Pass
        } else {
            UseResult::Fail
        };
    }
    if args.world.write(&[update(pos, ids.by_age[kind][0])]) != 1 {
        return UseResult::Fail;
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    UseResult::Success
}

fn growth_denominator(world: World<'_>, pos: Pos, kind: usize, ids: &States) -> u32 {
    let soil =
        std::array::from_fn::<_, 9, _>(|i| offset(pos, i as i32 / 3 - 1, -1, i as i32 % 3 - 1));
    let neighbors =
        std::array::from_fn::<_, 9, _>(|i| offset(pos, i as i32 / 3 - 1, 0, i as i32 % 3 - 1));
    let mut soil_ids = [moddedmc_api::abi::UNLOADED_STATE; 9];
    let mut neighbor_ids = soil_ids;
    world.read(&soil, &mut soil_ids);
    world.read(&neighbors, &mut neighbor_ids);
    let mut speed = 1.0_f32;
    for (i, state) in soil_ids.into_iter().enumerate() {
        if let Some(moisture) = ids
            .farmland
            .iter()
            .position(|candidate| *candidate == Some(state))
            .or_else(|| crate::soil::moisture(state))
        {
            let weight = if moisture == 0 { 1.0 } else { 3.0 };
            speed += if i == 4 { weight } else { weight * 0.25 };
        }
    }
    let same = |i: usize| {
        ids.crops
            .get(&neighbor_ids[i])
            .is_some_and(|crop| crop.kind == kind)
    };
    if ((same(1) || same(7)) && (same(3) || same(5))) || [0, 2, 6, 8].into_iter().any(same) {
        speed *= 0.5;
    }
    (25.0 / speed) as u32 + 1
}

fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    if crate::soil::random(world, pos, state).is_some() {
        return;
    }
    let Some(ids) = states() else { return };
    let Some(&crop) = ids.crops.get(&state) else {
        return;
    };
    if crop.kind == TOMATO && crop.alternate {
        grow(world, pos, state, crop, 0, ids);
        return;
    }
    let (light_pos, min_light) = match crop.kind {
        RICE => (offset(pos, 0, 1, 0), 6),
        _ => (pos, 9),
    };
    if (crop.age >= MAX_AGE[crop.kind]
        && !matches!(crop.kind, BUDDING | TOMATO | HANGING)
        && (crop.kind != RICE || crop.alternate))
        || !world
            .raw_brightness(light_pos, 0)
            .is_some_and(|light| light >= min_light)
    {
        return;
    }
    let chance = match crop.kind {
        RICE => 3,
        TOMATO | HANGING => 6,
        _ => growth_denominator(world, pos, crop.kind, ids),
    };
    if rand::rng().random_range(0..chance) == 0 {
        grow(world, pos, state, crop, 1, ids);
    }
    if matches!(crop.kind, TOMATO | HANGING) {
        ropes::climb(world, pos, crop.kind, ids);
    }
}

// RiceBlock.performBonemeal uses Level.isEmptyBlock for the loaded upper cell.
// Only the three vanilla air states satisfy that rule, not transparent blocks.
fn panicle_growth_space(state: u32, air: &[Option<u32>; 3]) -> bool {
    state != moddedmc_api::abi::UNLOADED_STATE && air.contains(&Some(state))
}

fn compare_single_growth(expected: u32, next: u32, compare: impl FnOnce(u32, u32) -> bool) -> bool {
    let unloaded = moddedmc_api::abi::UNLOADED_STATE;
    expected != unloaded && next != unloaded && expected != next && compare(expected, next)
}

fn grow_cell(world: World<'_>, pos: Pos, expected: u32, next: u32) -> bool {
    compare_single_growth(expected, next, |expected, next| {
        world.compare_transition(update(pos, next), expected, None)
    })
}

fn grow(world: World<'_>, pos: Pos, expected: u32, crop: Crop, amount: u8, ids: &States) -> bool {
    let age = crop.age + amount;
    if crop.kind == TOMATO && crop.alternate {
        return grow_cell(
            world,
            pos,
            expected,
            ids.by_age[HANGING][usize::from(crop.age)],
        );
    }
    if crop.kind == BUDDING && age > 3 {
        return grow_cell(
            world,
            pos,
            expected,
            ids.by_age[TOMATO][usize::from((age - 4).min(3))],
        );
    }
    if crop.kind == RICE && age > 3 {
        let upper = offset(pos, 0, 1, 0);
        match at(world, upper) {
            Some(state)
                if panicle_growth_space(state, &ids.panicle_air)
                    && world
                        .raw_brightness(upper, 0)
                        .is_some_and(|light| light >= 8) =>
            {
                return world.write(&[
                    update(pos, ids.rice_supporting[3]),
                    update(upper, ids.by_age[PANICLES][usize::from((age - 4).min(3))]),
                ]) == 2;
            }
            Some(state)
                if ids
                    .crops
                    .get(&state)
                    .is_some_and(|top| top.kind == PANICLES && top.age < 3) =>
            {
                if let Some(&top) = ids.crops.get(&state) {
                    return grow(
                        world,
                        upper,
                        state,
                        top,
                        rand::rng().random_range(2..=5) / 3,
                        ids,
                    );
                }
            }
            _ => {}
        }
        return false;
    }
    let max = MAX_AGE[crop.kind];
    if crop.age >= max {
        return false;
    }
    amount == 0
        || grow_cell(
            world,
            pos,
            expected,
            ids.by_age[crop.kind][usize::from(age.min(max))],
        )
}

pub(super) fn boost(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(ids) = states() else { return false };
    let Some(&crop) = ids.crops.get(&state) else {
        return false;
    };
    if matches!(crop.kind, TOMATO | HANGING) {
        return ropes::feed(world, pos, state, crop, ids);
    }
    if crop.kind == RICE
        && at(world, offset(pos, 0, 1, 0))
            .and_then(|state| ids.crops.get(&state))
            .is_some_and(|top| top.kind == PANICLES && top.age == MAX_AGE[PANICLES])
    {
        return false;
    }
    let amount = match crop.kind {
        RICE | BUDDING => rand::rng().random_range(1..=4),
        PANICLES => rand::rng().random_range(2..=5) / 3,
        _ => rand::rng().random_range(2..=5),
    };
    grow(world, pos, state, crop, amount, ids) || crop.kind == RICE
}

fn harvest(args: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = crate::feasts::use_block(args) {
        return result;
    }
    if let Some(result) = crate::pies::use_block(args) {
        return result;
    }
    if let Some(result) = crate::rope_fence::use_block(args) {
        return result;
    }
    if let Some(result) = crate::cabinet::use_block(args) {
        return result;
    }
    if let Some(result) = crate::soil::use_colony(args) {
        return result;
    }
    if let Some(result) = crate::pot::use_block(args) {
        return result;
    }
    if let Some(result) = crate::stove::use_block(args) {
        return result;
    }
    if let Some(result) = crate::skillet::use_block(args) {
        return result;
    }
    if let Some(result) = crate::board::use_block(args) {
        return result;
    }
    let (Some(ids), Some(stacks)) = (states(), STACKS.get()) else {
        return BlockUseResult::Pass;
    };
    if ids.rope.contains(&Some(args.state)) {
        return ropes::extend(args, ids);
    }
    let Some(&crop) = ids.crops.get(&args.state) else {
        return BlockUseResult::Pass;
    };
    if !matches!(crop.kind, TOMATO | HANGING) || crop.age != 3 {
        return BlockUseResult::Pass;
    }
    if args.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    let unripe = if crop.kind == TOMATO && crop.alternate {
        ids.unripe_ropelogged_tomato
    } else {
        Some(ids.by_age[crop.kind][0])
    };
    if !unripe.is_some_and(|state| args.world.compare_state(args.position, args.state, state)) {
        return BlockUseResult::Consume;
    }
    let mut rng = rand::rng();
    let count = rng.random_range(1..=2);
    let position = [
        f64::from(args.position.x) + 0.5,
        f64::from(args.position.y) + 0.5,
        f64::from(args.position.z) + 0.5,
    ];
    let drop = |item: &str, count: i32| {
        let data = fastnbt::to_bytes(&serde_json::json!({ "id": item, "count": count })).ok()?;
        stacks.spawn(args.world, position, [0., 0.1, 0.], &data)
    };
    drop("farmersdelight:tomato", count);
    if crop.kind == HANGING {
        crate::advancements::fire(args.player, crate::advancements::HANGING_TOMATO);
    }
    if rng.random_bool(0.05) {
        drop("farmersdelight:rotten_tomato", 1);
    }
    if let Some(effects) = EFFECTS.get() {
        // The release's pick_tomatoes sound delegates to this vanilla event.
        effects.play_sound(
            args.world,
            position,
            "minecraft:block.sweet_berry_bush.pick_berries",
            effects::SOUND_BLOCKS,
            1.0,
            0.8 + rng.random::<f32>() * 0.4,
        );
    }
    BlockUseResult::Success
}

fn rice_supporting_plan(
    observed: u32,
    crop: Crop,
    supporting: bool,
    ordinary: &[u32; 8],
    bearing: &[u32; 4],
) -> Option<(u32, u32)> {
    let unloaded = moddedmc_api::abi::UNLOADED_STATE;
    if observed == unloaded || crop.kind != RICE || supporting == crop.alternate {
        return None;
    }
    let age = usize::from(crop.age);
    let next = if supporting {
        *bearing.get(age)?
    } else {
        *ordinary.get(age)?
    };
    (next != unloaded && next != observed).then_some((observed, next))
}

// External saved-data edits are an opt-in event for the whole mod. Keep their
// scope local to baskets; all existing tick consumers receive only the normal
// events, in their original order. The normal path borrows the original slice.
fn route_content_events(
    events: &[ContentEvent],
    mut note_external: impl FnMut(&ContentEvent),
    ordinary: impl FnOnce(&[ContentEvent]),
) {
    if !events
        .iter()
        .any(|event| event.reason == moddedmc_api::abi::EXTERNAL_NBT_CHANGED)
    {
        return ordinary(events);
    }
    let mut normal = Vec::new();
    for event in events {
        if event.reason == moddedmc_api::abi::EXTERNAL_NBT_CHANGED {
            note_external(event);
        } else {
            normal.push(*event);
        }
    }
    ordinary(&normal);
}

fn check_support_with_external_nbt(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    route_content_events(
        events,
        |event| crate::cabinet::basket::note_external_change(world, event),
        |normal| check_support(world, tick, normal),
    );
}

#[cfg(test)]
mod external_event_tests {
    use super::{ContentEvent, Pos, route_content_events};
    use moddedmc_api::abi::{EXTERNAL_NBT_CHANGED, LOADED, NEIGHBOR_CHANGED, STATE_CHANGED};
    use std::cell::{Cell, RefCell};

    fn event(index: u32, reason: u8) -> ContentEvent {
        ContentEvent {
            position: Pos {
                x: index as i32,
                y: 12,
                z: -3,
            },
            previous: if reason == EXTERNAL_NBT_CHANGED {
                index
            } else {
                index + 10
            },
            state: index,
            reason,
        }
    }

    fn receipt(event: &ContentEvent) -> (Pos, u32, u32, u8) {
        (event.position, event.previous, event.state, event.reason)
    }

    #[test]
    fn ordinary_events_borrow_original_slice_and_dispatch_once() {
        let normal = [event(1, LOADED), event(2, NEIGHBOR_CHANGED)];
        for input in [&normal[..], &[]] {
            let dispatched = Cell::new(0);
            route_content_events(
                input,
                |_| panic!("ordinary events must not invalidate"),
                |forwarded| {
                    assert!(std::ptr::eq(input, forwarded));
                    dispatched.set(dispatched.get() + 1);
                },
            );
            assert_eq!(dispatched.get(), 1);
        }
    }

    #[test]
    fn external_events_invalidate_before_forwarding_only_ordered_normal_events() {
        let normal = [event(1, LOADED), event(2, STATE_CHANGED)];
        let external = [
            event(3, EXTERNAL_NBT_CHANGED),
            event(4, EXTERNAL_NBT_CHANGED),
        ];
        let mixed = [external[0], normal[0], external[1], normal[1]];
        for (input, expected) in [(&mixed[..], &normal[..]), (&external[..], &[])] {
            let invalidated = RefCell::new(Vec::new());
            let dispatched = Cell::new(0);
            route_content_events(
                input,
                |event| invalidated.borrow_mut().push(receipt(event)),
                |forwarded| {
                    assert_eq!(
                        invalidated.borrow().as_slice(),
                        external.map(|event| receipt(&event)).as_slice()
                    );
                    assert_eq!(
                        forwarded.iter().map(receipt).collect::<Vec<_>>(),
                        expected.iter().map(receipt).collect::<Vec<_>>()
                    );
                    dispatched.set(dispatched.get() + 1);
                },
            );
            assert_eq!(dispatched.get(), 1);
        }
    }
}

fn check_support(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    crate::cabinet::tick(world, tick, events);
    crate::cabinet::basket::tick(world, events);
    crate::pot::tick(world, events);
    crate::skillet::tick(world, events);
    crate::stove::tick(world, events);
    if events.is_empty() {
        return;
    }
    crate::canvas_signs::tick(world, events);
    crate::rope_fence::tick(world, events);
    crate::soil::tick(world, events);
    crate::pies::tick(world, events);
    crate::decor::update_signal_smoke(world, events);
    crate::wild::tick(world, events);
    crate::board::tick(world, events);
    crate::safety_net::tick(world, events);
    let Some(ids) = states() else { return };
    for event in events {
        if event.reason == moddedmc_api::abi::STATE_CHANGED {
            ropes::restore_after_break(world, event, ids);
        }
        if event.reason != moddedmc_api::abi::NEIGHBOR_CHANGED {
            continue;
        }
        if ropes::waterlogged(event.state, ids)
            && at(world, event.position) == Some(event.state)
            && let Some(fluids) = FLUIDS.get()
        {
            fluids.schedule_default_tick(world, event.position, "minecraft:water");
            continue;
        }
        let Some(previous) = ids.crops.get(&event.state) else {
            continue;
        };
        let Some((observed, crop)) = at(world, event.position)
            .and_then(|state| ids.crops.get(&state).map(|&crop| (state, crop)))
        else {
            continue;
        };
        if previous.kind != crop.kind {
            continue;
        }
        let has_light = crop.kind == RICE
            || world
                .raw_brightness(event.position, 0)
                .is_some_and(|light| light >= 8);
        if !has_light || !supports(world, event.position, crop.kind, ids) {
            world.destroy(event.position, true);
        } else if crop.kind == RICE {
            let upper = offset(event.position, 0, 1, 0);
            let supporting = at(world, upper)
                .and_then(|state| ids.crops.get(&state))
                .is_some_and(|top| top.kind == PANICLES);
            if let Some((expected, next)) = rice_supporting_plan(
                observed,
                crop,
                supporting,
                &ids.by_age[RICE],
                &ids.rice_supporting,
            ) {
                world.compare_transition(update(event.position, next), expected, None);
            }
            if let Some(fluids) = FLUIDS.get() {
                fluids.schedule_default_tick(world, event.position, "minecraft:water");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Crop, RICE, compare_single_growth, panicle_growth_space, rice_supporting_plan};

    #[test]
    fn rice_supporting_plan_carries_observed_lower_state_and_age() {
        let unloaded = moddedmc_api::abi::UNLOADED_STATE;
        let ordinary = [10, 11, 12, 13, unloaded, unloaded, unloaded, unloaded];
        let bearing = [20, 21, 22, 23];
        for age in 0..=3 {
            let crop = Crop {
                kind: RICE,
                age,
                alternate: false,
            };
            let index = usize::from(age);
            assert_eq!(
                rice_supporting_plan(31, crop, true, &ordinary, &bearing),
                Some((31, bearing[index]))
            );
            let crop = Crop {
                alternate: true,
                ..crop
            };
            assert_eq!(
                rice_supporting_plan(41, crop, false, &ordinary, &bearing),
                Some((41, ordinary[index]))
            );
            assert_eq!(
                rice_supporting_plan(41, crop, true, &ordinary, &bearing),
                None
            );
        }
    }

    #[test]
    fn rice_supporting_plan_refuses_missing_or_identical_state_ids() {
        let unloaded = moddedmc_api::abi::UNLOADED_STATE;
        let crop = Crop {
            kind: RICE,
            age: 2,
            alternate: false,
        };
        let ordinary = [10, 11, 12, 13, unloaded, unloaded, unloaded, unloaded];
        let bearing = [20, 21, 22, 23];
        assert!(rice_supporting_plan(unloaded, crop, true, &ordinary, &bearing).is_none());
        assert!(rice_supporting_plan(22, crop, true, &ordinary, &bearing).is_none());
        let missing = [20, 21, unloaded, 23];
        assert!(rice_supporting_plan(12, crop, true, &ordinary, &missing).is_none());
        assert!(rice_supporting_plan(12, crop, false, &ordinary, &bearing).is_none());
        let supporting = Crop {
            alternate: true,
            ..crop
        };
        let missing_ordinary = [10, 11, unloaded, 13, unloaded, unloaded, unloaded, unloaded];
        assert!(rice_supporting_plan(22, supporting, false, &missing_ordinary, &bearing).is_none());
        let other = Crop {
            kind: super::TOMATO,
            ..crop
        };
        assert!(rice_supporting_plan(12, other, true, &ordinary, &bearing).is_none());
    }

    #[test]
    fn single_growth_carries_expected_and_next_and_respects_refusal() {
        for accepted in [false, true] {
            let calls = std::cell::Cell::new(0);
            assert_eq!(
                compare_single_growth(17, 29, |expected, next| {
                    assert_eq!((expected, next), (17, 29));
                    calls.set(calls.get() + 1);
                    accepted
                }),
                accepted
            );
            assert_eq!(calls.get(), 1);
        }
    }

    #[test]
    fn single_growth_refuses_unresolved_or_identical_state_ids() {
        let unloaded = moddedmc_api::abi::UNLOADED_STATE;
        for (expected, next) in [(unloaded, 29), (17, unloaded), (17, 17)] {
            assert!(!compare_single_growth(expected, next, |_, _| {
                panic!("invalid states must not reach compare-and-replace")
            }));
        }
    }

    #[test]
    fn panicle_growth_accepts_only_resolved_loaded_air_states() {
        let states = [Some(0), Some(7), Some(9)];
        for air in [0, 7, 9] {
            assert!(panicle_growth_space(air, &states));
        }
        assert!(!panicle_growth_space(8, &states));
        assert!(!panicle_growth_space(9, &[Some(0), Some(7), None]));
        assert!(!panicle_growth_space(
            moddedmc_api::abi::UNLOADED_STATE,
            &[Some(moddedmc_api::abi::UNLOADED_STATE), None, None]
        ));
    }
}
