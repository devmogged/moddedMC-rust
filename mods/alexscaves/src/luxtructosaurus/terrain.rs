//! The released breath and body affect different loaded Primordial terrain.

use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, BlockUpdate, Content, UPDATE_ALL, World, WorldExtension, state_properties},
    effects::{self, ParticleOption, SOUND_BLOCKS},
    entities::Entity,
    mobs, tags,
};

use crate::{discovery, release_settings};

static FIRE: OnceLock<u32> = OnceLock::new();
static CONTACT_STATES: OnceLock<(u32, u32)> = OnceLock::new();
static BLOCK_DROP: OnceLock<f64> = OnceLock::new();
const BODY_BREAKS: &str = "alexscaves:luxtructosaurus_breaks";
const REACH: f32 = 13.0;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::DimensionMinimumY,
        WorldExtension::BlockSolid,
        WorldExtension::CollisionShape,
        WorldExtension::DescribeState,
        WorldExtension::CompareTransition,
        WorldExtension::Destroy,
        WorldExtension::EntityBlockBreak,
        WorldExtension::ReplaceForEntity,
        WorldExtension::FluidId,
        WorldExtension::RandomDistributions,
    ] {
        content.require_extension(extension)?;
    }
    state_properties::require()?;
    effects::require()?.require_particle_options()?;
    BLOCK_DROP.get_or_init(|| {
        discovery::startup_setting(release_settings::LUXTRUCTOSAURUS_BLOCK_DROP_CHANCE)
    });
    if let (Some(air), Some(stone)) = (
        content.state("minecraft:air"),
        content.state("minecraft:stone"),
    ) {
        let _ = CONTACT_STATES.set((air, stone));
    }
    if let Some(fire) = content.state("minecraft:fire") {
        let _ = FIRE.set(fire);
    }
    Ok(())
}

pub(super) fn body_contact(world: World<'_>, boss: Entity<'_>) {
    let (Some((air, stone)), Some(body), Ok(mobs), Ok(tags), Ok(content)) = (
        CONTACT_STATES.get().copied(),
        boss.body(),
        mobs::require(),
        tags::require(),
        content::require(),
    ) else {
        return;
    };
    let grief = mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true);
    // 2.0.2 additionally runs this sweep on actual horizontal obstruction or
    // contact with water. It still uses the engine's native protected break.
    if !grief
        && boss.horizontal_collision() != Some(true)
        && !boss.water_contact().is_some_and(|wet| wet.0)
    {
        return;
    }
    let drop_chance = BLOCK_DROP
        .get()
        .copied()
        .unwrap_or(release_settings::LUXTRUCTOSAURUS_BLOCK_DROP_CHANCE.default);
    let min = body.min.map(|coordinate| (coordinate - 1.2).floor() as i32);
    let max: [i32; 3] = std::array::from_fn(|axis| {
        (body.max[axis] + if axis == 1 { 2.2 } else { 1.2 }).ceil() as i32
    });
    // Cache state classification only within this sweep; the next tick can
    // see new datapack tags. Most populated columns share a few native states.
    let mut classification = HashMap::new();
    // Native BlockPos.betweenClosed advances X, then Y, then Z.
    for z in min[2]..=max[2] {
        for y in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                let pos = Pos { x, y, z };
                let Some(state) = world
                    .block_state(pos)
                    .filter(|&state| state != air && state != stone)
                else {
                    continue;
                };
                let (plant, wet) = *classification.entry(state).or_insert_with(|| {
                    let plant = content.describe_state(state).is_some_and(|selector| {
                        let block = selector.split('[').next().unwrap_or(&selector);
                        tags.contains("block", BODY_BREAKS, block)
                    });
                    let wet = world
                        .fluid_id(pos)
                        .is_some_and(|fluid| tags.contains("fluid", "minecraft:water", &fluid));
                    (plant, wet)
                });
                let mut expected = state;
                if plant {
                    if world.block_entity(pos).is_some() {
                        continue;
                    }
                    let Some(roll) = boss.combat_random_float() else {
                        continue;
                    };
                    let drop = f64::from(roll) < drop_chance;
                    let cleared = if grief {
                        world.break_block_as_entity(boss, pos, state, drop) == Some(true)
                    } else {
                        world.block_state(pos) == Some(state) && world.destroy(pos, drop)
                    };
                    if !cleared || !wet {
                        continue;
                    }
                    let Some(after) = world.block_state(pos) else {
                        continue;
                    };
                    if after == state {
                        continue;
                    }
                    expected = after;
                }
                if wet && world.replace_for_entity(boss, pos, expected, stone, false) {
                    extinguish(world, pos);
                }
            }
        }
    }
}

fn extinguish(world: World<'_>, pos: Pos) {
    if let Ok(api) = effects::require() {
        let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let pitch =
            2.6 + (world.random_float().unwrap_or(0.5) - world.random_float().unwrap_or(0.5)) * 0.8;
        api.play_sound(
            world,
            center,
            "minecraft:block.fire.extinguish",
            SOUND_BLOCKS,
            0.5,
            pitch,
        );
        api.particles_with_options(
            world,
            "minecraft:large_smoke",
            center,
            [0.5; 3],
            0.0,
            8,
            ParticleOption::None,
            None,
        );
    }
}

pub(super) fn breath(world: World<'_>, boss: Entity<'_>, point: [f64; 3], distance: f32) {
    // LuxtructosaurusEntity.burnWithBreath draws this even on the zero-distance
    // sphere. A successful draw jitters both axes before looking for footing.
    let chance = 0.5 * (1.0 - (REACH - distance) / REACH);
    if !boss.combat_random_float().is_some_and(|roll| roll < chance) {
        return;
    }
    let (Some(x), Some(z), Some(&fire)) = (
        boss.combat_random_float(),
        boss.combat_random_float(),
        FIRE.get(),
    ) else {
        return;
    };
    let column = Pos {
        x: (point[0] + f64::from((x - 0.5) * 2.0 * distance)).floor() as i32,
        y: point[1].floor() as i32,
        z: (point[2] + f64::from((z - 0.5) * 2.0 * distance)).floor() as i32,
    };
    if let Some((pos, expected)) = ignition_cell(world, column) {
        world.compare_transition(
            BlockUpdate {
                position: pos,
                state: fire,
                flags: UPDATE_ALL,
            },
            expected,
            None,
        );
    }
}

fn ignition_cell(world: World<'_>, mut pos: Pos) -> Option<(Pos, u32)> {
    let (content, properties, tags, minimum_y) = (
        content::require().ok()?,
        state_properties::require().ok()?,
        tags::require().ok()?,
        world.min_y()?,
    );
    loop {
        let state = world.block_state(pos)?;
        if pos.y <= minimum_y {
            break;
        }
        if world.block_solid(pos)? {
            let selector = content.describe_state(state)?;
            let id = selector.split('[').next()?;
            if !tags.contains("block", "minecraft:leaves", id)
                && !tags.contains("block", "minecraft:logs", id)
                && world.collision_shape(pos)?.into_iter().any(|shape| {
                    shape.min.iter().all(|&coord| coord <= 0.0)
                        && shape.max.iter().all(|&coord| coord >= 1.0)
                })
            {
                break;
            }
        }
        pos.y -= 1;
    }
    pos.y += 1;
    let expected = world.block_state(pos)?;
    properties
        .get(expected)?
        .replaceable
        .then_some((pos, expected))
}
