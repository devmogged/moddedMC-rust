use moddedmc_api::{
    Command,
    interaction::{UseMob, UseResult},
    native_entity::{ActorKind, Actors, Event, Phase, Spawn},
};

const OPTED: &[u8] = b"prediction-opted";
const CONTROL: &[u8] = b"prediction-control";

pub(super) fn lifecycle(event: &Event<'_>, data: &[u8]) -> Option<bool> {
    if data == OPTED {
        Some(event.phase != Phase::Loaded || event.actor.enable_empty_hand_prediction())
    } else if data == CONTROL {
        Some(true)
    } else {
        None
    }
}

pub(super) fn use_actor(event: &mut UseMob<'_>, actors: Option<Actors>) -> Option<UseResult> {
    let data = actors?.data(event.mob?)?;
    if data != OPTED && data != CONTROL {
        return None;
    }
    if event.stack.count() != 0 {
        return Some(UseResult::Pass);
    }
    let marker = if event.main_hand {
        "minecraft:diamond"
    } else {
        "minecraft:emerald"
    };
    let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": marker, "count": 1i32})).ok()?;
    if !event.stack.write(&stack) {
        return Some(UseResult::Pass);
    }
    moddedmc_api::info(if event.main_hand {
        "abi_actor_prediction accepted main"
    } else {
        "abi_actor_prediction accepted off"
    });
    Some(UseResult::Success)
}

pub(super) fn spawn(command: Command<'_>, actors: Option<Actors>, kind: Option<ActorKind>) -> bool {
    let (Some(player), Some(actors), Some(kind)) = (command.player, actors, kind) else {
        return false;
    };
    player.with_entity_context(|world, _| {
        [
            (*b"prediction-test1", OPTED, 0.5),
            (*b"prediction-test2", CONTROL, 2.5),
        ]
        .into_iter()
        .all(|(uuid, data, x)| {
            actors.spawn(
                &world,
                kind,
                &Spawn {
                    uuid,
                    position: [x, 150.0, 0.5],
                    width: 0.8,
                    height: 0.8,
                    physics: false,
                    data,
                },
            )
        })
    }) == Some(true)
}
