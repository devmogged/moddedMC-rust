use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{BlockUpdate, Content, UPDATE_ALL, World, WorldExtension, placement},
    entities::Entity,
    interaction::{self, BlockUseResult, PlayerFood, UseBlock},
    tags::{self, Tags},
};

use crate::{
    CONTENT,
    galena::{Material, facing_away_from_view, register_block, whole_block},
    neodymium::FACES,
};

pub(crate) const RAW: &str = "alexscaves:dinosaur_chop";
pub(crate) const COOKED: &str = "alexscaves:cooked_dinosaur_chop";
const COOKS_MEAT: &str = "alexscaves:cooks_meat_blocks";
const FULL: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};
const AXES: [&str; 6] = ["y", "y", "z", "z", "x", "x"];
const MODEL_ROTATIONS: [(i16, i16); 6] = [(90, 0), (270, 0), (0, 0), (0, 180), (0, 270), (0, 90)];
static FOOD: OnceLock<PlayerFood> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_comparator_output()?;
    content.require_extension(WorldExtension::CompareTransition)?;
    let _ = FOOD.set(interaction::require_player_food()?);
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

fn properties(facing: &str, bites: u8, wet: bool) -> String {
    format!("bites={bites},facing={facing},waterlogged={wet}")
}

fn shape(face: usize, bites: u8) -> Vec<CollisionBox> {
    if bites == 0 {
        return vec![FULL];
    }
    let axis = [1, 1, 2, 2, 0, 0][face];
    let mut bone = CollisionBox {
        min: [0.375; 3],
        max: [0.625; 3],
    };
    bone.min[axis] = 0.0;
    bone.max[axis] = 1.0;
    let thickness = f64::from(bites) * 0.25;
    let mut chop = FULL;
    match face {
        0 | 2 | 4 => chop.min[axis] = thickness,
        _ => chop.max[axis] = 1.0 - thickness,
    }
    vec![chop, bone]
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name, base_model) in [
        (RAW, "Raw Dinosaur Chop", "dinosaur_chop"),
        (COOKED, "Cooked Dinosaur Chop", "dinosaur_chop_cooked"),
    ] {
        let mut variants = Vec::with_capacity(48);
        let mut geometry = Vec::with_capacity(48);
        for face in [1, 0, 2, 3, 4, 5] {
            for bites in 0..=3 {
                let model = if bites == 0 {
                    base_model.to_owned()
                } else {
                    format!("{base_model}_{bites}")
                };
                for wet in [false, true] {
                    let physical = if wet {
                        "minecraft:amethyst_cluster[facing=up,waterlogged=true]"
                    } else {
                        "minecraft:cake"
                    };
                    let mut variant = whole_block(&model, physical).with_properties(properties(
                        FACES[face].0,
                        bites,
                        wet,
                    ));
                    (variant.x, variant.y) = MODEL_ROTATIONS[face];
                    variants.push(variant);
                    geometry.push((shape(face, bites), bites));
                }
            }
        }
        let (_, path) = id
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?;
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            Material {
                template: "minecraft:cake",
                hardness: 1.0,
                blast_resistance: 1.0,
                map_color: Some("color_red"),
                sound_from: "minecraft:candle",
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, id)?;

        placement.set(registry, id, crate::native_place, crate::can_replace, true)?;
        for (variant, (shape, bites)) in variants.iter().zip(geometry) {
            let selector = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &selector, &shape, &shape, None)?;
            placement.set_water_fill(registry, &selector, bites > 0)?;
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
    content.on_comparator_output(registry, &[RAW, COOKED], comparator)
}

fn describe(state: u32) -> Option<(bool, usize, u8, bool)> {
    let description = CONTENT.get()?.describe_state(state)?;
    let (id, props) = description.strip_suffix(']')?.split_once('[')?;
    let cooked = match id {
        RAW => false,
        COOKED => true,
        _ => return None,
    };
    let mut props = props.split(',');
    let bites = props.next()?.strip_prefix("bites=")?.parse().ok()?;
    let facing = props.next()?.strip_prefix("facing=")?;
    let face = FACES.iter().position(|row| row.0 == facing)?;
    let wet = props.next()?.strip_prefix("waterlogged=")?.parse().ok()?;
    Some((cooked, face, bites, wet))
}

fn comparator(_: World<'_>, _: Pos, state: u32) -> u8 {
    describe(state).map_or(0, |(_, _, bites, _)| (7 - bites) * 2)
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (cooked, ..) = describe(context.hit.default_state)?;
    let id = if cooked { COOKED } else { RAW };
    let face = facing_away_from_view(context.hit.yaw, context.hit.pitch);
    CONTENT
        .get()?
        .state(&format!("{id}[{}]", properties(face, 0, false)))
}

fn armor_bonus(player: Entity<'_>) -> u8 {
    [
        (39, "alexscaves:primordial_helmet"),
        (38, "alexscaves:primordial_tunic"),
        (37, "alexscaves:primordial_pants"),
    ]
    .into_iter()
    .filter(|(slot, id)| player.player_inventory_item(*slot).as_deref() == Some(id))
    .count() as u8
}

pub(crate) fn use_block(args: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (cooked, face, bites, wet) = describe(args.state)?;
    if args.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let player = args.player?;
    let food = FOOD.get()?;
    let content = CONTENT.get()?;
    let id = if cooked { COOKED } else { RAW };
    let next = if bites == 3 {
        content.state(&format!(
            "alexscaves:thin_bone[axis={},offset=1,waterlogged=false]",
            AXES[face]
        ))?
    } else {
        content.state(&format!(
            "{id}[{}]",
            properties(FACES[face].0, bites + 1, wet)
        ))?
    };
    let (nutrition, saturation) = if cooked {
        (7, 0.35)
    } else {
        let bonus = armor_bonus(player);
        (3 + bonus, 0.2 + f32::from(bonus) * 0.125)
    };
    if !food.eat(
        player,
        nutrition,
        saturation,
        false,
        Some("minecraft:eat_cake_slice"),
    ) {
        return Some(BlockUseResult::Pass);
    }
    let pos = args.position;
    let center = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
    args.world
        .emit_game_event("minecraft:eat", center, Some(player.id()));
    args.world.compare_transition(
        BlockUpdate {
            position: pos,
            state: next,
            flags: UPDATE_ALL,
        },
        args.state,
        (bites == 3).then_some(("minecraft:block_destroy", center, Some(player.id()))),
    );
    Some(BlockUseResult::Success)
}

pub(crate) fn random_tick(world: World<'_>, mut pos: Pos, state: u32) {
    if world.random_int(4) != Some(0) {
        return;
    }
    let (Some((false, face, bites, _)), Some(content), Some(tags), Some(min_y)) =
        (describe(state), CONTENT.get(), TAGS.get(), world.min_y())
    else {
        return;
    };
    let chop_pos = pos;
    while pos.y > min_y {
        pos.y -= 1;
        let mut below = [UNLOADED_STATE];
        if !world.read(&[pos], &mut below) {
            return;
        }
        let Some(description) = content.describe_state(below[0]) else {
            return;
        };
        let id = description.split('[').next().unwrap_or_default();
        if matches!(
            id,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            continue;
        }
        let campfire = matches!(id, "minecraft:campfire" | "minecraft:soul_campfire");
        if (!campfire || description.contains("lit=true"))
            && tags.contains("block", COOKS_MEAT, id)
            && let Some(next) = content.state(&format!(
                "{COOKED}[{}]",
                properties(FACES[face].0, bites, false)
            ))
        {
            world.compare_transition(
                BlockUpdate {
                    position: chop_pos,
                    state: next,
                    flags: UPDATE_ALL,
                },
                state,
                None,
            );
        }
        break;
    }
}
