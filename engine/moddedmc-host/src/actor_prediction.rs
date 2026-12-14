//! Client-only prediction for registered native actors with a clicked-hand callback.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::EntityRef;
use pumpkin_core::server::Server;
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:actor_use_prediction";

struct Prediction {
    id: i32,
    viewers: HashSet<Uuid>,
}

type Predictions = HashMap<(Uuid, Uuid), Prediction>;
static ACTIVE: LazyLock<Mutex<Predictions>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

fn payload(id: i32, uuid: Uuid) -> [u8; 21] {
    let mut bytes = [0; 21];
    bytes[0] = 1;
    bytes[1..5].copy_from_slice(&id.to_be_bytes());
    bytes[5..].copy_from_slice(uuid.as_bytes());
    bytes
}

pub unsafe extern "C" fn enable_empty_hand_only(raw: EntityRef) -> bool {
    // SAFETY: the native actor is borrowed through the caller's callback.
    let Some(actor) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if crate::native_entity::use_callback(actor).is_none() {
        return false;
    }
    let entity = actor.get_entity();
    let world = entity.world.load();
    let mut active = crate::lock(&ACTIVE);
    HAS_ACTIVE.store(true, Ordering::Release);
    let entry = active
        .entry((world.uuid, entity.entity_uuid))
        .or_insert_with(|| Prediction {
            id: entity.entity_id,
            viewers: HashSet::new(),
        });
    if entry.id != entity.entity_id {
        entry.id = entity.entity_id;
        entry.viewers.clear();
    }
    true
}

pub fn tick(server: &Server, time: u64) {
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
        return;
    }
    let worlds = server.worlds.load();
    let mut current = HashSet::new();
    active.retain(|(world_id, uuid), entry| {
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let Some(entity) = world.get_entity_by_id(entry.id) else {
            return false;
        };
        if entity.get_entity().entity_uuid != *uuid
            || crate::native_entity::use_callback(entity.as_ref()).is_none()
        {
            return false;
        }
        let tracked = world.entity_tracker.get_tracked_entity(entry.id);
        let players = world.players.load();
        current.clear();
        let mut bytes = None;
        for player in players.iter() {
            let id = player.gameprofile.id;
            if !tracked
                .as_ref()
                .is_some_and(|tracked| tracked.is_seen_by(&id))
            {
                continue;
            }
            current.insert(id);
            if crate::companion::player_should_refresh_entity_lease(
                player,
                time,
                entry.viewers.contains(&id),
            ) {
                let bytes = bytes.get_or_insert_with(|| payload(entry.id, *uuid));
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
            }
        }
        std::mem::swap(&mut entry.viewers, &mut current);
        true
    });
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
    }
}
