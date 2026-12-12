//! Effective item tag membership for viewer-local display gates.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use pumpkin_core::{
    entity::player::Player,
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use pumpkin_data::item::Item;
use pumpkin_protocol::java::client::play::CCustomPayload;

const CHANNEL: &str = "moddedmc:display_visibility_tags";
const VERSION: u8 = 1;
const MAX_PACKET: usize = 1_048_576;
static TAGS: OnceLock<BTreeSet<String>> = OnceLock::new();
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static HAS_CLIENTS: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct State {
    generation: u64,
    packet: Option<Arc<[u8]>>,
    clients: HashSet<uuid::Uuid>,
}

pub fn configure(tags: BTreeSet<String>) {
    let _ = TAGS.set(tags);
}

pub fn enabled() -> bool {
    TAGS.get().is_some_and(|tags| !tags.is_empty())
}

pub fn attach(server: &Server) {
    if !enabled() {
        return;
    }
    let pm = &server.plugin_manager;
    pm.register_blocking::<PlayerCustomPayloadEvent, _>(
        Arc::new(Request),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}

fn refresh(server: &Server, state: &mut State) -> bool {
    let manager = &server.datapack_manager;
    let generation = manager.generation();
    if generation == 0 || state.generation == generation {
        return false;
    }
    let Some(tags) = TAGS.get() else { return false };
    let resolved: BTreeMap<_, _> = tags
        .iter()
        .map(|tag| {
            let mut members =
                crate::tags::resolve_with_manager(manager, "item", tag).unwrap_or_default();
            members.retain(|id| Item::from_registry_key(id).is_some());
            (tag, members)
        })
        .collect();
    if manager.generation() != generation {
        return false;
    }
    let packet = serde_json::to_vec(
        &serde_json::json!({"version": VERSION, "generation": generation, "tags": resolved}),
    );
    let bytes = packet
        .ok()
        .filter(|bytes| bytes.len() <= MAX_PACKET)
        .unwrap_or_else(|| {
            tracing::warn!("moddedmc: display visibility tag catalog exceeds packet limit");
            format!(r#"{{"version":1,"generation":{generation},"tags":{{}}}}"#).into_bytes()
        });
    state.generation = generation;
    state.packet = Some(bytes.into());
    true
}

fn send(player: &Player, packet: &[u8]) {
    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, packet));
}

fn broadcast(server: &Server, clients: &HashSet<uuid::Uuid>, packet: &[u8]) {
    for player in server.get_all_players() {
        if clients.contains(&player.gameprofile.id) {
            send(&player, packet);
        }
    }
}

pub fn project(server: &Server) {
    if !enabled() || !HAS_CLIENTS.load(Ordering::Acquire) {
        return;
    }
    let update = {
        let mut state = crate::lock(&STATE);
        if state.clients.is_empty() || !refresh(server, &mut state) {
            return;
        }
        (state.clients.clone(), state.packet.clone())
    };
    if let (clients, Some(packet)) = update {
        broadcast(server, &clients, &packet);
    }
}

struct Request;
impl EventRwHandler<PlayerCustomPayloadEvent> for Request {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL || event.data.as_ref() != [VERSION] {
                return;
            }
            let (changed, mut clients, packet) = {
                let mut state = crate::lock(&STATE);
                if !state.clients.insert(event.player.gameprofile.id) {
                    return;
                }
                HAS_CLIENTS.store(true, Ordering::Release);
                let changed = refresh(server, &mut state);
                (changed, state.clients.clone(), state.packet.clone())
            };
            if let Some(packet) = packet {
                if changed {
                    clients.remove(&event.player.gameprofile.id);
                    broadcast(server, &clients, &packet);
                }
                // The newly joining player may not yet be in the world's player list.
                send(&event.player, &packet);
            }
        })
    }
}

struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let mut state = crate::lock(&STATE);
            state.clients.remove(&event.player.gameprofile.id);
            if state.clients.is_empty() {
                HAS_CLIENTS.store(false, Ordering::Release);
            }
        })
    }
}
