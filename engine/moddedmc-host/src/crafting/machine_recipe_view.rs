use moddedmc_api::services::machine_recipe_view::{self as catalogue, Recipe, typed};

mod cooking;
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
const TYPED_VERSION: u8 = 2;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    measured: Option<Measured>,
}

#[derive(Serialize)]
struct Measured {
    heat: &'static str,
    cooking: Option<&'static str>,
    groups: Vec<Group>,
    products: Vec<Product>,
}

#[derive(Serialize)]
struct Group {
    unit: &'static str,
    amount: u32,
    alternatives: Vec<String>,
}

#[derive(Serialize)]
struct Product {
    unit: &'static str,
    amount: u32,
    id: String,
    chance: f32,
}

const fn unit(kind: typed::Unit) -> &'static str {
    match kind {
        typed::Unit::Item => "item",
        typed::Unit::Millibucket => "mB",
    }
}

impl From<typed::Recipe<'_>> for Entry {
    fn from(row: typed::Recipe<'_>) -> Self {
        Self {
            id: row.id.into(),
            machine: row.machine.into(),
            ticks: row.ticks,
            inputs: Vec::new(),
            outputs: Vec::new(),
            measured: Some(Measured {
                heat: match row.heat {
                    typed::Heat::None => "None",
                    typed::Heat::Heated => "Heated",
                    typed::Heat::Superheated => "Superheated",
                    typed::Heat::Cooled => "Cooled",
                    typed::Heat::Frozen => "Frozen",
                },
                cooking: None,
                groups: row
                    .groups
                    .iter()
                    .map(|group| Group {
                        unit: unit(group.unit),
                        amount: group.amount,
                        alternatives: group.alternatives.iter().map(|&id| id.into()).collect(),
                    })
                    .collect(),
                products: row
                    .outputs
                    .iter()
                    .map(|out| Product {
                        unit: unit(out.unit),
                        amount: out.amount,
                        id: out.id.into(),
                        chance: out.chance,
                    })
                    .collect(),
            }),
        }
    }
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
            measured: None,
        }
    }
}

fn providers() -> Vec<(String, usize)> {
    crate::services::named(catalogue::NAME, catalogue::VERSION)
}

static ENABLED: OnceLock<(bool, bool)> = OnceLock::new();

pub fn available() -> bool {
    ENABLED
        .get()
        .is_some_and(|(ordinary, typed)| *ordinary || *typed)
}

pub fn typed_available() -> bool {
    ENABLED.get().is_some_and(|(_, typed)| *typed)
}

pub fn attach(server: &Server) {
    ENABLED.get_or_init(|| {
        let enabled = server.advanced_config.recipe.send_recipes;
        (
            enabled && !providers().is_empty(),
            enabled && !typed_providers().is_empty(),
        )
    });
    if !available() {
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

fn typed_providers() -> Vec<(String, usize)> {
    crate::services::named(catalogue::NAME, typed::VERSION)
}

type Stamp = super::PlacementVersions;
type Rows = BTreeMap<(String, String), Entry>;
type Cached = Option<(Stamp, Arc<[u8]>)>;

#[derive(Default)]
struct Guide {
    cache: Mutex<[Cached; 2]>,
    last_request: Mutex<HashMap<i32, Instant>>,
}

fn owned(machine: &str, owner: &str) -> bool {
    machine
        .split_once(':')
        .is_some_and(|(namespace, _)| namespace == owner)
}

fn add(rows: &mut Rows, entry: Entry) -> bool {
    if rows.len() == MAX_ROWS {
        return false;
    }
    rows.insert((entry.machine.clone(), entry.id.clone()), entry)
        .is_none()
}

fn add_ordinary(rows: &mut Rows) -> bool {
    providers().into_iter().all(|(owner, table)| {
        // SAFETY: only the named V1 service provides this process-lifetime pointer.
        unsafe {
            catalogue::visit(table as *const std::ffi::c_void, |row| {
                owned(row.machine, &owner) && add(rows, Entry::from(row))
            })
        }
    })
}

fn add_typed(server: &Server, rows: &mut Rows) -> bool {
    typed_providers().into_iter().all(|(owner, table)| {
        let mut profile = None;
        // SAFETY: this is exactly the process-lifetime negotiated V2 service.
        let accepted = unsafe {
            typed::visit(
                table as *const std::ffi::c_void,
                |row| owned(row.machine, &owner) && add(rows, Entry::from(row)),
                |cooking| {
                    owned(cooking.machine, &owner)
                        && profile.replace(cooking::Profile::from(cooking)).is_none()
                },
            )
        };
        accepted && profile.is_none_or(|profile| profile.add(server, rows))
    })
}

fn build(server: &Server, typed: bool) -> Option<Vec<u8>> {
    let mut rows = BTreeMap::new();
    if !add_ordinary(&mut rows) || (typed && !add_typed(server, &mut rows)) {
        return None;
    }
    serde_json::to_vec(&rows.into_values().collect::<Vec<_>>())
        .ok()
        .filter(|bytes| bytes.len() <= MAX_BYTES - HEADER)
}

impl Guide {
    fn response(&self, server: &Server, player: i32, typed: bool) -> Option<Arc<[u8]>> {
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
        let datapacks = Some(server.datapack_manager.as_ref());
        let native = Some(server.recipe_manager.as_ref()
            as &dyn pumpkin_inventory::crafting::recipe_provider::RecipeProvider);
        let generation = super::versions_after_recipe_visit(native, datapacks);
        if generation.1 == Some(0) {
            return None;
        }
        let mut cache = crate::lock(&self.cache);
        let slot = &mut cache[usize::from(typed)];
        if let Some((id, payload)) = slot
            && *id == generation
        {
            return (!payload.is_empty()).then(|| Arc::clone(payload));
        }
        let encoded: Arc<[u8]> = build(server, typed).unwrap_or_default().into();
        if super::versions_after_recipe_visit(native, datapacks) != generation {
            return None;
        }
        *slot = Some((generation, Arc::clone(&encoded)));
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
            if event.channel != CHANNEL || event.data.len() != HEADER {
                return;
            }
            let required = match event.data[0] {
                VERSION => crate::companion::MACHINE_RECIPES,
                TYPED_VERSION => crate::companion::TYPED_MACHINE_RECIPES,
                _ => return,
            };
            if event
                .player
                .client
                .java()
                .is_none_or(|client| client.extension_flags & required == 0)
            {
                return;
            }
            let response = self.response(
                server,
                event.player.entity_id(),
                event.data[0] == TYPED_VERSION,
            );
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
