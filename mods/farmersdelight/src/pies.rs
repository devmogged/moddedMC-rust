use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{NEIGHBOR_CHANGED, ShapeBox},
    content::{Block, Content, ContentEvent, Placement, State, World, WorldExtension},
    effects::{self, Effects, ParticleOption},
    entities::{self, EntitiesExtension},
    fluid_world::{self, FluidWorld},
    interaction::{self, BlockUseResult, PlayerFood, UseBlock, UseOnBlock, UseResult},
    items::Item,
    mobs::{self, Mobs},
    stacks::{self, ItemInspection, ItemStacks},
    tags::{self, Tags},
};

use crate::{
    crops::{offset, update},
    pot::Stack,
};

pub(super) const IDS: [&str; 4] = [
    "farmersdelight:apple_pie",
    "farmersdelight:sweet_berry_cheesecake",
    "farmersdelight:chocolate_pie",
    "farmersdelight:pumpkin_pie",
];
const PUMPKIN: usize = IDS.len() - 1;
const VANILLA_PUMPKIN_PIE: &str = "minecraft:pumpkin_pie";
const DEBUG_PUMPKIN_PIE: &str = "farmersdelight:debug_pumpkin_pie";
const NAMES: [&str; IDS.len()] = [
    "Apple Pie",
    "Sweet Berry Cheesecake",
    "Chocolate Pie",
    "Pumpkin Pie",
];
const SLICES: [&str; IDS.len()] = [
    "farmersdelight:apple_pie_slice",
    "farmersdelight:sweet_berry_cheesecake_slice",
    "farmersdelight:chocolate_pie_slice",
    "farmersdelight:pumpkin_pie_slice",
];
pub(super) const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const STEPS: [[f64; 2]; 4] = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
const KNIVES: &str = "farmersdelight:tools/knives";
const BITES: usize = 4;
const SHAPES: [&[ShapeBox]; BITES] = [
    &[ShapeBox {
        min: [2, 0, 2],
        max: [14, 4, 14],
    }],
    &[
        ShapeBox {
            min: [2, 0, 8],
            max: [8, 4, 14],
        },
        ShapeBox {
            min: [2, 0, 2],
            max: [14, 4, 8],
        },
    ],
    &[ShapeBox {
        min: [2, 0, 2],
        max: [14, 4, 8],
    }],
    &[ShapeBox {
        min: [8, 0, 2],
        max: [14, 4, 8],
    }],
];

struct Host {
    effects: Effects,
    stacks: ItemStacks,
    inspect: ItemInspection,
    food: PlayerFood,
    mobs: Mobs,
    tags: Tags,
    fluids: FluidWorld,
}
static HOST: OnceLock<Host> = OnceLock::new();
type Variants = [[[Option<u32>; BITES]; 4]; IDS.len()];
struct States {
    variants: Variants,
    by_state: HashMap<u32, (usize, usize, usize)>,
    air: u32,
}
static STATES: OnceLock<States> = OnceLock::new();

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_block_itemless()?;
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::FaceSturdy)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::MayBuild)?;
    entities.require_extension(EntitiesExtension::CollisionBox)?;
    let effects = effects::require()?;
    effects.require_particle_options()?;
    effects.require_effect_flags()?;
    let _ = HOST.set(Host {
        effects,
        stacks: stacks::require()?,
        inspect: stacks::require_inspection()?,
        food: interaction::require_player_food()?,
        mobs: mobs::require()?,
        tags: tags::require()?,
        fluids: fluid_world::require()?,
    });
    Ok(())
}

fn properties(facing: &str, bites: usize) -> String {
    format!("bites={bites},facing={facing}")
}

fn states() -> Option<&'static States> {
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = crate::CONTENT.get()?;
    let air = content.state("minecraft:air")?;
    Some(STATES.get_or_init(|| {
        let variants = IDS.map(|id| {
            FACINGS.map(|facing| {
                std::array::from_fn(|bites| {
                    content.state(&format!("{id}[{}]", properties(facing, bites)))
                })
            })
        });
        let mut by_state = HashMap::new();
        for (pie, facings) in variants.iter().enumerate() {
            for (facing, bites) in facings.iter().enumerate() {
                for (bites, state) in bites.iter().enumerate() {
                    if let Some(state) = state {
                        by_state.insert(*state, (pie, facing, bites));
                    }
                }
            }
        }
        States {
            variants,
            by_state,
            air,
        }
    }))
}

fn variant(state: u32) -> Option<(usize, usize, usize)> {
    states()?.by_state.get(&state).copied()
}

pub(super) fn rotate(mut shape: ShapeBox, facing: usize) -> ShapeBox {
    for _ in 0..facing {
        let [left, bottom, front] = shape.min;
        let [right, top, back] = shape.max;
        shape = ShapeBox {
            min: [16 - back, bottom, left],
            max: [16 - front, top, right],
        };
    }
    shape
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (kind, (id, name)) in IDS.into_iter().zip(NAMES).enumerate() {
        let path = id.trim_start_matches("farmersdelight:");
        let item_model = if kind == PUMPKIN {
            "minecraft:item/pumpkin_pie".into()
        } else {
            format!("farmersdelight:item/{path}")
        };
        let models: [String; BITES] = std::array::from_fn(|bites| {
            if bites == 0 {
                format!("farmersdelight:block/{path}")
            } else {
                format!("farmersdelight:block/{path}_slice{bites}")
            }
        });
        let definitions: Vec<_> = FACINGS
            .iter()
            .enumerate()
            .flat_map(|(facing, name)| {
                models.iter().enumerate().map(move |(bites, model)| {
                    (
                        properties(name, bites),
                        model,
                        SHAPES[bites]
                            .iter()
                            .copied()
                            .map(|shape| rotate(shape, facing))
                            .collect::<Vec<_>>(),
                        facing as i16 * 90,
                    )
                })
            })
            .collect();
        let states: Vec<_> = definitions
            .iter()
            .map(|(properties, model, shape, y)| State {
                properties,
                physical: "minecraft:cake[bites=0]",
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape,
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            Some(crate::place_block),
        )?;
        if kind == PUMPKIN {
            content.set_block_itemless(reg, id, Some(VANILLA_PUMPKIN_PIE))?;
        }
    }
    crate::ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: DEBUG_PUMPKIN_PIE,
                display_name: "Pumpkin Pie",
                carrier: VANILLA_PUMPKIN_PIE,
                model: "farmersdelight:item/debug_pumpkin_pie",
            },
        )
}

pub(super) fn direction(yaw: f32) -> usize {
    ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let (pie, _, _) = variant(context.state)?;
    let direction = (direction(context.yaw) + 2) % 4;
    states()?.variants[pie][direction][0]
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    variant(state)?;
    Some(world.face_sturdy(offset(pos, 0, -1, 0), 1))
}

pub(super) fn arm_portion(state: u32, offered: Option<&str>) -> Option<super::cookware::Portion> {
    let (pie, facing, bites) = variant(state)?;
    let next = match offered {
        Some(item) if bites == BITES - 1 && pie != PUMPKIN && item == IDS[pie] => 0,
        None if bites < BITES - 1 => bites + 1,
        _ => return None,
    };
    Some(super::cookware::Portion {
        state: states()?.variants[pie][facing][next]?,
        item: SLICES[pie],
        sound: "farmersdelight:block.food.slice",
    })
}

pub(super) fn comparator(state: u32) -> Option<u8> {
    let (_, _, bites) = variant(state)?;
    Some((BITES - bites) as u8)
}

pub(super) fn place_pumpkin_pie(args: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if !matches!(
        args.item,
        "pumpkin_pie" | VANILLA_PUMPKIN_PIE | DEBUG_PUMPKIN_PIE
    ) {
        return None;
    }
    if args.item != DEBUG_PUMPKIN_PIE
        && crate::config::get()
            .overrides
            .enable_pumpkin_pie_sneak_to_place
        && !args.sneaking
    {
        return Some(UseResult::Pass);
    }
    let host = HOST.get()?;
    let player = args.player?;
    if !player.may_build() {
        return Some(UseResult::Pass);
    }
    let world = args.world;
    let face_offsets = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ];
    let [dx, dy, dz] = *face_offsets.get(usize::from(args.face))?;
    let mut pos = args.position;
    let mut cell = host.fluids.inspect(world, pos)?;
    if !cell.replaceable {
        pos = offset(pos, dx, dy, dz);
        cell = host.fluids.inspect(world, pos)?;
    }
    let facing = (direction(player.view()?.yaw) + 2) % 4;
    let next = states()?.variants[PUMPKIN][facing][0]?;
    let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
    let base = [x, y, z];
    let shape = SHAPES[0][0];
    let absolute =
        |bounds: [i16; 3]| std::array::from_fn(|axis| base[axis] + f64::from(bounds[axis]) / 16.0);
    let center = [x + 0.5, y + 0.5, z + 0.5];
    if !cell.replaceable
        || can_survive(world, pos, next) != Some(true)
        || player.collision_box_clear(center, absolute(shape.min), absolute(shape.max))
            != Some(true)
    {
        return Some(UseResult::Pass);
    }
    if !world.compare_transition(
        update(pos, next),
        cell.state,
        Some(("minecraft:block_place", center, Some(player.id()))),
    ) {
        return Some(UseResult::Fail);
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    host.effects.play_sound(
        world,
        center,
        "minecraft:block.wool.place",
        effects::SOUND_BLOCKS,
        1.0,
        0.8,
    );
    Some(UseResult::Success)
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(states) = states() else {
        return;
    };
    for event in events {
        if event.reason == NEIGHBOR_CHANGED
            && can_survive(world, event.position, event.state) == Some(false)
        {
            world.compare_transition(update(event.position, states.air), event.state, None);
        }
    }
}

pub(super) fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let (pie, facing, bites) = variant(args.state)?;
    let host = HOST.get()?;
    let player = args.player?;
    let states = states()?;
    let next = if bites + 1 < BITES {
        states.variants[pie][facing][bites + 1]?
    } else {
        states.air
    };
    let knife = if args.with_item {
        let knife = args.stack.read().and_then(|bytes| Stack::read(&bytes));
        match knife.filter(|knife| host.tags.contains("item", KNIVES, &knife.id)) {
            Some(knife) => Some(knife),
            None => return Some(BlockUseResult::TryEmptyHand),
        }
    } else {
        let food = host.inspect.hunger(player)?;
        if food.food >= 20 && !args.creative && !crate::nourishment::active(player) {
            return Some(BlockUseResult::Pass);
        }
        None
    };
    let serving = Stack::plain(SLICES[pie]).bytes()?;
    if !args
        .world
        .compare_transition(update(args.position, next), args.state, None)
    {
        return Some(BlockUseResult::Fail);
    }
    let [x, y, z] = [args.position.x, args.position.y, args.position.z].map(f64::from);
    let position = [x + 0.5, y + 0.3, z + 0.5];
    let sound = if let Some(knife) = knife {
        let [dx, dz] = STEPS[direction(player.view().map_or(0.0, |view| view.yaw))];
        host.stacks
            .spawn(args.world, position, [dx * 0.15, 0.05, dz * 0.15], &serving);
        host.mobs.award_stat(player, "minecraft:used", &knife.id, 1);
        "farmersdelight:block.food.slice"
    } else {
        let profile = crate::food_values::profile("PIE_SLICE")?;
        let nutrition = u8::try_from(profile.nutrition?).ok()?;
        if !host
            .food
            .eat(player, nutrition, profile.saturation_modifier?, false, None)
        {
            args.world
                .compare_transition(update(args.position, args.state), next, None);
            return Some(BlockUseResult::Pass);
        }
        let speed = profile.effects.first()?;
        host.effects.add_effect_with_flags(
            player,
            "minecraft:speed",
            speed.duration_ticks as i32,
            0,
            false,
            false,
            false,
        );
        "minecraft:entity.generic.eat"
    };
    args.world.update_comparator_output(args.position);
    host.effects.play_sound(
        args.world,
        position,
        sound,
        effects::SOUND_PLAYERS,
        0.8,
        0.8,
    );
    host.effects.particles_with_options(
        args.world,
        "minecraft:block",
        position,
        [0.1; 3],
        0.001,
        3,
        ParticleOption::Block(args.state),
        None,
    );
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod loot_tests {
    use super::{BITES, IDS, SLICES};
    use serde_json::{Value, json};

    macro_rules! pie_table {
        ($name:literal) => {
            include_str!(concat!(
                "../resources/data/farmersdelight/loot_table/blocks/",
                $name,
                ".json"
            ))
        };
    }

    #[test]
    fn all_four_pies_drop_only_remaining_slices_with_a_knife() {
        let tables = [
            pie_table!("apple_pie"),
            pie_table!("sweet_berry_cheesecake"),
            pie_table!("chocolate_pie"),
            pie_table!("pumpkin_pie"),
        ];
        for ((id, slice), raw) in IDS.into_iter().zip(SLICES).zip(tables) {
            let (namespace, path) = id.split_once(':').expect("namespaced pie id");
            let expected_pools: Vec<_> = (0..BITES)
                .map(|bites| {
                    json!({
                        "rolls": 1,
                        "conditions": [
                            {
                                "condition": "minecraft:match_tool",
                                "predicate": {"items": "#farmersdelight:tools/knives"}
                            },
                            {
                                "condition": "minecraft:block_state_property",
                                "block": id,
                                "properties": {"bites": bites.to_string()}
                            }
                        ],
                        "entries": [{
                            "type": "minecraft:item",
                            "name": slice,
                            "functions": [{
                                "function": "minecraft:set_count",
                                "count": BITES - bites
                            }]
                        }]
                    })
                })
                .collect();
            let actual: Value = serde_json::from_str(raw).expect("valid owned pie loot table");
            assert_eq!(
                actual,
                json!({
                    "type": "minecraft:block",
                    "random_sequence": format!("{namespace}:blocks/{path}"),
                    "pools": expected_pools
                }),
                "{id} must contain exactly the four knife-gated slice pools"
            );
        }
    }
}
