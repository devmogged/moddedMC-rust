//! Advancement ownership follows the player who placed the block.

use std::collections::HashMap;

use fastnbt::{IntArray, Value};
use moddedmc_api::{abi::Pos, content::World, entities::Entity, mobs};

use crate::ENTITIES;

type Tag = HashMap<String, Value>;
const OWNER: &str = "Owner";

pub(crate) fn block_data(world: World<'_>, pos: Pos) -> Option<Tag> {
    fastnbt::from_bytes(&world.entity(pos)?).ok()
}

pub(crate) fn write_block_data(world: World<'_>, pos: Pos, data: &Tag) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|bytes| world.set_entity(pos, &bytes))
}

pub(crate) fn record_placer(world: World<'_>, pos: Pos, player: Entity<'_>) {
    let (Some(uuid), Some(mut data)) = (
        mobs::require().ok().and_then(|mobs| mobs.uuid(player)),
        block_data(world, pos),
    ) else {
        return;
    };
    let words = uuid
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(i32::from_be_bytes);
    data.insert(
        OWNER.into(),
        Value::IntArray(IntArray::new(words.collect())),
    );
    write_block_data(world, pos, &data);
}

pub(crate) fn owner(data: &Tag) -> Option<[u8; 16]> {
    let Value::IntArray(words) = data.get(OWNER)? else {
        return None;
    };
    let [first, second, third, fourth] = &words[..] else {
        return None;
    };
    let words = [first, second, third, fourth];
    Some(std::array::from_fn(|index| {
        words[index / 4].to_be_bytes()[index % 4]
    }))
}

/// Award a single-criterion block advancement when its placer is in the world.
pub(crate) fn award_placer(
    world: World<'_>,
    pos: Pos,
    owner: &mut Option<[u8; 16]>,
    advancement: &str,
) -> bool {
    let Some(uuid) = *owner else {
        return false;
    };
    if !award(world, uuid, advancement) {
        return false;
    }
    *owner = None;
    if let Some(mut data) = block_data(world, pos) {
        data.remove(OWNER);
        write_block_data(world, pos, &data);
    }
    true
}

pub(crate) fn award(world: World<'_>, owner: [u8; 16], advancement: &str) -> bool {
    let (Ok(mobs), Some(entities)) = (mobs::require(), ENTITIES.get()) else {
        return false;
    };
    mobs.by_uuid(world, &owner).is_some_and(|id| {
        entities.with_entity(world, id, |player| {
            mobs.award_advancement(player, advancement, "0")
        }) == Some(true)
    })
}
