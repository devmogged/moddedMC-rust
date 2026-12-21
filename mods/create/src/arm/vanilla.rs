//! Vanilla endpoints use the real plant inventory and the exact block-state charge.
use fastnbt::Value;
use moddedmc_api::{Pos, content::World, effects::SOUND_BLOCKS};
use std::sync::OnceLock;

use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};

struct States {
    composters: [Option<u32>; 9],
    anchors: [Option<u32>; 5],
}

fn states() -> Option<&'static States> {
    static STATES: OnceLock<States> = OnceLock::new();
    let content = *crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| States {
        composters: std::array::from_fn(|level| {
            content.state(&format!("minecraft:composter[level={level}]"))
        }),
        anchors: std::array::from_fn(|charges| {
            content.state(&format!("minecraft:respawn_anchor[charges={charges}]"))
        }),
    }))
}

#[derive(Clone, Copy)]
pub(super) enum Endpoint {
    Composter,
    Anchor,
}

pub(super) fn at(state: u32) -> Option<Endpoint> {
    let states = states()?;
    if states.composters.contains(&Some(state)) {
        Some(Endpoint::Composter)
    } else if states.anchors.contains(&Some(state)) {
        Some(Endpoint::Anchor)
    } else {
        None
    }
}

pub(super) fn put_compost(world: World<'_>, pos: Pos, item: &Value, simulate: bool) -> Option<i32> {
    if count(item) <= 0 {
        return None;
    }
    let state = world.block_state(pos)?;
    if !matches!(at(state), Some(Endpoint::Composter)) {
        return None;
    }
    let bin = crate::CONTAINERS.get()?.at(world, pos, 1)?;
    let offered = fastnbt::to_bytes(&with_count(item, 1)).ok()?;
    // The release asks the top-sided synthetic Composter inventory, one unit at a time.
    bin.insert(0, &offered, simulate)?.is_empty().then_some(1)
}

pub(super) fn take_compost(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    simulate: bool,
    expected: Option<&Value>,
) -> Option<Value> {
    if amount <= 0 || !matches!(at(world.block_state(pos)?), Some(Endpoint::Composter)) {
        return None;
    }
    let bin = crate::CONTAINERS.get()?.at(world, pos, 0)?;
    // The bottom face only exposes the mature one-unit bone meal container.
    let sample: Value = fastnbt::from_bytes(&bin.extract(0, 1, true)?).ok()?;
    if item_id(&sample) != Some("minecraft:bone_meal")
        || expected.is_some_and(|item| with_count(item, 1) != with_count(&sample, 1))
    {
        return None;
    }
    if simulate {
        return Some(sample);
    }
    fastnbt::from_bytes(&bin.extract(0, 1, false)?).ok()
}

pub(super) fn charge(world: World<'_>, pos: Pos, item: &Value, simulate: bool) -> Option<i32> {
    if item_id(item) != Some("minecraft:glowstone") || count(item) <= 0 {
        return None;
    }
    let state = world.block_state(pos)?;
    let anchors = &states()?.anchors;
    let level = anchors.iter().position(|id| *id == Some(state))?;
    let next = (*anchors.get(level + 1)?)?;
    if !simulate {
        if !world.compare_state(pos, state, next) {
            return None;
        }
        if let Some(effects) = crate::EFFECTS.get() {
            let center = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ];
            effects.play_sound(
                world,
                center,
                "minecraft:block.respawn_anchor.charge",
                SOUND_BLOCKS,
                1.0,
                1.0,
            );
            effects.emit_game_event(world, "minecraft:block_change", center, None);
        }
    }
    Some(1)
}
