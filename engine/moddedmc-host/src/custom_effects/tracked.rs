//! Opt-in snapshots of registered effects on tracked living entities.
use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, Mutex},
};

use pumpkin_core::{entity::effect::is_custom_effect, server::Server};
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::Serialize;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:entity_effects";
const VERSION: u8 = 1;
const MAX_PACKET: usize = 65_536;
static SUBSCRIBERS: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Default::default);
static PROJECTED: LazyLock<Mutex<HashSet<(Uuid, Uuid)>>> = LazyLock::new(Default::default);

#[derive(Serialize)]
struct Entry {
    id: &'static str,
    duration: i32,
    amplifier: u8,
}

#[derive(Serialize)]
struct Snapshot<'a> {
    version: u8,
    entity: i32,
    uuid: Uuid,
    effects: &'a [Entry],
}

fn encode(entity: i32, uuid: Uuid, effects: &mut [Entry]) -> Option<Vec<u8>> {
    if effects.len() > 128 {
        return None;
    }
    effects.sort_unstable_by_key(|entry| entry.id);
    let bytes = serde_json::to_vec(&Snapshot {
        version: VERSION,
        entity,
        uuid,
        effects,
    })
    .ok()?;
    (bytes.len() <= MAX_PACKET).then_some(bytes)
}

pub(super) fn subscribe(id: Uuid) {
    crate::lock(&SUBSCRIBERS).insert(id);
}

pub(super) fn leave(id: Uuid) {
    crate::lock(&SUBSCRIBERS).remove(&id);
}

/// Called once per second; scan each relevant world only once, not per viewer.
pub(super) fn project(server: &Server) {
    if crate::read(&super::CALLBACKS).is_empty() {
        crate::lock(&PROJECTED).clear();
        return;
    }
    let subscribers = {
        let guard = crate::lock(&SUBSCRIBERS);
        if guard.is_empty() {
            drop(guard);
            crate::lock(&PROJECTED).clear();
            return;
        }
        guard.clone()
    };
    let mut projected = crate::lock(&PROJECTED);
    let previous = std::mem::take(&mut *projected);
    let mut entries = Vec::new();
    for world in server.worlds.load().iter() {
        if !world
            .players
            .load()
            .iter()
            .any(|p| subscribers.contains(&p.gameprofile.id))
        {
            continue;
        }
        for guard in &world.entity_tracker.entity_map {
            let tracked = guard.value();
            if !tracked.has_viewers() {
                continue;
            }
            let Some(living) = tracked.entity.get_living_entity() else {
                continue;
            };
            let entity = tracked.entity.get_entity();
            let identity = (world.uuid, entity.entity_uuid);
            let Ok(effects) = living.active_effects.try_lock() else {
                // A transient lock conflict must not masquerade as an effect clear.
                if previous.contains(&identity) {
                    projected.insert(identity);
                }
                continue;
            };
            entries.clear();
            entries.extend(
                effects
                    .values()
                    .filter(|effect| is_custom_effect(effect.effect_type) && effect.duration != 0)
                    .map(|effect| Entry {
                        id: effect.effect_type.minecraft_name,
                        duration: effect.duration,
                        amplifier: effect.amplifier,
                    }),
            );
            drop(effects);
            if entries.is_empty() && !previous.contains(&identity) {
                continue;
            }
            if !entries.is_empty() {
                projected.insert(identity);
            }
            let Some(bytes) = encode(entity.entity_id, entity.entity_uuid, &mut entries) else {
                continue;
            };
            let tracked = Arc::clone(tracked);
            drop(guard);
            tracked.send_to_tracking_players_filtered(
                &CCustomPayload::new(CHANNEL, &bytes),
                world,
                |player| subscribers.contains(&player.gameprofile.id),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_sorted_and_can_explicitly_clear() -> Result<(), Box<dyn std::error::Error>> {
        let uuid = Uuid::from_u128(1);
        let mut entries = vec![
            Entry {
                id: "probe:z",
                duration: -1,
                amplifier: 3,
            },
            Entry {
                id: "probe:a",
                duration: 40,
                amplifier: 0,
            },
        ];
        let bytes = encode(7, uuid, &mut entries).ok_or("valid effects should encode")?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(
            value,
            serde_json::json!({"version":1,"entity":7,"uuid":uuid.to_string(),"effects":[
                {"id":"probe:a","duration":40,"amplifier":0},
                {"id":"probe:z","duration":-1,"amplifier":3}
            ]})
        );
        let clear_bytes = encode(7, uuid, &mut []).ok_or("clear should encode")?;
        let clear: serde_json::Value = serde_json::from_slice(&clear_bytes)?;
        assert_eq!(clear["effects"], serde_json::json!([]));
        Ok(())
    }
}
