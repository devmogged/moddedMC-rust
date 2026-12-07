use std::collections::HashMap;

use moddedmc_api::{
    block_output::{self, ArchiveEdit},
    content::World,
    entities::Entity,
    mobs, player_transactions,
};
use serde::{Deserialize, Serialize};

use super::station::{self, Stations};

type Uuid = [u8; 16];

#[derive(Deserialize, Serialize)]
pub(super) struct HeldSchedule {
    operator: [i8; 16],
    stack: fastnbt::ByteArray,
}

impl HeldSchedule {
    pub(super) fn new(operator: Uuid, stack: Vec<u8>) -> Self {
        Self {
            operator: operator.map(u8::cast_signed),
            stack: fastnbt::ByteArray::new(stack.into_iter().map(u8::cast_signed).collect()),
        }
    }
}

pub(super) enum Claim {
    Player(Uuid),
    Death { position: [f64; 3], drop: bool },
}

pub(super) fn save_dispatch(world: World<'_>, data: &Stations) -> bool {
    let (Some((save, key)), Ok(bytes), Ok(_)) = (
        station::schedule_save(),
        fastnbt::to_bytes(data),
        player_transactions::require_durable_overflow_give(),
    ) else {
        return false;
    };
    save.commit(&world, key, &bytes) == Some(true)
}

pub(super) fn return_held(
    world: World<'_>,
    operator: Entity<'_>,
    recipient: Option<Uuid>,
    claims: &mut HashMap<[i8; 16], Claim>,
) -> bool {
    let Some((mobs, id)) = mobs::require()
        .ok()
        .and_then(|mobs| Some((mobs, mobs.uuid(operator)?.map(u8::cast_signed))))
    else {
        return false;
    };
    if !station::read(world).is_some_and(|data| {
        data.operator_schedules
            .iter()
            .any(|held| held.operator == id)
    }) {
        return false;
    }
    if let Some(recipient) = recipient {
        claims.entry(id).or_insert(Claim::Player(recipient));
    } else if let Some(view) = operator.view() {
        let drop = mobs.boolean_gamerule(world, "minecraft:mob_drops") == Some(true);
        claims.insert(
            id,
            Claim::Death {
                position: view.position,
                drop,
            },
        );
    } else {
        return false;
    }
    true
}

pub(super) fn tick(world: World<'_>, claims: &mut HashMap<[i8; 16], Claim>) {
    for (operator, claim) in std::mem::take(claims) {
        match claim {
            Claim::Player(uuid) => {
                if let Some(entities) = crate::ENTITIES.get() {
                    entities.with_entity_uuid(world, uuid, |recipient_world, player| {
                        if recipient_world.id() == world.id() && player.as_player().is_some() {
                            while settle_one(world, operator, Some(player), None).is_some() {}
                        }
                    });
                }
            }
            Claim::Death { position, drop } => {
                while settle_one(world, operator, None, drop.then_some(position)).is_some() {}
            }
        }
    }
}

fn settle_one(
    world: World<'_>,
    operator: [i8; 16],
    player: Option<Entity<'_>>,
    drop: Option<[f64; 3]>,
) -> Option<()> {
    let (save, key) = station::schedule_save()?;
    let before = save.read(&world, key)?;
    let mut data: Stations = fastnbt::from_bytes(&before).ok()?;
    let index = data
        .operator_schedules
        .iter()
        .position(|held| held.operator == operator)?;
    let stack = data.operator_schedules.remove(index).stack.into_inner();
    let stack: Vec<u8> = stack.into_iter().map(i8::cast_unsigned).collect();
    let after = fastnbt::to_bytes(&data).ok()?;
    if let Some(player) = player {
        return player_transactions::require_durable_overflow_give()
            .ok()?
            .give_archive(world, player, &stack, key, &before, &after)
            .then_some(());
    }
    let Some(position) = drop else {
        return (save.commit(&world, key, &after) == Some(true)).then_some(());
    };
    // Train ticks can update the shared record after its last disk save.
    (save.commit(&world, key, &before) == Some(true)).then_some(())?;
    let archive = ArchiveEdit {
        key,
        expected: Some(&before),
        replacement: &after,
    };
    block_output::require_archive_drops()
        .ok()?
        .spawn(world, position, &[&stack], archive, None)
        .then_some(())
}
