//! Server-driven hierarchical clipmap LOD streaming for distant terrain up to 2,048 chunks.
//!
//! Runs all SIMD terrain/biome sampling and DEFLATE compression on a dedicated bounded Rayon
//! pool off the main tick thread, with per-player bandwidth pacing and a bounded shared encoded
//! tile cache sized to fit cleanly from Raspberry Pi (`eco`) up to high-end desktops (`ultra`).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, LazyLock, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use pumpkin_config::world::DistantLodConfig;
use pumpkin_core::{
    entity::player::Player,
    plugin::{
        BoxFuture, EventRwHandler,
        api::events::player::{
            player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent,
        },
    },
    server::Server,
};
use pumpkin_protocol::java::client::play::CCustomPayload;
use pumpkin_world::{
    level::Level,
    lod::{LOD_WIRE_VERSION, LodTileKey, plan_clipmap_tiles},
};
use uuid::Uuid;

pub const REQUEST_CHANNEL: &str = "moddedmc:distant_lod_request";
pub const TILE_CHANNEL: &str = "moddedmc:distant_lod_tile";
pub const OP_TILE: u8 = 1;
pub const OP_CLEAR_DIMENSION: u8 = 2;

const MAX_REQUEST_BYTES: usize = 16;
const REPLAN_MOVE_CHUNKS: i32 = 4;
const MAX_ENCODED_CACHE_TILES: usize = 2048;
const MAX_DISPATCH_PER_PLAYER_TICK: usize = 4;

static HAS_VIEWERS: AtomicBool = AtomicBool::new(false);
static IN_FLIGHT_JOBS: AtomicUsize = AtomicUsize::new(0);
static LOD_POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
static STATE: LazyLock<Mutex<LodStreamManager>> =
    LazyLock::new(|| Mutex::new(LodStreamManager::default()));
static COMPLETED: LazyLock<Mutex<Vec<CompletedTile>>> = LazyLock::new(|| Mutex::new(Vec::new()));

struct CompletedTile {
    player_id: Uuid,
    dimension: Uuid,
    dimension_id: String,
    key: LodTileKey,
    near_view_distance: u16,
    encoded: Arc<[u8]>,
}

struct PlayerLodState {
    player: Weak<Player>,
    desired_distance: u16,
    desired_min_cell: u8,
    dimension: Uuid,
    dimension_id: String,
    last_center: Option<(i32, i32)>,
    sent: HashSet<LodTileKey>,
    in_flight: HashSet<LodTileKey>,
    pending: VecDeque<LodTileKey>,
    budget_bytes: f64,
    last_refill: Instant,
}

#[derive(Default)]
struct LodStreamManager {
    players: HashMap<Uuid, PlayerLodState>,
    encoded_cache: HashMap<(Uuid, LodTileKey), Arc<[u8]>>,
}

impl LodStreamManager {
    fn cache_insert(&mut self, dim: Uuid, key: LodTileKey, bytes: Arc<[u8]>) {
        if self.encoded_cache.len() >= MAX_ENCODED_CACHE_TILES {
            // Drop roughly one quarter of entries to stay bounded without per-get LRU locking.
            let drop_count = MAX_ENCODED_CACHE_TILES / 4;
            let doomed: Vec<_> = self
                .encoded_cache
                .keys()
                .take(drop_count)
                .copied()
                .collect();
            for k in doomed {
                self.encoded_cache.remove(&k);
            }
        }
        self.encoded_cache.insert((dim, key), bytes);
    }
}

/// Parsed client request from `moddedmc:distant_lod_request`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LodRequest {
    pub desired_distance_chunks: u16,
    pub desired_min_cell_blocks: u8,
}

/// Decodes a client `moddedmc:distant_lod_request` payload.
#[must_use]
pub const fn decode_request(payload: &[u8]) -> Option<LodRequest> {
    if payload.len() < 4 || payload.len() > MAX_REQUEST_BYTES || payload[0] != LOD_WIRE_VERSION {
        return None;
    }
    let desired_distance_chunks = u16::from_be_bytes([payload[1], payload[2]]);
    let desired_min_cell_blocks = payload[3];
    Some(LodRequest {
        desired_distance_chunks,
        desired_min_cell_blocks,
    })
}

/// Clamps a client LOD request against the server's configured hardware/bandwidth preset.
#[must_use]
pub fn clamp_request(req: LodRequest, cfg: DistantLodConfig) -> (u16, u8) {
    if !cfg.is_enabled() {
        return (0, 16);
    }
    let distance = req
        .desired_distance_chunks
        .min(cfg.effective_max_distance());
    let server_min = cfg.effective_min_cell_blocks();
    let client_min = if req.desired_min_cell_blocks <= 4 {
        4
    } else if req.desired_min_cell_blocks <= 8 {
        8
    } else {
        16
    };
    (distance, client_min.max(server_min))
}

/// Encodes an S2C `moddedmc:distant_lod_tile` op=1 packet frame.
#[must_use]
pub fn encode_tile_packet(
    dimension_id: &str,
    key: LodTileKey,
    near_view_distance: u16,
    compressed_tile: &[u8],
) -> Vec<u8> {
    let dim_bytes = dimension_id.as_bytes();
    let dim_len = dim_bytes.len().min(u16::MAX as usize);
    let mut out = Vec::with_capacity(2 + 2 + dim_len + 1 + 8 + 2 + 4 + compressed_tile.len());
    out.push(LOD_WIRE_VERSION);
    out.push(OP_TILE);
    out.extend_from_slice(&(dim_len as u16).to_be_bytes());
    out.extend_from_slice(&dim_bytes[..dim_len]);
    out.push(key.level);
    out.extend_from_slice(&key.tile_x.to_be_bytes());
    out.extend_from_slice(&key.tile_z.to_be_bytes());
    out.extend_from_slice(&near_view_distance.to_be_bytes());
    out.extend_from_slice(&(compressed_tile.len() as u32).to_be_bytes());
    out.extend_from_slice(compressed_tile);
    out
}

/// Encodes an S2C `moddedmc:distant_lod_tile` op=2 dimension-clear packet frame.
#[must_use]
pub fn encode_clear_packet(dimension_id: &str) -> Vec<u8> {
    let dim_bytes = dimension_id.as_bytes();
    let dim_len = dim_bytes.len().min(u16::MAX as usize);
    let mut out = Vec::with_capacity(4 + dim_len);
    out.push(LOD_WIRE_VERSION);
    out.push(OP_CLEAR_DIMENSION);
    out.extend_from_slice(&(dim_len as u16).to_be_bytes());
    out.extend_from_slice(&dim_bytes[..dim_len]);
    out
}

fn ensure_pool(threads: usize) -> Option<&'static rayon::ThreadPool> {
    LOD_POOL
        .get_or_init(|| {
            if threads == 0 {
                return None;
            }
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .thread_name(|idx| format!("moddedmc-lod-{idx}"))
                .build()
                .ok()
        })
        .as_ref()
}

/// Attaches the distant LOD request and disconnect handlers to `server`.
pub fn attach(server: &Server) {
    let pm = &server.plugin_manager;
    pm.register_blocking::<PlayerCustomPayloadEvent, _>(
        Arc::new(RequestHandler),
        pumpkin_core::plugin::EventPriority::Normal,
        None,
    );
    pm.register_blocking::<PlayerLeaveEvent, _>(
        Arc::new(LeaveHandler),
        pumpkin_core::plugin::EventPriority::Normal,
        None,
    );
}

struct RequestHandler;

impl EventRwHandler<PlayerCustomPayloadEvent> for RequestHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != REQUEST_CHANNEL {
                return;
            }
            if !crate::companion::player_supports_distant_lod(&event.player) {
                return;
            }
            let Some(req) = decode_request(&event.data) else {
                return;
            };
            let world = event.player.world();
            let cfg = world.level.distant_lod_config;
            let (distance, min_cell) = clamp_request(req, cfg);
            let player_id = event.player.gameprofile.id;
            let dim_id = world.dimension.minecraft_name.to_owned();

            let mut guard = STATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if distance == 0 {
                guard.players.remove(&player_id);
                HAS_VIEWERS.store(!guard.players.is_empty(), Ordering::Relaxed);
                let clear = encode_clear_packet(&dim_id);
                event
                    .player
                    .try_send_client_packet(&CCustomPayload::new(TILE_CHANNEL, &clear));
                return;
            }

            let entry = guard
                .players
                .entry(player_id)
                .or_insert_with(|| PlayerLodState {
                    player: Arc::downgrade(&event.player),
                    desired_distance: distance,
                    desired_min_cell: min_cell,
                    dimension: world.uuid,
                    dimension_id: dim_id.clone(),
                    last_center: None,
                    sent: HashSet::default(),
                    in_flight: HashSet::default(),
                    pending: VecDeque::new(),
                    budget_bytes: f64::from(cfg.effective_max_bytes_per_sec()),
                    last_refill: Instant::now(),
                });
            let changed = entry.desired_distance != distance
                || entry.desired_min_cell != min_cell
                || entry.dimension != world.uuid;
            entry.player = Arc::downgrade(&event.player);
            entry.desired_distance = distance;
            entry.desired_min_cell = min_cell;
            if changed {
                entry.dimension = world.uuid;
                entry.dimension_id = dim_id;
                entry.last_center = None;
                entry.sent.clear();
                entry.in_flight.clear();
                entry.pending.clear();
            }
            HAS_VIEWERS.store(true, Ordering::Relaxed);
        })
    }
}

struct LeaveHandler;

impl EventRwHandler<PlayerLeaveEvent> for LeaveHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if !HAS_VIEWERS.load(Ordering::Relaxed) {
                return;
            }
            let mut guard = STATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.players.remove(&event.player.gameprofile.id);
            HAS_VIEWERS.store(!guard.players.is_empty(), Ordering::Relaxed);
        })
    }
}

type PlayerSend = (Arc<Player>, Vec<u8>);
type DispatchJob = (Uuid, Uuid, String, Arc<Level>, LodTileKey, u16);

fn collect_tick_work(
    guard: &mut LodStreamManager,
    finished: Vec<CompletedTile>,
    now: Instant,
    near_vd: u16,
) -> (Vec<PlayerSend>, Vec<DispatchJob>, usize) {
    let mut jobs: Vec<DispatchJob> = Vec::new();
    let mut sends: Vec<(Arc<Player>, Vec<u8>)> = Vec::new();
    let mut pool_threads = 0usize;

    for item in finished {
        guard.cache_insert(item.dimension, item.key, Arc::clone(&item.encoded));
        if let Some(st) = guard.players.get_mut(&item.player_id) {
            st.in_flight.remove(&item.key);
            if st.dimension == item.dimension
                && let Some(player) = st.player.upgrade()
            {
                let pkt = encode_tile_packet(
                    &item.dimension_id,
                    item.key,
                    item.near_view_distance,
                    &item.encoded,
                );
                st.budget_bytes = (st.budget_bytes - pkt.len() as f64).max(0.0);
                st.sent.insert(item.key);
                sends.push((player, pkt));
            }
        }
    }

    let mut disconnected = Vec::new();
    let mut cached_hits: Vec<(Uuid, LodTileKey, Arc<[u8]>)> = Vec::new();
    let mut active_players: Vec<Uuid> = guard.players.keys().copied().collect();
    active_players.sort_unstable();

    for player_id in active_players {
        let Some(player) = guard
            .players
            .get(&player_id)
            .and_then(|st| st.player.upgrade())
        else {
            disconnected.push(player_id);
            continue;
        };
        let world = player.world();
        let cfg = world.level.distant_lod_config;
        if !cfg.is_enabled() {
            disconnected.push(player_id);
            continue;
        }
        pool_threads = pool_threads.max(cfg.effective_worker_threads());
        let rate = f64::from(cfg.effective_max_bytes_per_sec());
        let max_global_in_flight = pool_threads.max(1) * 4;

        let pos = player.position();
        let cx = (pos.x.floor() as i32) >> 4;
        let cz = (pos.z.floor() as i32) >> 4;
        let dim_uuid = world.uuid;
        let dim_name = world.dimension.minecraft_name.to_owned();

        let need_keys = plan_and_pop_player(
            guard,
            player_id,
            &player,
            &mut sends,
            now,
            rate,
            near_vd,
            (cx, cz),
            (dim_uuid, &dim_name),
        );

        for key in need_keys {
            if let Some(encoded) = guard.encoded_cache.get(&(dim_uuid, key)).cloned() {
                cached_hits.push((player_id, key, encoded));
            } else if IN_FLIGHT_JOBS.load(Ordering::Relaxed) < max_global_in_flight {
                if let Some(st) = guard.players.get_mut(&player_id) {
                    st.in_flight.insert(key);
                }
                IN_FLIGHT_JOBS.fetch_add(1, Ordering::Relaxed);
                jobs.push((
                    player_id,
                    dim_uuid,
                    dim_name.clone(),
                    Arc::clone(&world.level),
                    key,
                    near_vd,
                ));
            } else if let Some(st) = guard.players.get_mut(&player_id) {
                st.pending.push_front(key);
            }
        }
    }

    for (player_id, key, encoded) in cached_hits {
        if let Some(st) = guard.players.get_mut(&player_id)
            && let Some(player) = st.player.upgrade()
        {
            let pkt = encode_tile_packet(&st.dimension_id, key, near_vd, &encoded);
            st.budget_bytes = (st.budget_bytes - pkt.len() as f64).max(0.0);
            st.sent.insert(key);
            sends.push((player, pkt));
        }
    }

    for id in disconnected {
        guard.players.remove(&id);
    }
    HAS_VIEWERS.store(!guard.players.is_empty(), Ordering::Relaxed);
    (sends, jobs, pool_threads)
}

#[allow(clippy::too_many_arguments)]
fn plan_and_pop_player(
    guard: &mut LodStreamManager,
    player_id: Uuid,
    player: &Arc<Player>,
    sends: &mut Vec<(Arc<Player>, Vec<u8>)>,
    now: Instant,
    rate: f64,
    near_vd: u16,
    center: (i32, i32),
    dim: (Uuid, &str),
) -> Vec<LodTileKey> {
    let mut need_keys = Vec::new();
    let Some(st) = guard.players.get_mut(&player_id) else {
        return need_keys;
    };
    let dt = now.duration_since(st.last_refill).as_secs_f64().min(1.0);
    st.last_refill = now;
    st.budget_bytes = (st.budget_bytes + dt * rate).min(rate);

    let (dim_uuid, dim_name) = dim;
    if st.dimension != dim_uuid {
        sends.push((Arc::clone(player), encode_clear_packet(&st.dimension_id)));
        st.dimension = dim_uuid;
        dim_name.clone_into(&mut st.dimension_id);
        st.last_center = None;
        st.sent.clear();
        st.in_flight.clear();
        st.pending.clear();
    }

    let (cx, cz) = center;
    let should_replan = st.last_center.is_none_or(|(lx, lz)| {
        (cx - lx).abs() >= REPLAN_MOVE_CHUNKS || (cz - lz).abs() >= REPLAN_MOVE_CHUNKS
    });
    if should_replan {
        st.last_center = Some((cx, cz));
        let desired = plan_clipmap_tiles(cx, cz, near_vd, st.desired_distance, st.desired_min_cell);
        let desired_set: HashSet<LodTileKey> = desired.iter().copied().collect();
        st.sent.retain(|k| desired_set.contains(k));
        st.pending.clear();
        for key in desired {
            if !st.sent.contains(&key) && !st.in_flight.contains(&key) {
                st.pending.push_back(key);
            }
        }
    }

    let mut dispatched = 0usize;
    while dispatched < MAX_DISPATCH_PER_PLAYER_TICK && st.budget_bytes >= 2048.0 {
        let Some(key) = st.pending.pop_front() else {
            break;
        };
        if st.sent.contains(&key) || st.in_flight.contains(&key) {
            continue;
        }
        need_keys.push(key);
        dispatched += 1;
    }
    need_keys
}

/// Per-tick non-blocking scheduler: drains finished background LOD tiles and dispatches
/// nearest-first clipmap work within each player's bandwidth budget.
pub fn tick(server: &Server) {
    if !HAS_VIEWERS.load(Ordering::Relaxed) {
        return;
    }

    // 1. Drain tiles finished by background workers.
    let finished: Vec<CompletedTile> = {
        let mut q = COMPLETED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut *q)
        }
    };

    let now = Instant::now();
    let near_vd =
        std::num::NonZeroU16::from(server.advanced_config.networking.java.view_distance).get();
    let (sends, jobs, pool_threads) = {
        let mut guard = STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        collect_tick_work(&mut guard, finished, now, near_vd)
    };

    // 2. Send ready packets outside the manager lock.
    for (player, pkt) in sends {
        player.try_send_client_packet(&CCustomPayload::new(TILE_CHANNEL, &pkt));
    }

    // 3. Dispatch background SIMD LOD tile generation jobs.
    if !jobs.is_empty() {
        if let Some(pool) = ensure_pool(pool_threads.max(1)) {
            for (player_id, dimension, dimension_id, level, key, near_view_distance) in jobs {
                pool.spawn(move || {
                    let tile = level.sample_lod_tile(key);
                    if let Ok(wire) = tile.encode_wire() {
                        let encoded: Arc<[u8]> = wire.into();
                        COMPLETED
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(CompletedTile {
                                player_id,
                                dimension,
                                dimension_id,
                                key,
                                near_view_distance,
                                encoded,
                            });
                    }
                    IN_FLIGHT_JOBS.fetch_sub(1, Ordering::Relaxed);
                });
            }
        } else {
            IN_FLIGHT_JOBS.fetch_sub(jobs.len(), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use pumpkin_config::world::{DistantLodConfig, DistantLodPreset};
    use pumpkin_world::lod::LodTileKey;

    use super::{
        LOD_WIRE_VERSION, OP_CLEAR_DIMENSION, OP_TILE, clamp_request, decode_request,
        encode_clear_packet, encode_tile_packet,
    };

    #[test]
    fn request_decode_and_preset_clamping() -> Result<(), &'static str> {
        let raw = [LOD_WIRE_VERSION, 0x08, 0x00, 4]; // 2048 chunks, 4-block cells
        let req = decode_request(&raw).ok_or("valid request rejected")?;
        assert_eq!(req.desired_distance_chunks, 2048);
        assert_eq!(req.desired_min_cell_blocks, 4);

        let eco = DistantLodConfig {
            preset: DistantLodPreset::Eco,
            ..Default::default()
        };
        assert_eq!(clamp_request(req, eco), (1024, 16));

        let balanced = DistantLodConfig {
            preset: DistantLodPreset::Balanced,
            ..Default::default()
        };
        assert_eq!(clamp_request(req, balanced), (2048, 8));

        let ultra = DistantLodConfig {
            preset: DistantLodPreset::Ultra,
            ..Default::default()
        };
        assert_eq!(clamp_request(req, ultra), (2048, 4));

        let off = DistantLodConfig {
            preset: DistantLodPreset::Off,
            ..Default::default()
        };
        assert_eq!(clamp_request(req, off), (0, 16));
        Ok(())
    }

    #[test]
    fn tile_and_clear_packet_framing() -> Result<(), &'static str> {
        let key = LodTileKey {
            level: 3,
            tile_x: -7,
            tile_z: 12,
        };
        let pkt = encode_tile_packet("minecraft:overworld", key, 10, &[1, 2, 3, 4]);
        assert_eq!(pkt[0], LOD_WIRE_VERSION);
        assert_eq!(pkt[1], OP_TILE);
        let dlen = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
        assert_eq!(&pkt[4..4 + dlen], b"minecraft:overworld");
        let off = 4 + dlen;
        assert_eq!(pkt[off], 3);
        let tx = i32::from_be_bytes(
            pkt[off + 1..off + 5]
                .try_into()
                .map_err(|_| "missing tile_x")?,
        );
        let tz = i32::from_be_bytes(
            pkt[off + 5..off + 9]
                .try_into()
                .map_err(|_| "missing tile_z")?,
        );
        let near_vd = u16::from_be_bytes(
            pkt[off + 9..off + 11]
                .try_into()
                .map_err(|_| "missing near_vd")?,
        );
        let clen = u32::from_be_bytes(
            pkt[off + 11..off + 15]
                .try_into()
                .map_err(|_| "missing compressed len")?,
        );
        assert_eq!(tx, -7);
        assert_eq!(tz, 12);
        assert_eq!(near_vd, 10);
        assert_eq!(clen, 4);
        assert_eq!(&pkt[off + 15..], &[1, 2, 3, 4]);

        let clear = encode_clear_packet("minecraft:the_nether");
        assert_eq!(clear[0], LOD_WIRE_VERSION);
        assert_eq!(clear[1], OP_CLEAR_DIMENSION);
        let clear_len = u16::from_be_bytes([clear[2], clear[3]]) as usize;
        assert_eq!(&clear[4..4 + clear_len], b"minecraft:the_nether");
        Ok(())
    }
}
