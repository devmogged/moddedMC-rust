//! The player-funded mode of the released Conversion Crucible.
use fastnbt::{Value, nbt};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::SOUND_BLOCKS,
    containers,
    content::{EntitySnapshot, World},
    entities,
    interaction::{BlockUseResult, ItemUse, ItemUseControl, ItemUseStagePhase, UseBlock},
    mobs,
    player_transactions::{self, BlockEntityEdit},
    stacks::{self, GroundItemTick},
    tags,
};

use super::{BIOME, LEVEL, MODE, Nbt, SPLASH, WANT, cue, number, snapshot, watch};
use crate::CONTENT;

pub(crate) const TREAT: &str = crate::release_ground_routes::BIOME_TREAT_DROP_ITEMS[0];
const TIME: &str = "ConversionTime";
const PLAYER_LIMIT: i32 = 10;
const CONVERSION_TICKS: i32 = 100;
const FINAL_REAGENT: i32 = 9;
const START_CUE: &str = "alexscaves:conversion_crucible_activate";
const CONVERT_CUE: &str = "alexscaves:conversion_crucible_convert";
const CONVERT_BIOME: &str = "alexscaves:convert_biome";
const CONVERT_NETHER_BIOME: &str = "alexscaves:convert_nether_biome";

mod terrain;

pub(super) fn register_progress(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs.register_criterion_trigger(reg, CONVERT_BIOME)?;
    mobs.register_criterion_trigger(reg, CONVERT_NETHER_BIOME)
}

fn award_conversion(world: World<'_>, pos: Pos, biome: &str) {
    let (Ok(entities), Ok(mobs), Ok(tags)) = (entities::require(), mobs::require(), tags::require())
    else {
        return;
    };
    // The release selects Player bounding boxes intersecting the exact box
    // between the two integer offsets, not a radius about the bowl center.
    let min = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) - 32.0);
    let max = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 32.0);
    // Only the ordinary Overworld's bed-supporting dimension is selected.
    // The dimension ID is not a general custom dimension-type bed rule.
    let nether = world.dimension_id() == Some("minecraft:overworld")
        && tags.contains("worldgen/biome", "minecraft:is_nether", biome);
    for id in entities.entities_matching(world, min, max, -1, 0) {
        entities.with_entity(world, id, |player| {
            if matches!(mobs.game_mode(player), Some(0..=2)) {
                mobs.fire_criterion_trigger(player, CONVERT_BIOME, "{}");
                if nether {
                    mobs.fire_criterion_trigger(player, CONVERT_NETHER_BIOME, "{}");
                }
            }
        });
    }
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ground = stacks::require_ground_entities()
        .and_then(stacks::GroundEntities::require_item_tick)
        .map_err(missing)?;
    crate::release_ground_routes::biome_treat_drop(ground, registry, f64::INFINITY, treat_near_bowl)
}

pub(super) fn is_active(nbt: &Nbt) -> bool {
    number(nbt, MODE) <= 0
        && ((number(nbt, LEVEL) > 0 && target(nbt).is_some()) || terrain::pending(nbt))
}

fn target(nbt: &Nbt) -> Option<&str> {
    match nbt.get(BIOME)? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

fn item(nbt: &Nbt) -> Option<&str> {
    match nbt.get("id")? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

fn bound_biome(nbt: &Nbt) -> Option<&str> {
    let Value::Compound(components) = nbt.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    match data.get("CaveBiome")? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

fn treat_near_bowl(tick: GroundItemTick<'_>) {
    let Some(stack) = stacks::require()
        .ok()
        .and_then(|stacks| stacks.entity_stack(tick.item))
        .and_then(|bytes| fastnbt::from_bytes::<Nbt>(&bytes).ok())
    else {
        return;
    };
    if bound_biome(&stack).is_none() {
        return;
    }
    let Some(bowl) = CONTENT.get().and_then(|content| content.state(super::ID)) else {
        return;
    };
    let floor = Pos::from_coords(tick.position);
    // Item bodies can intersect a bowl across a block edge. This is only an
    // activation hint; the actual debit rechecks release SUCK and the saved bowl.
    for y in -2..=0 {
        for x in -1..=1 {
            for z in -1..=1 {
                let pos = floor.offset(x, y, z);
                if tick.world.block_state(pos) == Some(bowl) {
                    watch(tick.world, pos);
                }
            }
        }
    }
}

fn stack(name: &str) -> Value {
    nbt!({ "id": name, "count": 1i32 })
}

fn offer(world: World<'_>, pos: Pos, bowl: &Nbt, paid: &Nbt) -> Option<(Nbt, bool)> {
    let mut result = bowl.clone();
    let level = number(bowl, LEVEL);
    if number(bowl, MODE) > 0 || level >= PLAYER_LIMIT {
        return None;
    }
    let started = level <= 0 && target(bowl).is_none();
    let biome = if started {
        if item(paid)? != TREAT {
            return None;
        }
        bound_biome(paid)?
    } else {
        let Value::Compound(wanted) = bowl.get(WANT)? else {
            return None;
        };
        if item(wanted) != item(paid) {
            return None;
        }
        target(bowl)?
    };
    let profile = if started {
        terrain::profile(world, biome)?
    } else {
        terrain::materials(biome)
    };
    let next = if started { 1 } else { level + 1 };
    result.insert(BIOME.into(), Value::String(biome.to_owned()));
    result.insert(LEVEL.into(), Value::Int(next));
    result.insert(SPLASH.into(), Value::Int(if started { 0 } else { 10 }));
    if next == PLAYER_LIMIT {
        result.remove(WANT);
        result.insert(TIME.into(), Value::Int(0));
    } else {
        // Java nextInt(2) never selects the third switch case.
        let want = if next >= FINAL_REAGENT {
            profile.sacrifice
        } else {
            let side = world.random_int(2).unwrap_or(0).clamp(0, 1) as usize;
            profile.materials[side]
        };
        // Never ask for an item the active registry cannot resolve.
        if CONTENT.get().and_then(|content| content.state(super::ID)) != world.block_state(pos) {
            return None;
        }
        result.insert(WANT.into(), stack(want));
    }
    Some((result, started))
}

fn after_offer(world: World<'_>, pos: Pos, updated: &Nbt) {
    watch(world, pos);
    if number(updated, LEVEL) == PLAYER_LIMIT {
        play(world, pos, START_CUE);
    } else {
        cue(world, pos);
    }
}

pub(crate) fn use_block(event: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if event.sneaking || !event.with_item || CONTENT.get()?.state(super::ID) != Some(event.state) {
        return None;
    }
    let (before, bowl) = snapshot(event.world, event.position)?;
    let raw = event.stack.read()?;
    let mut paid: Nbt = fastnbt::from_bytes(&raw).ok()?;
    let (after, started) = offer(event.world, event.position, &bowl, &paid)?;
    let replacement = fastnbt::to_bytes(&after).ok()?;
    let committed = if started || event.creative {
        // Clicking a bound Treat starts the release without shrinking it;
        // tossing that same stack takes the paid ground-item path.
        event
            .world
            .compare_entity(event.position, &before, &replacement)
    } else {
        let count = event.stack.count();
        let remaining = if count > 1 {
            paid.insert("count".into(), Value::Int(i32::try_from(count - 1).ok()?));
            fastnbt::to_bytes(&paid).ok()?
        } else {
            Vec::new()
        };
        player_transactions::require().ok()?.exchange_held(
            event,
            &raw,
            &remaining,
            &[],
            Some(BlockEntityEdit {
                position: event.position,
                expected: &before,
                replacement: &replacement,
            }),
            |_| None,
        )
    };
    if committed {
        after_offer(event.world, event.position, &after);
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Fail)
    }
}

fn consume_ground(world: World<'_>, pos: Pos, before: &EntitySnapshot, bowl: &Nbt) -> bool {
    let (Ok(stacks), Ok(actors), Ok(tx)) = (
        stacks::require(),
        moddedmc_api::entities::require(),
        containers::require_ground_block_entity_insert(),
    ) else {
        return false;
    };
    super::ground_items(world, pos).into_iter().any(|id| {
        actors.with_entity(world, id, |item| {
            let Some((raw, after)) = stacks.entity_stack(item).and_then(|raw| {
                let paid = fastnbt::from_bytes(&raw).ok()?;
                let (after, _) = offer(world, pos, bowl, &paid)?;
                Some((raw, after))
            }) else {
                return false;
            };
            let Ok(replacement) = fastnbt::to_bytes(&after) else {
                return false;
            };
            let committed = tx.compare(
                world,
                item,
                &raw,
                1,
                BlockEntityEdit {
                    position: pos,
                    expected: before,
                    replacement: &replacement,
                },
            );
            if committed {
                after_offer(world, pos, &after);
            }
            committed
        }) == Some(true)
    })
}

pub(super) fn step(world: World<'_>, pos: Pos, before: &EntitySnapshot, mut bowl: Nbt) {
    let level = number(&bowl, LEVEL);
    if level < PLAYER_LIMIT {
        if world.game_time().is_some_and(|now| now.rem_euclid(5) == 0)
            && consume_ground(world, pos, before, &bowl)
        {
            return;
        }
        if terrain::pending(&bowl) {
            terrain::finish_pending(world, &mut bowl);
            if let Ok(replacement) = fastnbt::to_bytes(&bowl) {
                world.compare_entity(pos, before, &replacement);
            }
        }
        if is_active(&bowl) {
            watch(world, pos);
        }
        return;
    }
    let Some(biome) = target(&bowl).map(str::to_owned) else {
        return;
    };
    let time = number(&bowl, TIME);
    let mut finished = false;
    if time == 0 {
        play(world, pos, CONVERT_CUE);
    }
    if time < CONVERSION_TICKS {
        terrain::advance(world, pos, &biome, time, &mut bowl);
        bowl.insert(TIME.into(), Value::Int(time + 1));
    } else if terrain::finish(world, pos, &biome) {
        terrain::finish_pending(world, &mut bowl);
        for key in [BIOME, WANT, "BiomeColor", "DisplayStack", SPLASH] {
            bowl.remove(key);
        }
        bowl.insert(LEVEL.into(), Value::Int(0));
        finished = true;
    }
    if let Ok(replacement) = fastnbt::to_bytes(&bowl)
        && world.compare_entity(pos, before, &replacement)
        && finished
    {
        // Credit only an actual completed conversion and its accepted live
        // bowl transition, never an incomplete or refused terrain operation.
        award_conversion(world, pos, &biome);
    }
    if is_active(&bowl) {
        watch(world, pos);
    }
}

fn play(world: World<'_>, pos: Pos, sound: &str) {
    if let Ok(fx) = moddedmc_api::effects::require() {
        fx.play_sound(world, super::center(pos), sound, SOUND_BLOCKS, 1.0, 1.0);
    }
}

pub(crate) fn use_treat(context: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseControl {
    bind(context).unwrap_or(ItemUseControl::Pass)
}

fn bind(context: &mut ItemUse<'_, ItemUseStagePhase>) -> Option<ItemUseControl> {
    let player = context.player?;
    let raw = context.stack.read()?;
    let saved: Nbt = fastnbt::from_bytes(&raw).ok()?;
    let hunger = stacks::require_inspection().ok()?.hunger(player)?.food;
    match context.phase {
        ItemUseStagePhase::Start => {
            if bound_biome(&saved).is_some() {
                return Some(ItemUseControl::Handled);
            }
            if context.creative || hunger < 20 {
                return Some(ItemUseControl::Start(std::num::NonZeroU32::new(32)?));
            }
            None
        }
        ItemUseStagePhase::Finish if bound_biome(&saved).is_some() => Some(ItemUseControl::Handled),
        ItemUseStagePhase::Finish if context.creative || hunger == 0 => {
            let position = Pos::from_coords(player.view()?.position);
            // Same owned hand/slot and unchanged stack were already checked by
            // the native timed-use dispatcher before calling this finish.
            let Some(biome) = terrain::biome_at(context.world, position) else {
                return Some(ItemUseControl::Handled);
            };
            let replacement = fastnbt::to_bytes(&nbt!({
                "id": TREAT,
                "count": 1i32,
                "components": {
                    "minecraft:custom_data": {"CaveBiome": biome},
                    "!minecraft:consumable": {},
                    "minecraft:food": {"nutrition": 1i32, "saturation": 0.2f32},
                },
            }))
            .ok()?;
            let _ = context.stack.write(&replacement);
            Some(ItemUseControl::Handled)
        }
        // Pass means the original nonzero-hunger meal finishes natively.
        _ => None,
    }
}
