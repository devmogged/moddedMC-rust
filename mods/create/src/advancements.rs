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
    data.insert(OWNER.into(), Value::IntArray(encode_owner(uuid)));
    write_block_data(world, pos, &data);
}

pub(crate) fn record_machine_placer(world: World<'_>, pos: Pos, player: Entity<'_>) {
    if !player.is_simulated_player() {
        record_placer(world, pos, player);
    }
}

/// Trigger on committed work only, with no pending award when the placer is absent.
pub(crate) fn award_machine(world: World<'_>, pos: Pos, advancement: &str) {
    if let Some(placer) = block_data(world, pos).as_ref().and_then(owner) {
        award(world, placer, advancement);
    }
}

pub(crate) fn owner(data: &Tag) -> Option<[u8; 16]> {
    let Value::IntArray(words) = data.get(OWNER)? else {
        return None;
    };
    decode_owner(words)
}

pub(crate) fn encode_owner(uuid: [u8; 16]) -> IntArray {
    IntArray::new(
        uuid.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(i32::from_be_bytes)
            .collect(),
    )
}

pub(crate) fn decode_owner(words: &[i32]) -> Option<[u8; 16]> {
    let [first, second, third, fourth] = words else {
        return None;
    };
    let words = [first, second, third, fourth];
    Some(std::array::from_fn(|index| {
        words[index / 4].to_be_bytes()[index % 4]
    }))
}

#[derive(Clone, Debug)]
pub(crate) struct MachineOwner {
    pub(crate) uuid: [u8; 16],
    attempted: Vec<&'static str>,
}

pub(crate) fn uses_machine_owner(kind: crate::kinetics::Kind) -> bool {
    use crate::kinetics::Kind;
    matches!(
        kind,
        Kind::Arm(_)
            | Kind::Crafter(_)
            | Kind::Deployer { .. }
            | Kind::SpeedController(_)
            | Kind::Windmill(_)
            | Kind::Pulley(_)
    )
}

pub(crate) fn award_kinetic_placer(
    kinetics: &mut crate::kinetics::Kinetics,
    world: World<'_>,
    pos: Pos,
    advancement: &'static str,
) {
    if let Some(owner) = kinetics
        .get_mut(pos)
        .and_then(|be| be.advancement_owner.as_deref_mut())
    {
        owner.award(world, advancement);
    }
}

impl MachineOwner {
    pub(crate) fn new(uuid: [u8; 16]) -> Self {
        Self {
            uuid,
            attempted: Vec::new(),
        }
    }

    pub(crate) fn award(&mut self, world: World<'_>, advancement: &'static str) {
        if self.attempted.contains(&advancement) {
            return;
        }
        let (Ok(mobs), Some(entities)) = (mobs::require(), ENTITIES.get()) else {
            return;
        };
        if let Some(id) = mobs.by_uuid(world, &self.uuid)
            && entities
                .with_entity(world, id, |player| {
                    mobs.award_advancement(player, advancement, "0");
                })
                .is_some()
        {
            self.attempted.push(advancement);
        }
    }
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
