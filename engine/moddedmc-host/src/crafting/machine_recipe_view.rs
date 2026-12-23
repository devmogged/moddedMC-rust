use moddedmc_api::services::machine_recipe_view::{self as catalogue, Recipe};
use pumpkin_core::{
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const CHANNEL: &str = "moddedmc:machine_recipes";
const VERSION: u8 = 1;
const HEADER: usize = 5;
const MAX_ROWS: usize = 512;
const MAX_BYTES: usize = 256 * 1024;
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(300);

#[derive(Serialize)]
struct Entry {
    id: String,
    machine: String,
    ticks: u32,
    inputs: Vec<String>,
    outputs: Vec<Output>,
}

#[derive(Serialize)]
struct Output {
    item: String,
    count: u16,
    chance: f32,
}

impl From<Recipe<'_>> for Entry {
    fn from(row: Recipe<'_>) -> Self {
        Self {
            id: row.id.into(),
            machine: row.machine.into(),
            ticks: row.ticks,
            inputs: row.inputs.iter().map(|id| (*id).into()).collect(),
            outputs: row
                .outputs
                .iter()
                .map(|out| Output {
                    item: out.item.into(),
                    count: out.count,
                    chance: out.chance,
                })
                .collect(),
        }
    }
}

fn providers() -> Vec<(String, usize)> {
    crate::services::named(catalogue::NAME, catalogue::VERSION)
}

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn available() -> bool {
    ENABLED.get().copied().unwrap_or(false)
}

pub fn attach(server: &Server) {
    if !*ENABLED
        .get_or_init(|| server.advanced_config.recipe.send_recipes && !providers().is_empty())
    {
        return;
    }
    let guide = Arc::new(Guide::default());
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::clone(&guide),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(guide, EventPriority::Normal, None);
}

#[derive(Default)]
struct Guide {
    cache: Mutex<Option<(u64, Arc<[u8]>)>>,
    last_request: Mutex<HashMap<i32, Instant>>,
}

fn build(sources: &[(String, usize)]) -> Option<Vec<u8>> {
    let mut rows = BTreeMap::new();
    for (owner, table) in sources {
        // SAFETY: only the named V1 service provides this process-lifetime pointer.
        let accepted = unsafe {
            catalogue::visit(*table as *const std::ffi::c_void, |row| {
                if row.machine.split_once(':').map(|(namespace, _)| namespace)
                    != Some(owner.as_str())
                    || rows.len() >= MAX_ROWS
                {
                    return false;
                }
                rows.insert(
                    (row.machine.to_owned(), row.id.to_owned()),
                    Entry::from(row),
                )
                .is_none()
            })
        };
        if !accepted {
            return None;
        }
    }
    serde_json::to_vec(&rows.into_values().collect::<Vec<_>>())
        .ok()
        .filter(|bytes| bytes.len() <= MAX_BYTES - HEADER)
}

impl Guide {
    fn response(&self, server: &Server, player: i32) -> Option<Arc<[u8]>> {
        let now = Instant::now();
        {
            let mut previous = crate::lock(&self.last_request);
            if previous
                .get(&player)
                .is_some_and(|last| now.duration_since(*last) < MIN_REQUEST_INTERVAL)
            {
                return None;
            }
            previous.insert(player, now)
        };
        let mut cache = crate::lock(&self.cache);
        let generation = server.datapack_manager.generation();
        if generation == 0 {
            return None;
        }
        if let Some((id, payload)) = &*cache
            && *id == generation
        {
            return (!payload.is_empty()).then(|| Arc::clone(payload));
        }
        let encoded: Arc<[u8]> = build(&providers()).unwrap_or_default().into();
        if server.datapack_manager.generation() != generation {
            return None;
        }
        *cache = Some((generation, Arc::clone(&encoded)));
        (!encoded.is_empty()).then_some(encoded)
    }
}

impl EventRwHandler<PlayerCustomPayloadEvent> for Guide {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL
                || event.data.len() != HEADER
                || event.data[0] != VERSION
                || !event.player.client.java().is_some_and(|client| {
                    client.extension_flags & crate::companion::MACHINE_RECIPES != 0
                })
            {
                return;
            }
            let response = self.response(server, event.player.entity_id());
            let mut packet = event.data.to_vec();
            if let Some(body) = response {
                packet.extend_from_slice(&body);
            }
            event
                .player
                .try_send_client_packet(&CCustomPayload::new(CHANNEL, &packet));
        })
    }
}

impl EventRwHandler<PlayerLeaveEvent> for Guide {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            crate::lock(&self.last_request).remove(&event.player.entity_id());
        })
    }
}
