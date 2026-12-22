//! The released breath sweeps over the first eligible terrain in each sampled column.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, BlockUpdate, Content, UPDATE_ALL, World, WorldExtension, state_properties},
    entities::Entity,
    tags,
};

static FIRE: OnceLock<u32> = OnceLock::new();
const REACH: f32 = 13.0;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::DimensionMinimumY,
        WorldExtension::BlockSolid,
        WorldExtension::CollisionShape,
        WorldExtension::DescribeState,
        WorldExtension::CompareTransition,
    ] {
        content.require_extension(extension)?;
    }
    state_properties::require()?;
    if let Some(fire) = content.state("minecraft:fire") {
        let _ = FIRE.set(fire);
    }
    Ok(())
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
