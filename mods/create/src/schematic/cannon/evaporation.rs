//! Released Schematicannon intrinsic-water arrivals in an ultrawarm world.
//! The current native lot is the one-block Kelp/Seagrass item path; this is
//! not a guessed implementation of NeoForge's arbitrary SpecialPlantable hook.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    block_output::{self, ArchiveEdit, EvaporatedBlockSite},
    content::{EntitySnapshot, World},
};

pub(super) fn intrinsic_water(selector: &str) -> bool {
    matches!(
        selector.split('[').next(),
        Some("minecraft:kelp" | "minecraft:seagrass")
    )
}

/// Use the cannon's actual loaded dimension, never a dimension name or
/// the proposed block's current destination fluid.
pub(super) fn required(world: World<'_>, cannon: Pos, selector: &str) -> Option<bool> {
    if !intrinsic_water(selector) {
        return Some(false);
    }
    Some(
        moddedmc_api::fluid_world::require()
            .ok()?
            .water_evaporates(world, cannon),
    )
}

// Ordinary large schematics should not allocate a state string for every
// candidate. The placement planner has already normalized Kelp to age zero.
static INTRINSIC_STATES: OnceLock<[Option<u32>; 2]> = OnceLock::new();

pub(super) fn required_state(world: World<'_>, cannon: Pos, state: u32) -> Option<bool> {
    let content = crate::CONTENT.get()?;
    let known = INTRINSIC_STATES.get_or_init(|| [
        content.state("minecraft:kelp[age=0]"),
        content.state("minecraft:seagrass"),
    ]);
    if known.iter().all(Option::is_some) {
        if !known.contains(&Some(state)) {
            return Some(false);
        }
        return moddedmc_api::fluid_world::require()
            .ok()
            .map(|fluid| fluid.water_evaporates(world, cannon));
    }
    let selector = content.describe_state(state)?;
    required(world, cannon, &selector)
}

pub(super) fn site(
    carrier: Pos,
    target: Pos,
    expected: u32,
    proposed: u32,
) -> EvaporatedBlockSite {
    EvaporatedBlockSite {
        carrier,
        target,
        expected,
        proposed,
    }
}

pub(super) fn admits(world: World<'_>, site: EvaporatedBlockSite) -> bool {
    block_output::require_evaporation_drops().is_ok_and(|api| api.admits(world, site))
}

pub(super) fn settle(
    world: World<'_>,
    site: EvaporatedBlockSite,
    archive: ArchiveEdit<'_>,
    source: &EntitySnapshot,
) -> bool {
    let committed = block_output::require_evaporation_drops()
        .is_ok_and(|api| api.settle(world, site, archive, source));
    if committed {
        feedback(world, site.target);
    }
    committed
}

fn feedback(world: World<'_>, pos: Pos) {
    let (Some(effects), Some(first), Some(second)) = (
        crate::EFFECTS.get(),
        world.random_float(),
        world.random_float(),
    ) else {
        return;
    };
    effects.play_sound(
        world,
        [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5),
        "minecraft:block.fire.extinguish",
        moddedmc_api::effects::SOUND_BLOCKS,
        0.5,
        2.6 + (first - second) * 0.8,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_proved_one_block_intrinsic_water_items_take_this_arrival() {
        assert!(intrinsic_water("minecraft:kelp[age=0]"));
        assert!(intrinsic_water("minecraft:seagrass"));
        assert!(!intrinsic_water("minecraft:kelp_plant"));
        assert!(!intrinsic_water("minecraft:tall_seagrass[half=lower]"));
        assert!(!intrinsic_water("minecraft:sea_pickle[pickles=2,waterlogged=false]"));
        assert!(!intrinsic_water("minecraft:oak_stairs[waterlogged=false]"));
        assert!(!intrinsic_water("minecraft:water[level=0]"));
    }
}
