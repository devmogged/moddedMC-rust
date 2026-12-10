//! Opt-in snapshots of registered effects on tracked living entities.
use std::{
    collections::{HashMap, HashSet},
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
static PROJECTED: LazyLock<Mutex<HashMap<(Uuid, Uuid), ProjectedState>>> =
    LazyLock::new(Default::default);

struct ProjectedState {
    sent_tick: i64,
    entries: Vec<(&'static str, i32, u8)>,
    viewers: Vec<Uuid>,
}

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

fn encode_into(entity: i32, uuid: Uuid, effects: &mut [Entry], out: &mut Vec<u8>) -> bool {
    if effects.len() > 128 {
        return false;
    }
    effects.sort_unstable_by_key(|entry| entry.id);
    out.clear();
    if serde_json::to_writer(
        &mut *out,
        &Snapshot {
            version: VERSION,
            entity,
            uuid,
            effects,
        },
    )
    .is_err()
    {
        return false;
    }
    out.len() <= MAX_PACKET
}

#[cfg(test)]
fn encode(entity: i32, uuid: Uuid, effects: &mut [Entry]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    encode_into(entity, uuid, effects, &mut out).then_some(out)
}

fn state_unchanged(prev: &ProjectedState, now: i64, current: &[Entry]) -> bool {
    if prev.entries.len() != current.len() {
        return false;
    }
    let elapsed = now.saturating_sub(prev.sent_tick);
    prev.entries
        .iter()
        .zip(current.iter())
        .all(|(&(pid, pdur, pamp), cur)| {
            pid == cur.id
                && pamp == cur.amplifier
                && ((pdur == -1 && cur.duration == -1)
                    || (pdur >= 0
                        && cur.duration >= 0
                        && (i64::from(pdur) - i64::from(cur.duration) - elapsed).abs() <= 1))
        })
}

pub(super) fn subscribe(id: Uuid) {
    crate::lock(&SUBSCRIBERS).insert(id);
}

pub(super) fn leave(id: Uuid) {
    crate::lock(&SUBSCRIBERS).remove(&id);
    let mut projected = crate::lock(&PROJECTED);
    for state in projected.values_mut() {
        state.viewers.retain(|viewer| *viewer != id);
    }
}

/// Called once per second; scan each relevant world only once, not per viewer.
#[allow(clippy::too_many_lines)]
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
    let mut entries = Vec::new();
    let mut scratch = Vec::with_capacity(256);
    let mut active_worlds = Vec::new();
    let mut seen_identities = HashSet::new();

    for world in server.worlds.load().iter() {
        let players = world.players.load();
        if !players
            .iter()
            .any(|p| subscribers.contains(&p.gameprofile.id))
        {
            continue;
        }
        active_worlds.push(world.uuid);
        let now = world.get_world_age();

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
                seen_identities.insert(identity);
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

            if entries.is_empty() {
                if projected.remove(&identity).is_some()
                    && encode_into(
                        entity.entity_id,
                        entity.entity_uuid,
                        &mut entries,
                        &mut scratch,
                    )
                {
                    let tracked = Arc::clone(tracked);
                    drop(guard);
                    tracked.send_to_tracking_players_filtered(
                        &CCustomPayload::new(CHANNEL, &scratch),
                        world,
                        |player| subscribers.contains(&player.gameprofile.id),
                    );
                }
                continue;
            }

            seen_identities.insert(identity);
            if let Some(prev) = projected.get_mut(&identity)
                && state_unchanged(prev, now, &entries)
            {
                prev.viewers
                    .retain(|viewer| subscribers.contains(viewer) && tracked.is_seen_by(viewer));
                let has_new_viewer = players.iter().any(|p| {
                    let id = p.gameprofile.id;
                    subscribers.contains(&id)
                        && tracked.is_seen_by(&id)
                        && !prev.viewers.contains(&id)
                });
                if !has_new_viewer {
                    continue;
                }
                if encode_into(
                    entity.entity_id,
                    entity.entity_uuid,
                    &mut entries,
                    &mut scratch,
                ) {
                    let already_sent: Vec<Uuid> = prev.viewers.clone();
                    for p in players.iter() {
                        let id = p.gameprofile.id;
                        if subscribers.contains(&id)
                            && tracked.is_seen_by(&id)
                            && !prev.viewers.contains(&id)
                        {
                            prev.viewers.push(id);
                        }
                    }
                    let tracked = Arc::clone(tracked);
                    drop(guard);
                    tracked.send_to_tracking_players_filtered(
                        &CCustomPayload::new(CHANNEL, &scratch),
                        world,
                        |player| {
                            let id = player.gameprofile.id;
                            subscribers.contains(&id) && !already_sent.contains(&id)
                        },
                    );
                }
                continue;
            }

            if !encode_into(
                entity.entity_id,
                entity.entity_uuid,
                &mut entries,
                &mut scratch,
            ) {
                continue;
            }
            let viewers: Vec<Uuid> = players
                .iter()
                .map(|p| p.gameprofile.id)
                .filter(|id| subscribers.contains(id) && tracked.is_seen_by(id))
                .collect();
            let compact: Vec<(&'static str, i32, u8)> = entries
                .iter()
                .map(|e| (e.id, e.duration, e.amplifier))
                .collect();
            projected.insert(
                identity,
                ProjectedState {
                    sent_tick: now,
                    entries: compact,
                    viewers,
                },
            );
            let tracked = Arc::clone(tracked);
            drop(guard);
            tracked.send_to_tracking_players_filtered(
                &CCustomPayload::new(CHANNEL, &scratch),
                world,
                |player| subscribers.contains(&player.gameprofile.id),
            );
        }
    }

    projected.retain(|id, _| !active_worlds.contains(&id.0) || seen_identities.contains(id));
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
