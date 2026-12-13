use fastnbt::ByteArray;
use moddedmc_api::{Player, content::World, entities::Entity};
use serde::Deserialize;

use crate::{
    Host, horizontal_distance, options, progress_message,
    state::{EXPLORER, NATURE, State, Status},
    with_runtime,
};

const OFF_HAND: u32 = 40;
pub(crate) const HUD_INTERVAL: u64 = 10;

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
            if let Some(lines) = tracking_text(item, &state, &player, entity, dimension) {
                let fallback = format!(
                    "{}: {} {}",
                    lines.state,
                    state.target,
                    lines.details.replace('\n', " | ")
                );
                let message = serde_json::json!({
                    "translate": "moddedmc.held_hud",
                    "fallback": &fallback,
                    "with": [item, &state.target, lines.state, &lines.details],
                });
                if !host
                    .lifecycle
                    .is_some_and(|api| api.send_component(player, &message.to_string(), true))
                {
                    player.action_bar(&fallback);
                }
            }
        });
    }
}

struct Display {
    state: &'static str,
    details: String,
}

fn tracking_text(
    item: &str,
    state: &State,
    player: &Player<'_>,
    entity: Entity<'_>,
    dimension: &str,
) -> Option<Display> {
    let (heading, details) = match state.status {
        Status::Idle => return None,
        Status::Searching => {
            let active = with_runtime(|rt| rt.active_progress((entity.id(), state.nonce)));
            if let Some(progress) = active.filter(|_| state.dimension == dimension) {
                let message = progress_message(item, &state.target, progress);
                let details = message.split_once("; ").map_or("", |(_, details)| details);
                ("Searching", details.replace("; ", "\n"))
            } else {
                ("Search interrupted", String::new())
            }
        }
        Status::Failed => (
            "Not found",
            state
                .failure_stats
                .map_or_else(String::new, |stats| stats.details(item)),
        ),
        Status::Found if state.dimension != dimension => {
            ("Found", format!("Return to {}", state.dimension))
        }
        Status::Found => {
            let target = state.previous.last()?;
            let details = if options(item).is_some_and(|options| options.display_coordinates) {
                let distance = horizontal_distance(player.position(), *target);
                format!(
                    "X: {}, Z: {}\nDistance: {} blocks",
                    target.x, target.z, distance
                )
            } else {
                String::new()
            };
            ("Found", details)
        }
    };
    Some(Display {
        state: heading,
        details,
    })
}
