//! Companion play-channel input; only registered semantic actions reach mods.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    entity::{
        EntityBase,
        player::{JavaPlayer, Player},
    },
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        entity::entity_toggle_glide::EntityToggleGlideEvent,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};

use crate::{lock, native};
use pumpkin_protocol::java::client::play::CCustomPayload;

const CHANNEL: &str = "moddedmc:player_actions";
const INVENTORY_BUTTON: &str = "moddedmc:inventory_button/";
const VERSION: u8 = 1;
const WIDE_MENU_COUNTS: u8 = 32;

/// Send exact logical counts after the vanilla-safe slot projection.
pub fn wide_menu_counts(player: &Player, sync_id: u8, counts: &[u32]) -> bool {
    if !(9..=54).contains(&counts.len())
        || !counts.len().is_multiple_of(9)
        || !lock(&CLIENTS).contains_key(&player.entity_id())
    {
        return false;
    }
    let mut packet = vec![VERSION, WIDE_MENU_COUNTS, sync_id, counts.len() as u8];
    for count in counts {
        packet.extend_from_slice(&count.to_be_bytes());
    }
    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &packet));
    true
}
const MAX_ACTIONS: usize = 128;
const PHASES: u8 = abi::ACTION_PRESSED | abi::ACTION_HELD | abi::ACTION_RELEASED;
const TARGET_FLAG: u8 = 128;
const TARGET_CATALOG: u8 = 9;
const TARGET_INPUT: u8 = 10;
const PRE_USE_GESTURE: u8 = 11;
const POINTER_HANDSHAKE: u8 = 12;
const POINTER_INPUT: u8 = 13;
const HOVER_CATALOG: u8 = 14;
const HOVER_INPUT: u8 = 15;
const HOVER_FLAG: u8 = 64;
const POINTER_MAX_AGE: Duration = Duration::from_millis(500);
const BUILTIN_KEY: &str = "moddedmc:mounted";
const QUERY_RATE_KEY: &str = "\0mount";
const BONE_RATE_KEY: &str = "\0bone";
const BONE_MAX_AGE: Duration = Duration::from_millis(250);
const BONE_MAX_DISTANCE: f64 = 16.0;
const BONE_CACHE_LIMIT: usize = 4096;
type BoneKey = (uuid::Uuid, i32, String);
struct BoneSample {
    reporter: uuid::Uuid,
    position: [f64; 3],
    at: Instant,
}
impl BoneSample {
    fn valid(&self, now: Instant, origin: [f64; 3], reporter: Option<&[u8; 16]>) -> bool {
        now.saturating_duration_since(self.at) <= BONE_MAX_AGE
            && reporter.is_none_or(|uuid| uuid == self.reporter.as_bytes())
            && in_bone_range(self.position, origin)
    }
}
static BONES: LazyLock<Mutex<HashMap<BoneKey, BoneSample>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn bone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn parse_bone(data: &[u8]) -> Option<(i32, &str, [f64; 3])> {
    let [VERSION, 6, a, b, c, d, len, rest @ ..] = data else {
        return None;
    };
    let len = usize::from(*len);
    if rest.len() != len + 24 {
        return None;
    }
    let (name, coordinates) = rest.split_at(len);
    let name = std::str::from_utf8(name).ok()?;
    if !bone_name(name) {
        return None;
    }
    let mut position = [0.0; 3];
    for (value, bytes) in position.iter_mut().zip(coordinates.as_chunks::<8>().0) {
        *value = f64::from_be_bytes(*bytes);
    }
    position.iter().all(|v| v.is_finite()).then_some((
        i32::from_be_bytes([*a, *b, *c, *d]),
        name,
        position,
    ))
}

fn in_bone_range(position: [f64; 3], origin: [f64; 3]) -> bool {
    position
        .into_iter()
        .zip(origin)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        <= BONE_MAX_DISTANCE * BONE_MAX_DISTANCE
}

fn record_bone(player: &Player, id: i32, name: &str, position: [f64; 3]) {
    let world = player.world();
    let Some(mob) = world.get_entity_by_id(id) else {
        return;
    };
    let base = mob.get_entity();
    let reporter = player.gameprofile.id;
    if crate::mobs::registered_kind(mob.as_ref()).is_none()
        || !world
            .entity_tracker
            .get_tracked_entity(id)
            .is_some_and(|t| t.is_seen_by(&reporter))
        || mob
            .get_mob()
            .and_then(pumpkin_core::entity::mob::Mob::get_owner_uuid)
            .is_some_and(|owner| owner != reporter)
    {
        return;
    }
    // The first rider is the only report source. Native tameables additionally
    // require their owner above; mods can restrict lookup to their own owner.
    if lock(&base.passengers)
        .first()
        .is_none_or(|p| p.get_entity().entity_uuid != reporter)
    {
        return;
    }
    let origin = base.pos.load();
    if !in_bone_range(position, [origin.x, origin.y, origin.z]) {
        return;
    }
    let now = Instant::now();
    let mut cache = lock(&BONES);
    if cache.len() >= BONE_CACHE_LIMIT {
        cache.retain(|_, sample| now.saturating_duration_since(sample.at) <= BONE_MAX_AGE);
    }
    let key = (base.entity_uuid, id, name.to_owned());
    if cache.len() < BONE_CACHE_LIMIT || cache.contains_key(&key) {
        cache.insert(
            key,
            BoneSample {
                reporter,
                position,
                at: now,
            },
        );
    }
}

pub fn rig_bone_position(
    mob: &dyn EntityBase,
    name: &str,
    reporter: Option<&[u8; 16]>,
) -> Option<[f64; 3]> {
    if !bone_name(name) || crate::mobs::registered_kind(mob).is_none() {
        return None;
    }
    let base = mob.get_entity();
    let cache = lock(&BONES);
    let sample = cache.get(&(base.entity_uuid, base.entity_id, name.to_owned()))?;
    let origin = base.pos.load();
    sample
        .valid(Instant::now(), [origin.x, origin.y, origin.z], reporter)
        .then_some(sample.position)
}
static MOD_GLIDE: LazyLock<Mutex<HashMap<i32, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn set_glide(id: i32, active: bool) {
    if active {
        lock(&MOD_GLIDE).insert(id, Instant::now());
    } else {
        lock(&MOD_GLIDE).remove(&id);
    }
}

pub fn flight_boost(player: &Player, ticks: u32) -> bool {
    if ticks > 1200 || !lock(&CLIENTS).contains_key(&player.entity_id()) {
        return false;
    }
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let Some(player) = world.get_player_by_id(player.entity_id()) else {
        return false;
    };
    let mut packet = vec![VERSION, 5];
    packet.extend_from_slice(&ticks.to_be_bytes());
    server.spawn_task(async move {
        JavaPlayer(&player)
            .send_custom_payload(CHANNEL, &packet)
            .await;
    });
    true
}

/// Send server-computed attack bounds only to negotiated clients tracking this mob.
pub fn multipart_regions(mob: &dyn EntityBase, regions: &[abi::MultipartRegion]) {
    let base = mob.get_entity();
    let world = base.world.load_full();
    let Some(server) = world.server.upgrade() else {
        return;
    };
    let Some(tracker) = world.entity_tracker.get_tracked_entity(base.entity_id) else {
        return;
    };
    let clients = lock(&CLIENTS);
    let players: Vec<_> = world
        .players
        .load()
        .iter()
        .filter(|player| {
            clients.contains_key(&player.entity_id()) && tracker.is_seen_by(&player.gameprofile.id)
        })
        .cloned()
        .collect();
    drop(clients);
    if players.is_empty() {
        return;
    }
    let mut packet = vec![VERSION, 7];
    packet.extend_from_slice(&base.entity_id.to_be_bytes());
    packet.extend_from_slice(base.entity_uuid.as_bytes());
    packet.push(regions.len() as u8);
    for region in regions {
        for coordinate in region.min.into_iter().chain(region.max) {
            packet.extend_from_slice(&(coordinate as f32).to_be_bytes());
        }
    }
    server.spawn_task(async move {
        for player in players {
            JavaPlayer(&player)
                .send_custom_payload(CHANNEL, &packet)
                .await;
        }
    });
}

struct Glide;
impl EventRwHandler<EntityToggleGlideEvent> for Glide {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut EntityToggleGlideEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if !event.is_gliding
                && lock(&MOD_GLIDE)
                    .get(&event.entity_id)
                    .is_some_and(|last| last.elapsed() < Duration::from_secs(2))
            {
                event.cancelled = true;
            }
        })
    }
}

fn builtin_phases(id: &str) -> Option<u8> {
    use moddedmc_api::player_actions::{
        DOUBLE_TAP_BACK, DOUBLE_TAP_FORWARD, DOUBLE_TAP_LEFT, DOUBLE_TAP_RIGHT, MOUNTED_ATTACK,
        MOUNTED_INVENTORY, MOUNTED_USE,
    };
    match id {
        MOUNTED_ATTACK | MOUNTED_USE => Some(PHASES),
        MOUNTED_INVENTORY | DOUBLE_TAP_FORWARD | DOUBLE_TAP_BACK | DOUBLE_TAP_LEFT
        | DOUBLE_TAP_RIGHT => Some(abi::ACTION_PRESSED),
        _ => None,
    }
}

pub struct Registration {
    id: String,
    translation: String,
    key: String,
    phases: u8,
    callback: Callback,
}

#[derive(Clone, Copy)]
enum Callback {
    Plain(abi::PlayerActionCallback),
    Target(abi::TargetActionCallback),
    Pointer(abi::PlayerActionCallback, abi::MountedPointerCallback),
    Hover(abi::PlayerActionCallback, abi::InventoryHoverCallback),
}

static ACTIONS: LazyLock<Mutex<BTreeMap<String, Vec<Registration>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));
static CLIENTS: LazyLock<Mutex<HashMap<i32, Client>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct PointerLease {
    mount: i32,
    uuid: uuid::Uuid,
    action: String,
    sent: Instant,
}

struct Client {
    targets: bool,
    hover: bool,
    pointer: bool,
    pointer_lease: Option<PointerLease>,
    window: Instant,
    count: u32,
    last: HashMap<String, [Option<Instant>; 3]>,
}

impl Client {
    fn new() -> Self {
        Self {
            targets: false,
            hover: false,
            pointer: false,
            pointer_lease: None,
            window: Instant::now(),
            count: 0,
            last: HashMap::new(),
        }
    }

    fn permit(&mut self, id: &str, phase: u8, now: Instant) -> bool {
        if now.duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.count = 0;
        }
        if self.count >= 128 {
            return false;
        }
        self.count += 1;
        let index = phase.trailing_zeros() as usize;
        let delay = if phase == abi::ACTION_HELD { 150 } else { 40 };
        let times = if let Some(times) = self.last.get_mut(id) {
            times
        } else {
            self.last.entry(id.to_owned()).or_default()
        };
        let last = &mut times[index];
        if last.is_some_and(|last| now.duration_since(last) < Duration::from_millis(delay)) {
            return false;
        }
        *last = Some(now);
        true
    }
}

pub static PLAYER_ACTIONS: abi::PlayerActionsV1 = abi::PlayerActionsV1 {
    size: size_of::<abi::PlayerActionsV1>(),
    add,
    subscribe,
    add_target,
    add_mounted_pointer,
};

pub static PLAYER_ACTIONS_V2: abi::PlayerActionsV2 = abi::PlayerActionsV2 {
    base: abi::PlayerActionsV1 {
        size: size_of::<abi::PlayerActionsV2>(),
        add,
        subscribe,
        add_target,
        add_mounted_pointer,
    },
    add_hover,
};

unsafe extern "C" fn add_hover(
    reg: Reg,
    id: Str,
    translation: Str,
    key: Str,
    phases: u8,
    action: abi::PlayerActionCallback,
    hover: abi::InventoryHoverCallback,
) -> i32 {
    if phases & abi::ACTION_PRESSED == 0 {
        return code::INVALID_DEFINITION;
    }
    register(
        reg,
        id,
        translation,
        key,
        phases,
        Callback::Hover(action, hover),
    )
}

unsafe extern "C" fn add(
    reg: Reg,
    id: Str,
    translation: Str,
    key: Str,
    phases: u8,
    callback: abi::PlayerActionCallback,
) -> i32 {
    register(reg, id, translation, key, phases, Callback::Plain(callback))
}

unsafe extern "C" fn add_target(
    reg: Reg,
    id: Str,
    translation: Str,
    key: Str,
    phases: u8,
    callback: abi::TargetActionCallback,
) -> i32 {
    register(
        reg,
        id,
        translation,
        key,
        phases,
        Callback::Target(callback),
    )
}

unsafe extern "C" fn add_mounted_pointer(
    reg: Reg,
    id: Str,
    translation: Str,
    key: Str,
    phases: u8,
    action: abi::PlayerActionCallback,
    pointer: abi::MountedPointerCallback,
) -> i32 {
    register(
        reg,
        id,
        translation,
        key,
        phases,
        Callback::Pointer(action, pointer),
    )
}

fn register(reg: Reg, id: Str, translation: Str, key: Str, phases: u8, callback: Callback) -> i32 {
    // SAFETY: registration and all strings are borrowed for this call.
    let (staging, id, translation, key) =
        unsafe { (native::staging(reg), id.str(), translation.str(), key.str()) };
    let invalid_widget = key.strip_prefix(INVENTORY_BUTTON).is_some_and(|offsets| {
        !crate::content_pack::valid_model(id)
            || !matches!(callback, Callback::Plain(_))
            || phases != abi::ACTION_PRESSED
            || offsets.split('/').count() != 4
            || !offsets.split('/').all(|offset| {
                offset
                    .parse::<i32>()
                    .is_ok_and(|v| (-1024..=1024).contains(&v))
            })
    });
    if invalid_widget
        || !crate::valid_id(id)
        || builtin_phases(id).is_some()
        || key == BUILTIN_KEY
        || id.len() > 128
        || translation.is_empty()
        || translation.len() > 128
        || key.is_empty()
        || key.len() > 64
        || phases == 0
        || phases & !PHASES != 0
    {
        return code::INVALID_DEFINITION;
    }
    let actions = lock(&ACTIONS);
    if actions.contains_key(id) || staging.player_actions.iter().any(|a| a.id == id) {
        return code::DUPLICATE_ID;
    }
    let new_ids = staging
        .player_actions
        .iter()
        .filter(|a| !actions.contains_key(&a.id))
        .count();
    if actions.len() + new_ids >= MAX_ACTIONS {
        return code::INVALID_DEFINITION;
    }
    staging.player_actions.push(Registration {
        id: id.to_owned(),
        translation: translation.to_owned(),
        key: key.to_owned(),
        phases,
        callback,
    });
    code::OK
}

unsafe extern "C" fn subscribe(
    reg: Reg,
    id: Str,
    phases: u8,
    callback: abi::PlayerActionCallback,
) -> i32 {
    // SAFETY: registration and id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    if !builtin_phases(id).is_some_and(|allowed| phases != 0 && phases & !allowed == 0) {
        return code::INVALID_DEFINITION;
    }
    if staging.player_actions.iter().any(|a| a.id == id) {
        return code::DUPLICATE_ID;
    }
    let actions = lock(&ACTIONS);
    let new_ids = staging
        .player_actions
        .iter()
        .filter(|a| !actions.contains_key(&a.id))
        .count();
    if !actions.contains_key(id) && actions.len() + new_ids >= MAX_ACTIONS {
        return code::INVALID_DEFINITION;
    }
    staging.player_actions.push(Registration {
        id: id.to_owned(),
        translation: id.to_owned(),
        key: BUILTIN_KEY.to_owned(),
        phases,
        callback: Callback::Plain(callback),
    });
    code::OK
}

pub fn commit(staged: Vec<Registration>) {
    let mut actions = lock(&ACTIONS);
    for action in staged {
        tracing::info!("moddedmc: registered player action {}", action.id);
        actions.entry(action.id.clone()).or_default().push(action);
    }
}

pub fn namespaces() -> std::collections::BTreeSet<String> {
    lock(&ACTIONS)
        .keys()
        .filter_map(|id| {
            id.split_once(':')
                .map(|(namespace, _)| namespace.to_owned())
        })
        .collect()
}

pub fn inventory_button_ids() -> Vec<String> {
    lock(&ACTIONS)
        .values()
        .filter_map(|entries| {
            let action = entries.first()?;
            (matches!(action.callback, Callback::Plain(_))
                && action.phases == abi::ACTION_PRESSED
                && action.key.starts_with(INVENTORY_BUTTON))
            .then(|| action.id.clone())
        })
        .collect()
}

fn list(targets: bool, hover: bool) -> Vec<u8> {
    let actions = lock(&ACTIONS);
    encode_catalog(&actions, targets, hover)
}

fn encode_catalog(
    actions: &BTreeMap<String, Vec<Registration>>,
    targets: bool,
    hover: bool,
) -> Vec<u8> {
    let visible = actions
        .values()
        .filter(|entries| targets || !matches!(entries[0].callback, Callback::Target(_)));
    let mut data = vec![VERSION, 1];
    data.extend_from_slice(&(visible.clone().count() as u16).to_be_bytes());
    for entries in visible {
        let action = &entries[0];
        for field in [&action.id, &action.translation, &action.key] {
            data.push(field.len() as u8);
            data.extend_from_slice(field.as_bytes());
        }
        let flag = if matches!(action.callback, Callback::Target(_)) {
            TARGET_FLAG
        } else if hover && matches!(action.callback, Callback::Hover(_, _)) {
            HOVER_FLAG
        } else {
            0
        };
        data.push(entries.iter().fold(flag, |mask, entry| mask | entry.phases));
    }
    data
}

fn parse(data: &[u8]) -> Option<(&str, u8)> {
    let [VERSION, 2, phase, len, id @ ..] = data else {
        return None;
    };
    if usize::from(*len) != id.len() || !matches!(*phase, 1 | 2 | 4) {
        return None;
    }
    Some((std::str::from_utf8(id).ok()?, *phase))
}

fn parse_target(data: &[u8]) -> Option<(&str, u8, i32, uuid::Uuid)> {
    let [VERSION, TARGET_INPUT, phase, len, rest @ ..] = data else {
        return None;
    };
    let len = usize::from(*len);
    if rest.len() != len + 20 || !matches!(*phase, 1 | 2 | 4) {
        return None;
    }
    let (id, target) = rest.split_at(len);
    Some((
        std::str::from_utf8(id).ok()?,
        *phase,
        i32::from_be_bytes(target[..4].try_into().ok()?),
        uuid::Uuid::from_slice(&target[4..]).ok()?,
    ))
}

fn target_eligible(
    same_world: bool,
    alive: bool,
    distance_sq: f64,
    reach: f64,
    visible: impl FnOnce() -> bool,
) -> bool {
    same_world && alive && distance_sq < reach * reach && visible()
}

pub fn valid_target(player: &Player, target: &dyn EntityBase) -> bool {
    let base = target.get_entity();
    let source = player.get_entity();
    target_eligible(
        Arc::ptr_eq(&player.world(), &base.world.load_full()),
        base.is_alive()
            && target
                .get_living_entity()
                .is_none_or(pumpkin_core::entity::living::LivingEntity::is_alive),
        base.bounding_box
            .load()
            .squared_magnitude(player.eye_position()),
        player.entity_interaction_range(),
        || source.has_line_of_sight(base),
    )
}

fn handle_target(player: &Player, data: &[u8]) {
    let Some((id, phase, entity_id, uuid)) = parse_target(data) else {
        return;
    };
    let callback = {
        let actions = lock(&ACTIONS);
        actions.get(id).and_then(|entries| {
            entries.iter().find_map(|entry| match entry.callback {
                Callback::Target(callback) if entry.phases & phase != 0 => Some(callback),
                _ => None,
            })
        })
    };
    let Some(callback) = callback else {
        return;
    };
    if !lock(&CLIENTS)
        .get_mut(&player.entity_id())
        .is_some_and(|client| client.targets && client.permit(id, phase, Instant::now()))
    {
        return;
    }
    let world = player.world();
    let Some(target) = world.get_entity_by_id(entity_id) else {
        return;
    };
    let entity: &dyn EntityBase = player;
    let target: &dyn EntityBase = target.as_ref();
    if target.get_entity().entity_uuid != uuid || !valid_target(player, target) {
        return;
    }
    // SAFETY: the world, both entities and id remain borrowed for the synchronous callback.
    unsafe {
        callback(
            Arc::as_ptr(&world).cast(),
            (&raw const entity).cast(),
            (&raw const target).cast(),
            Str::from(id),
            phase,
        );
    };
}

fn mounted_mod_id(player: &dyn EntityBase) -> Option<i32> {
    let vehicle = player.get_entity().get_vehicle()?;
    crate::mobs::registered_kind(vehicle.as_ref())?;
    Some(vehicle.get_entity().entity_id)
}

const fn mount_query(data: &[u8]) -> Option<i32> {
    let [VERSION, 3, a, b, c, d] = data else {
        return None;
    };
    Some(i32::from_be_bytes([*a, *b, *c, *d]))
}

pub fn attach(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<EntityToggleGlideEvent, _>(
            Arc::new(Glide),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(Payload),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}

pub fn permit_display_use(player: i32) -> bool {
    lock(&CLIENTS)
        .get_mut(&player)
        .is_some_and(|client| client.permit("\0display_use", abi::ACTION_PRESSED, Instant::now()))
}

fn handle_multipart(server: &Server, player: &Player, data: &[u8]) -> bool {
    let [VERSION, 8, a, b, c, d, uuid @ ..] = data else {
        return false;
    };
    if uuid.len() != 16
        || !server.advanced_config.pvp.enabled
        || !player.has_client_loaded()
        || !lock(&CLIENTS)
            .get_mut(&player.entity_id())
            .is_some_and(|client| client.permit("\0multipart", abi::ACTION_PRESSED, Instant::now()))
    {
        return true;
    }
    let id = i32::from_be_bytes([*a, *b, *c, *d]);
    let world = player.world();
    if let Some(target) = world.get_entity_by_id(id)
        && target.get_entity().entity_uuid.as_bytes() == uuid
        && crate::mobs::registered_kind(target.as_ref()).is_some()
        && world
            .entity_tracker
            .get_tracked_entity(id)
            .is_some_and(|tracker| tracker.is_seen_by(&player.gameprofile.id))
    {
        player.attack_multipart(&target);
    }
    true
}

/// A pointer-capable action still receives ordinary key events on older clients.
pub fn mounted_pointer_lease(player: &Player, mount: i32, uuid: uuid::Uuid, action: &str) -> bool {
    if !lock(&ACTIONS).get(action).is_some_and(|entries| {
        entries
            .iter()
            .any(|entry| matches!(entry.callback, Callback::Pointer(_, _)))
    }) {
        return false;
    }
    let mut clients = lock(&CLIENTS);
    let Some(client) = clients
        .get_mut(&player.entity_id())
        .filter(|client| client.pointer)
    else {
        return false;
    };
    client.pointer_lease = Some(PointerLease {
        mount,
        uuid,
        action: action.to_owned(),
        sent: Instant::now(),
    });
    true
}

fn parse_pointer(data: &[u8]) -> Option<(i32, uuid::Uuid, [f32; 2], i8)> {
    let [VERSION, POINTER_INPUT, rest @ ..] = data else {
        return None;
    };
    let [mount, uuid, x, y, wheel] = [
        rest.get(..4)?,
        rest.get(4..20)?,
        rest.get(20..24)?,
        rest.get(24..28)?,
        rest.get(28..29)?,
    ];
    if rest.len() != 29 {
        return None;
    }
    let dx = f32::from_be_bytes(x.try_into().ok()?);
    let dy = f32::from_be_bytes(y.try_into().ok()?);
    let wheel = wheel[0] as i8;
    ((-1024.0..=1024.0).contains(&dx)
        && (-1024.0..=1024.0).contains(&dy)
        && (-1..=1).contains(&wheel)
        && (dx != 0.0 || dy != 0.0 || wheel != 0))
        .then_some((
            i32::from_be_bytes(mount.try_into().ok()?),
            uuid::Uuid::from_slice(uuid).ok()?,
            [dx, dy],
            wheel,
        ))
}

fn dispatch_pointer(player: &Player, bytes: &[u8]) {
    let Some((mount, uuid, [x, y], wheel)) = parse_pointer(bytes) else {
        return;
    };
    let entity: &dyn EntityBase = player;
    let Some(vehicle) = player.get_entity().get_vehicle() else {
        return;
    };
    if vehicle.get_entity().entity_id != mount || vehicle.get_entity().entity_uuid != uuid {
        return;
    }
    let now = Instant::now();
    let action = {
        let mut clients = lock(&CLIENTS);
        let Some(client) = clients.get_mut(&player.entity_id()) else {
            return;
        };
        let Some(lease) = &client.pointer_lease else {
            return;
        };
        if lease.mount != mount
            || lease.uuid != uuid
            || now.duration_since(lease.sent) > POINTER_MAX_AGE
        {
            return;
        }
        let action = lease.action.clone();
        if !client.permit("\0pointer", abi::ACTION_PRESSED, now) {
            return;
        }
        action
    };
    let callback = lock(&ACTIONS).get(&action).and_then(|entries| {
        entries.iter().find_map(|entry| match entry.callback {
            Callback::Pointer(_, pointer) => Some(pointer),
            _ => None,
        })
    });
    if let Some(callback) = callback {
        let world = player.world();
        // SAFETY: world, player and the declared action are borrowed for this callback.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                (&raw const entity).cast(),
                Str::from(action.as_str()),
                x,
                y,
                wheel,
            );
        }
    }
}

struct Payload;
fn dispatch_plain(player: &Player, id: &str, phase: u8) {
    let entity: &dyn EntityBase = player;
    if builtin_phases(id).is_some() && mounted_mod_id(entity).is_none() {
        return;
    }
    // Copy callbacks and drop the registry lock before invoking mod code.
    let callbacks: Vec<_> = {
        let actions = lock(&ACTIONS);
        let Some(entries) = actions.get(id) else {
            return;
        };
        entries
            .iter()
            .filter_map(|a| match a.callback {
                Callback::Plain(callback)
                | Callback::Pointer(callback, _)
                | Callback::Hover(callback, _)
                    if a.phases & phase != 0 =>
                {
                    Some(callback)
                }
                _ => None,
            })
            .collect()
    };
    if callbacks.is_empty()
        || !lock(&CLIENTS)
            .get_mut(&player.entity_id())
            .is_some_and(|c| c.permit(id, phase, Instant::now()))
    {
        return;
    }
    let world = player.world();
    for callback in callbacks {
        // SAFETY: world, entity and action id are borrowed for this synchronous callback.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                (&raw const entity).cast(),
                Str::from(id),
                phase,
            );
        };
    }
}

fn parse_hover(data: &[u8]) -> Option<(&str, u8, u16)> {
    let [VERSION, HOVER_INPUT, len, rest @ ..] = data else {
        return None;
    };
    let len = usize::from(*len);
    if rest.len() != len + 3 {
        return None;
    }
    let (id, tail) = rest.split_at(len);
    Some((
        std::str::from_utf8(id).ok()?,
        tail[0],
        u16::from_be_bytes([tail[1], tail[2]]),
    ))
}

fn dispatch_hover(player: &Player, data: &[u8]) {
    let Some((id, sync, slot)) = parse_hover(data) else {
        return;
    };
    let callbacks: Vec<_> = {
        let actions = lock(&ACTIONS);
        let Some(entries) = actions.get(id) else {
            return;
        };
        entries
            .iter()
            .filter_map(|entry| match entry.callback {
                Callback::Hover(_, hover) if entry.phases & abi::ACTION_PRESSED != 0 => Some(hover),
                _ => None,
            })
            .collect()
    };
    if callbacks.is_empty()
        || !lock(&CLIENTS)
            .get_mut(&player.entity_id())
            .is_some_and(|client| {
                client.hover && client.permit(id, abi::ACTION_PRESSED, Instant::now())
            })
    {
        return;
    }
    let Some((kind, inventory, slot, bytes)) =
        crate::inventory_menu::hover_slot(player, sync, slot)
    else {
        return;
    };
    let world = player.world();
    let entity: &dyn EntityBase = player;
    for callback in callbacks {
        // SAFETY: the slot was resolved from the current screen and all bytes
        // are borrowed for this synchronous callback, outside screen locks.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                (&raw const entity).cast(),
                Str::from(id),
                kind,
                inventory,
                slot,
                Str::new(&bytes),
            );
        }
    }
}

impl EventRwHandler<PlayerCustomPayloadEvent> for Payload {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL {
                return;
            }
            let player = &event.player;
            let player_id = player.entity_id();
            if let [VERSION, PRE_USE_GESTURE, active @ (0 | 1)] = event.data.as_ref() {
                if crate::interaction::use_gestures_enabled()
                    && let pumpkin_core::net::ClientPlatform::Java(client) = player.client.as_ref()
                {
                    client.set_pre_use_gesture(*active != 0);
                }
                return;
            }
            if event.data.as_ref() == [VERSION, 0] {
                let fresh = {
                    let mut clients = lock(&CLIENTS);
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        clients.entry(player_id)
                    {
                        entry.insert(Client::new());
                        true
                    } else {
                        false
                    }
                };
                if fresh {
                    JavaPlayer(player)
                        .send_custom_payload(CHANNEL, &list(false, false))
                        .await;
                }
                return;
            }
            if event.data.as_ref() == [VERSION, TARGET_CATALOG] {
                let upgraded = lock(&CLIENTS).get_mut(&player_id).and_then(|client| {
                    if client.targets {
                        return None;
                    }
                    client.targets = true;
                    Some(client.hover)
                });
                if let Some(hover) = upgraded {
                    JavaPlayer(player)
                        .send_custom_payload(CHANNEL, &list(true, hover))
                        .await;
                }
                return;
            }
            if event.data.as_ref() == [VERSION, HOVER_CATALOG] {
                let targets = lock(&CLIENTS).get_mut(&player_id).and_then(|client| {
                    if client.hover {
                        return None;
                    }
                    client.hover = true;
                    Some(client.targets)
                });
                if let Some(targets) = targets {
                    JavaPlayer(player)
                        .send_custom_payload(CHANNEL, &list(targets, true))
                        .await;
                }
                return;
            }
            if event.data.as_ref() == [VERSION, POINTER_HANDSHAKE] {
                if let Some(client) = lock(&CLIENTS).get_mut(&player_id) {
                    client.pointer = true;
                }
                return;
            }
            if !player.living_entity.is_alive() {
                return;
            }
            if event.data.get(1) == Some(&HOVER_INPUT) {
                dispatch_hover(player, &event.data);
                return;
            }
            if event.data.get(1) == Some(&POINTER_INPUT) {
                dispatch_pointer(player, &event.data);
                return;
            }
            if event.data.get(1) == Some(&TARGET_INPUT) {
                handle_target(player, &event.data);
                return;
            }
            let entity: &dyn EntityBase = player.as_ref();
            if handle_multipart(server, player, &event.data) {
                return;
            }
            if let Some((id, bone, position)) = parse_bone(&event.data) {
                if lock(&CLIENTS)
                    .get_mut(&player_id)
                    .is_some_and(|c| c.permit(BONE_RATE_KEY, abi::ACTION_PRESSED, Instant::now()))
                {
                    record_bone(player, id, bone, position);
                }
                return;
            }
            if let Some(requested) = mount_query(&event.data) {
                if !lock(&CLIENTS)
                    .get_mut(&player_id)
                    .is_some_and(|c| c.permit(QUERY_RATE_KEY, abi::ACTION_PRESSED, Instant::now()))
                {
                    return;
                }
                let mut reply = vec![VERSION, 4];
                reply.extend_from_slice(&requested.to_be_bytes());
                reply.push(u8::from(mounted_mod_id(entity) == Some(requested)));
                JavaPlayer(player)
                    .send_custom_payload(CHANNEL, &reply)
                    .await;
                return;
            }
            if let Some((id, phase)) = parse(&event.data) {
                dispatch_plain(player, id, phase);
            }
        })
    }
}

struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            lock(&CLIENTS).remove(&event.player.entity_id());
            lock(&BONES).retain(|_, sample| sample.reporter != event.player.gameprofile.id);
            set_glide(event.player.entity_id(), false);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_frames_bind_mount_identity_and_check_input_ranges() {
        let mut frame = vec![VERSION, POINTER_INPUT];
        frame.extend_from_slice(&42i32.to_be_bytes());
        frame.extend_from_slice(&[7; 16]);
        frame.extend_from_slice(&4.5f32.to_be_bytes());
        frame.extend_from_slice(&(-6.0f32).to_be_bytes());
        frame.push((-1i8) as u8);
        assert_eq!(
            parse_pointer(&frame),
            Some((42, uuid::Uuid::from_bytes([7; 16]), [4.5, -6.0], -1))
        );
        frame[22..26].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(parse_pointer(&frame).is_none());
        assert!(parse_pointer(&frame[..30]).is_none());
    }

    #[test]
    fn bone_wire_and_range() {
        let mut packet = vec![1, 6, 0, 0, 0, 42, 4];
        packet.extend_from_slice(b"hand");
        for coordinate in [1.0f64, 2.0, 3.0] {
            packet.extend_from_slice(&coordinate.to_be_bytes());
        }
        assert_eq!(parse_bone(&packet), Some((42, "hand", [1.0, 2.0, 3.0])));
        assert!(parse_bone(&packet[..packet.len() - 1]).is_none());
        packet[11..19].copy_from_slice(&f64::NAN.to_be_bytes());
        assert!(parse_bone(&packet).is_none());
        assert!(in_bone_range([16.0, 0.0, 0.0], [0.0; 3]));
        assert!(!in_bone_range([16.01, 0.0, 0.0], [0.0; 3]));
        assert!(!in_bone_range([f64::INFINITY, 0.0, 0.0], [0.0; 3]));
    }

    #[test]
    fn bone_sample_rejects_stale_wrong_reporter_or_displaced_mob() {
        let at = Instant::now();
        let owner = uuid::Uuid::from_bytes([7; 16]);
        let sample = BoneSample {
            reporter: owner,
            position: [1.0, 2.0, 3.0],
            at,
        };
        assert!(sample.valid(at + BONE_MAX_AGE, [0.0; 3], Some(owner.as_bytes())));
        assert!(!sample.valid(
            at + BONE_MAX_AGE + Duration::from_millis(1),
            [0.0; 3],
            Some(owner.as_bytes())
        ));
        assert!(!sample.valid(at, [0.0; 3], Some(&[8; 16])));
        assert!(!sample.valid(at, [100.0; 3], None));
    }

    #[test]
    fn catalog_combines_multiple_subscribers_without_duplicate_bindings() {
        unsafe extern "C" fn callback(_: abi::WorldRef, _: abi::EntityRef, _: Str, _: u8) {}
        let id = "moddedmc:mounted_attack";
        let entry = |phases| Registration {
            id: id.to_owned(),
            translation: id.to_owned(),
            key: BUILTIN_KEY.to_owned(),
            phases,
            callback: Callback::Plain(callback),
        };
        let actions = BTreeMap::from([(
            id.to_owned(),
            vec![entry(abi::ACTION_PRESSED), entry(abi::ACTION_RELEASED)],
        )]);
        let data = encode_catalog(&actions, false, false);
        let mut expected = vec![VERSION, 1, 0, 1];
        for field in [id, id, BUILTIN_KEY] {
            expected.push(field.len() as u8);
            expected.extend_from_slice(field.as_bytes());
        }
        expected.push(abi::ACTION_PRESSED | abi::ACTION_RELEASED);
        assert_eq!(data, expected);
    }

    #[test]
    fn targeted_action_rejects_invalid_targets() {
        assert!(target_eligible(true, true, 4.0, 3.0, || true));
        assert!(!target_eligible(true, true, 10.0, 3.0, || true));
        assert!(!target_eligible(true, false, 4.0, 3.0, || true));
        assert!(!target_eligible(false, true, 4.0, 3.0, || true));
        assert!(!target_eligible(true, true, f64::NAN, 3.0, || true));
        assert!(!target_eligible(true, true, 4.0, 3.0, || false));
        let mut packet = vec![VERSION, TARGET_INPUT, 1, 3, b'a', b':', b'b'];
        packet.extend_from_slice(&42i32.to_be_bytes());
        packet.extend_from_slice(&[7; 16]);
        assert_eq!(
            parse_target(&packet),
            Some(("a:b", 1, 42, uuid::Uuid::from_bytes([7; 16])))
        );
        assert!(parse_target(&packet[..packet.len() - 1]).is_none());
    }

    #[test]
    fn rejects_malformed_input_and_limits_repeats() {
        assert_eq!(parse(&[1, 2, 1, 3, b'a', b':', b'b']), Some(("a:b", 1)));
        assert!(parse(&[1, 2, 3, 1, b'a']).is_none());
        assert!(parse(&[1, 2, 1, 2, b'a']).is_none());
        assert_eq!(mount_query(&[1, 3, 0, 0, 0, 42]), Some(42));
        assert!(mount_query(&[1, 3, 0, 0, 0]).is_none());
        assert_eq!(
            builtin_phases("moddedmc:double_tap/left"),
            Some(abi::ACTION_PRESSED)
        );
        assert_eq!(builtin_phases("moddedmc:mounted_attack"), Some(PHASES));
        assert_eq!(builtin_phases("moddedmc:double_tap/up"), None);
        let mut client = Client::new();
        let now = Instant::now();
        assert!(client.permit("a:b", 2, now));
        assert!(!client.permit("a:b", 2, now));
        assert!(client.permit("a:b", 4, now));
        assert!(client.permit("a:b", 2, now + Duration::from_millis(200)));
    }
}
