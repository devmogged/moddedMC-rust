//! Transient public snapshots for registered block entities.
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_core::{
    block::entities::BlockEntity, entity::EntityBase, server::Server, world::World,
};
use pumpkin_protocol::java::client::play::CCustomPayload;
use pumpkin_util::math::position::BlockPos;
use serde_json::Value;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:block_entity_presentation";
const MAX_BYTES: usize = 4096;
const MAX_DISTANCE: u16 = 128;

struct Snapshot {
    entity: Weak<dyn BlockEntity>,
    kind: Cow<'static, str>,
    data: Option<Box<str>>,
    /// Unparsed JSON bytes from the last `publish` call so unchanged re-publishes skip JSON
    /// parsing and re-serialization. Cleared when `publish_variants` updates the entry.
    raw_data: Option<Box<[u8]>>,
    distance: u16,
    dirty: bool,
    viewers: Vec<(Uuid, bool)>,
    alternate: Option<Alternate>,
}

struct Alternate {
    data: Box<str>,
    audience: HashSet<[u8; 16]>,
    mode: u8,
    resolve: abi::PresentationViewer,
}

impl Alternate {
    fn applies(&self, player: &dyn EntityBase) -> bool {
        let mut viewer = [0; 16];
        // SAFETY: both the entity reference and output are live through this synchronous call.
        let resolved = unsafe {
            (self.resolve)(
                std::ptr::from_ref(&player).cast(),
                self.mode,
                &raw mut viewer,
            )
        };
        resolved && self.audience.contains(&viewer)
    }
}

type Snapshots = HashMap<(Uuid, BlockPos), Snapshot>;
static ACTIVE: LazyLock<Mutex<Snapshots>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

pub static TABLE: abi::BlockEntityPresentationV1Variants = abi::BlockEntityPresentationV1Variants {
    base: abi::BlockEntityPresentationV1 {
        size: size_of::<abi::BlockEntityPresentationV1Variants>(),
        publish,
    },
    publish_variants,
    send_viewer,
};

fn live_entity(world: &World, pos: BlockPos) -> Option<Arc<dyn BlockEntity>> {
    world
        .block_entities
        .get(&pos.chunk_position())?
        .get(&pos)
        .cloned()
}

fn kind(world: &World, pos: BlockPos) -> Option<Cow<'static, str>> {
    let state = world.get_block_state_id_if_loaded(&pos)?;
    if let Some(entry) = pumpkin_data::content::state(state.as_u32()) {
        return Some(Cow::Borrowed(entry.block.name));
    }
    let id = crate::read_block_id(world, &pos)?;
    crate::HOST
        .registry
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .block(&id)?;
    Some(Cow::Owned(id))
}

unsafe extern "C" fn publish(raw: WorldRef, pos: Pos, max_distance: u16, snapshot: Str) -> bool {
    if !(1..=MAX_DISTANCE).contains(&max_distance)
        || snapshot.len > MAX_BYTES
        || (snapshot.len != 0 && snapshot.ptr.is_null())
    {
        return false;
    }
    // SAFETY: the host lends the world and bounded snapshot bytes for this call.
    let (Some(world), raw_bytes) = (unsafe {
        (
            crate::content::world(raw),
            (snapshot.len != 0).then(|| snapshot.bytes()),
        )
    }) else {
        return false;
    };
    let block_pos = crate::content::block_pos(pos);
    let Some(entity) = live_entity(world, block_pos) else {
        return false;
    };
    if !*crate::content_pack::REPORT_MODELS {
        let Some(current_kind) = kind(world, block_pos) else {
            return false;
        };
        let active = crate::lock(&ACTIVE);
        if let Some(entry) = active.get(&(world.uuid, block_pos))
            && entry.can_reuse_publish(&entity, current_kind.as_ref(), max_distance, raw_bytes)
        {
            return true;
        }
    }
    // SAFETY: `snapshot` was validated above and stays borrowed for this call.
    let Ok(data) = (unsafe { read_data(snapshot) }) else {
        return false;
    };
    let raw_copy = raw_bytes.map(|bytes| bytes.to_vec().into_boxed_slice());
    store_live(
        world,
        block_pos,
        &entity,
        max_distance,
        data,
        raw_copy,
        None,
    )
}

unsafe extern "C" fn publish_variants(
    raw: WorldRef,
    pos: Pos,
    distance: u16,
    default: Str,
    alternate: Str,
    audience: *const [u8; 16],
    count: usize,
    mode: u8,
    resolve: abi::PresentationViewer,
) -> bool {
    if count > 65_536 || (count != 0 && audience.is_null()) {
        return false;
    }
    // SAFETY: the caller lends the world and bounded JSON and UUID slices for this call.
    let (Some(world), Ok(Some(default)), Ok(Some(alternate))) = (unsafe {
        (
            crate::content::world(raw),
            read_data(default),
            read_data(alternate),
        )
    }) else {
        return false;
    };
    let audience = if count == 0 {
        HashSet::new()
    } else {
        // SAFETY: the caller provides exactly count initialized identities.
        unsafe { std::slice::from_raw_parts(audience, count) }
            .iter()
            .copied()
            .collect()
    };
    let selected = (!audience.is_empty()).then_some(Alternate {
        data: alternate,
        audience,
        mode,
        resolve,
    });
    store(world, pos, distance, Some(default), selected)
}

unsafe extern "C" fn send_viewer(
    raw: WorldRef,
    pos: Pos,
    player: abi::EntityRef,
    snapshot: Str,
) -> bool {
    // SAFETY: the world, entity and snapshot are borrowed for the duration of the call.
    let (Some(world), Some(player), Ok(Some(data))) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(player).and_then(EntityBase::get_player),
            read_data(snapshot),
        )
    }) else {
        return false;
    };
    let pos = crate::content::block_pos(pos);
    if !std::ptr::eq(player.world().as_ref(), world)
        || player.as_java().is_none()
        || live_entity(world, pos).is_none()
    {
        return false;
    }
    let at = player.position();
    let delta = [
        at.x - (f64::from(pos.0.x) + 0.5),
        at.y - (f64::from(pos.0.y) + 0.5),
        at.z - (f64::from(pos.0.z) + 0.5),
    ];
    if delta.iter().map(|d| d * d).sum::<f64>() > 16.0 * 16.0 {
        return false;
    }
    let Some(kind) = kind(world, pos) else {
        return false;
    };
    let bytes = encode_packet(pos, &kind, true, Some(&data));
    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
    true
}

unsafe fn read_data(data: Str) -> Result<Option<Box<str>>, ()> {
    if data.len == 0 {
        return Ok(None);
    }
    if data.len > MAX_BYTES || data.ptr.is_null() {
        return Err(());
    }
    // SAFETY: the validated descriptor refers to borrowed bytes.
    let value: Value = serde_json::from_slice(unsafe { data.bytes() }).map_err(|_| ())?;
    if !value.is_object() {
        return Err(());
    }
    serde_json::to_string(&value)
        .map(|json| Some(json.into_boxed_str()))
        .map_err(|_| ())
}

fn encode_packet(pos: BlockPos, kind: &str, transient: bool, snapshot: Option<&str>) -> Vec<u8> {
    use std::io::Write as _;
    let mut bytes = Vec::with_capacity(96 + kind.len() + snapshot.map_or(4, str::len));
    let _ = write!(
        bytes,
        r#"{{"version":1,"x":{},"y":{},"z":{},"kind":"#,
        pos.0.x, pos.0.y, pos.0.z
    );
    let _ = serde_json::to_writer(&mut bytes, kind);
    if transient {
        bytes.extend_from_slice(br#","transient":true"#);
    }
    bytes.extend_from_slice(br#","snapshot":"#);
    if let Some(snapshot) = snapshot {
        bytes.extend_from_slice(snapshot.as_bytes());
    } else {
        bytes.extend_from_slice(b"null");
    }
    bytes.push(b'}');
    bytes
}

fn store(
    world: &World,
    pos: Pos,
    max_distance: u16,
    data: Option<Box<str>>,
    alternate: Option<Alternate>,
) -> bool {
    if !(1..=MAX_DISTANCE).contains(&max_distance) {
        return false;
    }
    let pos = crate::content::block_pos(pos);
    let Some(entity) = live_entity(world, pos) else {
        return false;
    };
    store_live(world, pos, &entity, max_distance, data, None, alternate)
}

fn store_live(
    world: &World,
    pos: BlockPos,
    entity: &Arc<dyn BlockEntity>,
    max_distance: u16,
    data: Option<Box<str>>,
    raw_data: Option<Box<[u8]>>,
    alternate: Option<Alternate>,
) -> bool {
    let Some(kind) = kind(world, pos) else {
        return false;
    };
    if *crate::content_pack::REPORT_MODELS
        && let Some(json) = data.as_deref()
        && let Ok(snapshot) = serde_json::from_str::<Value>(json)
        && let Some(sign) = snapshot.get("sign")
    {
        // Only the public appearance, never the sign text or other entity data.
        let report = serde_json::json!({
            "id": kind.as_ref(),
            "pos": [pos.0.x, pos.0.y, pos.0.z],
            "sprite": sign.get("sprite"),
            "editor": sign.get("editor"),
            "text_brightness": sign.get("text_brightness"),
        });
        tracing::info!("moddedmc: sign appearance {report}");
    }
    let entity = Arc::downgrade(entity);
    let mut active = crate::lock(&ACTIVE);
    HAS_ACTIVE.store(true, Ordering::Release);
    let entry = active.entry((world.uuid, pos)).or_insert_with(|| Snapshot {
        entity: entity.clone(),
        kind: kind.clone(),
        data: None,
        raw_data: None,
        distance: max_distance,
        dirty: false,
        viewers: Vec::new(),
        alternate: None,
    });
    entry.update(entity, kind, data, max_distance);
    entry.raw_data = raw_data;
    let same_alternate = match (&entry.alternate, &alternate) {
        (None, None) => true,
        (Some(before), Some(after)) => {
            before.data == after.data
                && before.audience == after.audience
                && before.mode == after.mode
                && std::ptr::fn_addr_eq(before.resolve, after.resolve)
        }
        _ => false,
    };
    if !same_alternate {
        entry.alternate = alternate;
        entry.dirty = true;
    }
    true
}

impl Snapshot {
    fn can_reuse_publish(
        &self,
        entity: &Arc<dyn BlockEntity>,
        kind: &str,
        distance: u16,
        raw_bytes: Option<&[u8]>,
    ) -> bool {
        std::ptr::eq(self.entity.as_ptr(), Arc::as_ptr(entity))
            && self.kind.as_ref() == kind
            && self.distance == distance
            && self.alternate.is_none()
            && self.raw_data.as_deref() == raw_bytes
            && self.data.is_some() == raw_bytes.is_some()
    }

    fn update(
        &mut self,
        entity: Weak<dyn BlockEntity>,
        kind: Cow<'static, str>,
        data: Option<Box<str>>,
        distance: u16,
    ) {
        if !Weak::ptr_eq(&self.entity, &entity)
            || self.kind != kind
            || self.data != data
            || self.distance != distance
        {
            self.entity = entity;
            self.kind = kind;
            self.data = data;
            self.distance = distance;
            self.dirty = true;
        }
    }

    fn in_range(&self, distance_sq: f64) -> bool {
        let distance = f64::from(self.distance);
        distance_sq <= distance * distance
    }

    fn delivery(
        &self,
        id: Uuid,
        tracked: bool,
        distance_sq: f64,
        live: bool,
        selected: bool,
    ) -> Option<bool> {
        if !tracked {
            return None;
        }
        let previous = self.viewers.iter().find(|(v, _)| *v == id).map(|(_, s)| *s);
        if live && self.in_range(distance_sq) {
            return (previous != Some(selected) || self.dirty).then_some(true);
        }
        previous.is_some().then_some(false)
    }

    fn packet(&self, pos: BlockPos, show: bool, selected: bool) -> Vec<u8> {
        let data = show
            .then(|| {
                if selected {
                    self.alternate.as_ref().map(|variant| variant.data.as_ref())
                } else {
                    self.data.as_deref()
                }
            })
            .flatten();
        encode_packet(pos, &self.kind, false, data)
    }
}

pub fn tick(server: &Server) {
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
        return;
    }
    let worlds = server.worlds.load();
    let world_players: Vec<_> = worlds
        .iter()
        .map(|world| {
            let players = world.players.load();
            let snapshot: Vec<_> = players
                .iter()
                .map(|player| {
                    (
                        player.gameprofile.id,
                        player.position(),
                        player.as_java().is_some(),
                        player.watched_section.load(),
                        Arc::clone(player),
                    )
                })
                .collect();
            (world.uuid, world, snapshot)
        })
        .collect();
    let mut chunk_ready_cache: HashMap<(Uuid, i32, i32), bool> = HashMap::new();
    let mut current = Vec::new();
    active.retain(|(world_id, pos), entry| {
        let Some((_, world, players)) = world_players.iter().find(|(id, _, _)| id == world_id)
        else {
            return false;
        };
        let chunk = pos.chunk_position();
        let live = entry.data.is_some()
            && world
                .block_entities
                .get(&chunk)
                .and_then(|chunk_map| {
                    chunk_map
                        .get(pos)
                        .map(|entity| std::ptr::eq(Arc::as_ptr(entity), entry.entity.as_ptr()))
                })
                .unwrap_or(false);
        current.clear();
        let mut update = None;
        let mut alternate = None;
        let mut clear = None;
        for (id, at, is_java, watched, player) in players {
            let id = *id;
            let at = *at;
            let dx = at.x - (f64::from(pos.0.x) + 0.5);
            let dy = at.y - (f64::from(pos.0.y) + 0.5);
            let dz = at.z - (f64::from(pos.0.z) + 0.5);
            let distance_sq = dx.mul_add(dx, dy.mul_add(dy, dz * dz));
            let in_range = live && entry.in_range(distance_sq);
            if !in_range && !entry.viewers.iter().any(|(v, _)| *v == id) {
                continue;
            }
            let tracked = *is_java
                && watched.is_within_distance(chunk.x, chunk.y)
                && *chunk_ready_cache
                    .entry((id, chunk.x, chunk.y))
                    .or_insert_with(|| crate::lock(&player.chunk_sender).is_chunk_ready(&chunk));
            let visible = in_range && tracked;
            let selected = visible
                && entry
                    .alternate
                    .as_ref()
                    .is_some_and(|alternate| alternate.applies(player.as_ref()));
            if visible {
                current.push((id, selected));
            }
            if let Some(show) = entry.delivery(id, tracked, distance_sq, live, selected) {
                let bytes = (if !show {
                    &mut clear
                } else if selected {
                    &mut alternate
                } else {
                    &mut update
                })
                .get_or_insert_with(|| entry.packet(*pos, show, selected));
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
            }
        }
        std::mem::swap(&mut entry.viewers, &mut current);
        entry.dirty = false;
        live
    });
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
    }
    if active.capacity() > 64 && active.len().saturating_mul(4) < active.capacity() {
        active.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use pumpkin_core::block::entities::sign::SignBlockEntity;

    use super::*;

    #[test]
    fn unchanged_publish_requires_the_current_logical_kind() {
        let entity: Arc<dyn BlockEntity> = Arc::new(SignBlockEntity::empty(BlockPos::ZERO));
        let standing = "farmersdelight:canvas_sign";
        let wall = "farmersdelight:canvas_wall_sign";
        let appearance = r#"{"sign":{"text_brightness":0.6}}"#;
        let raw = appearance.as_bytes();
        let mut entry = Snapshot {
            entity: Arc::downgrade(&entity),
            kind: Cow::Borrowed(standing),
            data: Some(appearance.into()),
            raw_data: Some(raw.into()),
            distance: 64,
            dirty: false,
            viewers: Vec::new(),
            alternate: None,
        };

        assert!(entry.can_reuse_publish(&entity, standing, 64, Some(raw)));
        assert!(!entry.can_reuse_publish(&entity, wall, 64, Some(raw)));
        assert!(!entry.can_reuse_publish(&entity, standing, 65, Some(raw)));
        assert!(!entry.can_reuse_publish(&entity, standing, 64, Some(b"{}")));
        let other: Arc<dyn BlockEntity> = Arc::new(SignBlockEntity::empty(BlockPos::ZERO));
        assert!(!entry.can_reuse_publish(&other, standing, 64, Some(raw)));

        // Normal store updates the logical kind even when appearance and
        // the native sign object are unchanged.
        entry.update(
            Arc::downgrade(&entity),
            Cow::Borrowed(wall),
            Some(appearance.into()),
            64,
        );
        assert!(entry.dirty);
        assert_eq!(entry.kind.as_ref(), wall);
        assert!(entry.can_reuse_publish(&entity, wall, 64, Some(raw)));
        assert!(!entry.can_reuse_publish(&entity, standing, 64, Some(raw)));
    }
}
