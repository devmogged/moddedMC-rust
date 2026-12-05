use fastnbt::ByteArray;
use moddedmc_api::{Player, content::World, entities::Entity};
use serde::Deserialize;

use crate::{
    Host, horizontal_distance, options, progress_message,
    state::{EXPLORER, NATURE, State, Status},
    with_runtime,
};

const OFF_HAND: u32 = 40;
const HUD_INTERVAL: u64 = 10;

#[derive(Deserialize)]
struct SavedCompass {
    id: String,
    count: i32,
    components: Components,
}

#[derive(Deserialize)]
struct Components {
    #[serde(rename = "minecraft:custom_data")]
    custom: CustomData,
}

#[derive(Deserialize)]
struct CustomData {
    #[serde(rename = "moddedmc:data")]
    compass: ByteArray,
}

pub fn held_compasses(entity: Entity<'_>) -> impl Iterator<Item = (&'static str, Vec<u8>)> {
    [entity.player_selected_slot(), Some(OFF_HAND)]
        .into_iter()
        .flatten()
        .filter_map(move |slot| {
            let item = match entity.player_inventory_item(slot)?.as_str() {
                NATURE => NATURE,
                EXPLORER => EXPLORER,
                _ => return None,
            };
            let bytes = entity.player_inventory_stack(slot)?;
            let stack: SavedCompass = fastnbt::from_bytes(&bytes).ok()?;
            if stack.count != 1 || stack.id != item {
                return None;
            }
            let data = stack.components.custom.compass;
            (data.len() <= moddedmc_api::interaction::MAX_STACK_DATA)
                .then(|| (item, data.iter().copied().map(i8::cast_unsigned).collect()))
        })
}

pub fn tick(host: &Host, world: World<'_>, dimension: &str, time: u64) {
    if !time.is_multiple_of(HUD_INTERVAL) {
        return;
    }
    for id in host.entities.players(world) {
        host.entities.with_entity(world, id, |entity| {
            let Some(player) = entity.as_player() else {
                return;
            };
            let Some((item, state)) = held_compasses(entity)
                .filter_map(|(item, bytes)| State::decode(item, &bytes).map(|state| (item, state)))
                .find(|(_, state)| state.status != Status::Idle)
            else {
                return;
            };
            if let Some(text) = tracking_text(item, &state, &player, entity, dimension) {
                player.action_bar(&text);
            }
        });
    }
}

fn tracking_text(
    item: &str,
    state: &State,
    player: &Player<'_>,
    entity: Entity<'_>,
    dimension: &str,
) -> Option<String> {
    match state.status {
        Status::Idle => None,
        Status::Searching => {
            let active = with_runtime(|rt| rt.active_progress((entity.id(), state.nonce)));
            if let Some(progress) = active.filter(|_| state.dimension == dimension) {
                Some(progress_message(item, &state.target, progress))
            } else {
                Some(format!("Search interrupted · {}", state.target))
            }
        }
        Status::Failed => Some(format!("Not found · {}", state.target)),
        Status::Found if state.dimension != dimension => {
            Some(format!("{} · Return to {}", state.target, state.dimension))
        }
        Status::Found => {
            let target = state.previous.last()?;
            if options(item).is_some_and(|options| options.display_coordinates) {
                let distance = horizontal_distance(player.position(), *target);
                Some(format!(
                    "Tracking {} · X {}, Z {} · {} blocks",
                    state.target, target.x, target.z, distance
                ))
            } else {
                Some(format!("Tracking {}", state.target))
            }
        }
    }
}
