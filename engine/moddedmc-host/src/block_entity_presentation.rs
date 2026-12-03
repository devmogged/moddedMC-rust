//! Transient public snapshots for registered block entities.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, Weak},
};

use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_core::{block::entities::BlockEntity, server::Server, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;
use pumpkin_util::math::position::BlockPos;
use serde_json::{Value, json};
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:block_entity_presentation";
const MAX_BYTES: usize = 4096;
const MAX_DISTANCE: u16 = 128;

struct Snapshot {
    entity: Weak<dyn BlockEntity>,
    kind: String,
    data: Option<Value>,
    distance: u16,
    dirty: bool,
    viewers: HashSet<Uuid>,
}

type Snapshots = HashMap<(Uuid, BlockPos), Snapshot>;
static ACTIVE: LazyLock<Mutex<Snapshots>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub static TABLE: abi::BlockEntityPresentationV1 = abi::BlockEntityPresentationV1 {
    size: size_of::<abi::BlockEntityPresentationV1>(),
    publish,
};

fn live_entity(world: &World, pos: BlockPos) -> Option<Arc<dyn BlockEntity>> {
    world
        .block_entities
        .get(&pos.chunk_position())?
        .get(&pos)
        .cloned()
}

fn kind(world: &World, pos: BlockPos) -> Option<String> {
    let state = world.get_block_state_id_if_loaded(&pos)?;
    if let Some(entry) = pumpkin_data::content::state(state.as_u32()) {
        return Some(entry.block.name.to_owned());
    }
    let id = crate::read_block_id(world, &pos)?;
    crate::HOST
        .registry
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .block(&id)?;
    Some(id)
}

unsafe extern "C" fn publish(raw: WorldRef, pos: Pos, max_distance: u16, snapshot: Str) -> bool {
    if !(1..=MAX_DISTANCE).contains(&max_distance) || snapshot.len > MAX_BYTES {
        return false;
    }
    // SAFETY: the world and snapshot are borrowed for this call.
    let (Some(world), bytes) = (unsafe { (crate::content::world(raw), snapshot.bytes()) }) else {
        return false;
    };
    let pos = crate::content::block_pos(pos);
    let Some(entity) = live_entity(world, pos) else {
        return false;
    };
    let Some(kind) = kind(world, pos) else {
        return false;
    };
    let data = if bytes.is_empty() {
        None
    } else {
        let Ok(value @ Value::Object(_)) = serde_json::from_slice(bytes) else {
            return false;
        };
        Some(value)
    };
    let entity = Arc::downgrade(&entity);
    let mut active = crate::lock(&ACTIVE);
    let entry = active.entry((world.uuid, pos)).or_insert_with(|| Snapshot {
        entity: entity.clone(),
        kind: kind.clone(),
        data: None,
        distance: max_distance,
        dirty: false,
        viewers: HashSet::new(),
    });
    entry.update(entity, kind, data, max_distance);
    true
}

impl Snapshot {
    fn update(
        &mut self,
        entity: Weak<dyn BlockEntity>,
        kind: String,
        data: Option<Value>,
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

    fn delivery(&self, id: Uuid, tracked: bool, distance_sq: f64, live: bool) -> Option<bool> {
        if !tracked {
            return None;
        }
        let previous = self.viewers.contains(&id);
        if live && self.in_range(distance_sq) {
            return (!previous || self.dirty).then_some(true);
        }
        previous.then_some(false)
    }

    fn packet(&self, pos: BlockPos, show: bool) -> Vec<u8> {
        json!({
            "version": 1,
            "x": pos.0.x,
            "y": pos.0.y,
            "z": pos.0.z,
            "kind": self.kind,
            "snapshot": if show { self.data.as_ref() } else { None },
        })
        .to_string()
        .into_bytes()
    }
}

pub fn tick(server: &Server) {
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        return;
    }
    let worlds = server.worlds.load();
    active.retain(|(world_id, pos), entry| {
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let live = entry.data.is_some()
            && live_entity(world, *pos)
                .is_some_and(|entity| Weak::ptr_eq(&entry.entity, &Arc::downgrade(&entity)));
        let chunk = pos.chunk_position();
        let players = world.players.load();
        let mut current = HashSet::new();
        let mut update = None;
        let mut clear = None;
        for player in players.iter() {
            let id = player.gameprofile.id;
            let tracked = player.as_java().is_some()
                && player
                    .watched_section
                    .load()
                    .is_within_distance(chunk.x, chunk.y)
                && crate::lock(&player.chunk_sender).is_chunk_ready(&chunk);
            let at = player.position();
            let dx = at.x - (f64::from(pos.0.x) + 0.5);
            let dy = at.y - (f64::from(pos.0.y) + 0.5);
            let dz = at.z - (f64::from(pos.0.z) + 0.5);
            let distance_sq = dx.mul_add(dx, dy.mul_add(dy, dz * dz));
            if live && tracked && entry.in_range(distance_sq) {
                current.insert(id);
            }
            if let Some(show) = entry.delivery(id, tracked, distance_sq, live) {
                let bytes = (if show { &mut update } else { &mut clear })
                    .get_or_insert_with(|| entry.packet(*pos, show));
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
            }
        }
        entry.viewers = current;
        entry.dirty = false;
        live
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_only_to_tracking_viewers_in_range_and_resends_changes() {
        let near = Uuid::new_v4();
        let far = Uuid::new_v4();
        let loading = Uuid::new_v4();
        // A weak trait object can be made from an expired concrete allocation.
        let entity: Weak<dyn BlockEntity> =
            Weak::<pumpkin_core::block::entities::content::ContentBlockEntity>::new();
        let mut entry = Snapshot {
            entity,
            kind: "example:station".into(),
            data: Some(json!({"crop": 1})),
            distance: 16,
            dirty: true,
            viewers: HashSet::new(),
        };
        assert_eq!(entry.delivery(near, true, 25.0, true), Some(true));
        assert_eq!(entry.delivery(far, true, 289.0, true), None);
        assert_eq!(entry.delivery(loading, false, 25.0, true), None);
        entry.viewers.insert(near);
        entry.dirty = false;
        assert_eq!(entry.delivery(near, true, 25.0, true), None);
        assert_eq!(entry.delivery(loading, true, 25.0, true), Some(true));
        entry.update(
            entry.entity.clone(),
            entry.kind.clone(),
            Some(json!({"crop": 1})),
            16,
        );
        assert_eq!(entry.delivery(near, true, 25.0, true), None);
        entry.update(
            entry.entity.clone(),
            entry.kind.clone(),
            Some(json!({"crop": 2})),
            16,
        );
        assert_eq!(entry.delivery(near, true, 25.0, true), Some(true));
        assert_eq!(entry.delivery(far, true, 289.0, true), None);
        assert_eq!(entry.delivery(near, true, 289.0, true), Some(false));
    }
}
