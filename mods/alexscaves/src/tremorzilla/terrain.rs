//! Released loaded-cell terrain for the beam and close-range attacks.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    mobs, tags,
};

use crate::{discovery, nuclear_bomb, release_settings, worldgen};

const NUKE_PROOF: &str = "alexscaves:nuke_proof";
const BOMB: &str = "alexscaves:nuclear_bomb";
const MAX_RESISTANCE: f32 = 15.;
const CALLBACK_POWER: f32 = 10.;
static DEVASTATING: OnceLock<bool> = OnceLock::new();

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::BlockSolid)?;
    content.require_extension(WorldExtension::BlastResistance)?;
    content.require_extension(WorldExtension::EntityBlockBreak)?;
    entities::require()?.require_extension(EntitiesExtension::CombatRandom)?;
    mobs::require()?.require_extension(mobs::MobsExtension::AgeAndBreeding)?;
    tags::require()?;
    effects::require_world_explosion()?.require_exact_cell()?;
    DEVASTATING
        .get_or_init(|| discovery::startup_setting(release_settings::DEVASTATING_TREMORZILLA_BEAM));
    Ok(())
}

pub(super) fn devastating() -> bool {
    DEVASTATING
        .get()
        .copied()
        .unwrap_or(release_settings::DEVASTATING_TREMORZILLA_BEAM.default)
}

pub(super) fn allowed(world: World<'_>, mob: Entity<'_>) -> bool {
    mobs::require().is_ok_and(|mobs| {
        mobs.age(mob).is_some_and(|age| age >= 0)
            && mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
    })
}

pub(super) fn cut(world: World<'_>, mob: Entity<'_>, center: [f64; 3], radius: f64) -> bool {
    cut_with(world, mob, center, radius, 0.08, true)
}

pub(super) fn melee(world: World<'_>, mob: Entity<'_>, center: [f64; 3], radius: f64) {
    if allowed(world, mob) {
        cut_with(world, mob, center, radius, 0.6, false);
    }
}

fn cut_with(
    world: World<'_>,
    mob: Entity<'_>,
    center: [f64; 3],
    radius: f64,
    drop_chance: f32,
    prime_bomb: bool,
) -> bool {
    let (Ok(tags), Ok(explosion)) = (tags::require(), effects::require_world_explosion()) else {
        return false;
    };
    let min = center.map(|v| (v - radius).floor() as i32);
    let max = center.map(|v| (v + radius).floor() as i32);
    let mut changed = false;
    // BlockPos.betweenClosed visits X before Y before Z. The source draws
    // one chance after each admitted cell, even for Nuclear Bomb.
    for z in min[2]..=max[2] {
        for y in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                let pos = Pos { x, y, z };
                let distance: f64 = [x, y, z]
                    .into_iter()
                    .zip(center)
                    .map(|(block, point)| (f64::from(block) + 0.5 - point).powi(2))
                    .sum();
                if distance >= radius * radius || world.block_solid(pos) != Some(true) {
                    continue;
                }
                let Some(state) = world.block_state(pos) else {
                    continue;
                };
                let Some(kind) = worldgen::block_id(state) else {
                    continue;
                };
                if tags.contains("block", NUKE_PROOF, &kind)
                    || (kind != BOMB
                        && world
                            .blast_resistance(pos)
                            .is_none_or(|v| v > MAX_RESISTANCE))
                {
                    continue;
                }
                let Some(roll) = mob.combat_random_float() else {
                    continue;
                };
                changed |= if prime_bomb && kind == BOMB {
                    nuclear_bomb::prime_from_beam(world, pos, state)
                } else if kind != BOMB && roll <= drop_chance {
                    world.break_block_as_entity(mob, pos, state, true) == Some(true)
                } else {
                    // The released unowned callback context is constructed before
                    // native entity placement. It does not launch an area blast.
                    explosion.exact_cell_without_loot(world, pos, state, [0.; 3], CALLBACK_POWER)
                };
            }
        }
    }
    changed
}
