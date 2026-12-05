//! Keep the chunk-loader recruit subclasses running while away from players.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    chunks::{self, ChunkTicket, ChunkTickets},
    content::World,
    entities::Entity,
};

use crate::{MOBS, model::Class};

const LEASE_TIMEOUT: u64 = 200;
static TICKETS: OnceLock<ChunkTickets> = OnceLock::new();
static LEASES: Mutex<Option<HashMap<[u8; 16], Lease>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Chunk {
    dimension: &'static str,
    x: i32,
    z: i32,
}

struct Lease {
    chunk: Chunk,
    refreshed: u64,
    _ticket: ChunkTicket,
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    if crate::config::chunk_loading() {
        let _ = TICKETS.set(chunks::require_tickets("recruits")?);
    }
    Ok(())
}

// AbstractChunkLoaderEntity is the superclass of Messenger and AbstractLeader
// (Commander/PatrolLeader and Captain), not every ICompanion implementation.
fn loads_chunks(class: Class) -> bool {
    matches!(
        class,
        Class::Messenger | Class::PatrolLeader | Class::Captain
    )
}

fn chunk_at(dimension: &'static str, position: [f64; 3]) -> Chunk {
    Chunk {
        dimension,
        x: (position[0].floor() as i32).div_euclid(16),
        z: (position[2].floor() as i32).div_euclid(16),
    }
}

pub(crate) fn refresh(world: World<'_>, mob: Entity<'_>, class: Class, now: u64) {
    if !loads_chunks(class) {
        return;
    }
    let (Some(tickets), Some(dimension), Some(view), Some(uuid)) = (
        TICKETS.get(),
        world.dimension_id(),
        mob.view(),
        MOBS.get().and_then(|mobs| mobs.uuid(mob)),
    ) else {
        return;
    };
    let chunk = chunk_at(dimension, view.position);
    let mut guard = LEASES.lock().unwrap_or_else(PoisonError::into_inner);
    let leases = guard.get_or_insert_with(HashMap::new);
    if let Some(lease) = leases.get_mut(&uuid) {
        lease.refreshed = now;
        if lease.chunk == chunk {
            return;
        }
    }
    // Acquire the replacement before dropping the old lease. Retain the old
    // chunk if the host refuses the request so movement can retry next tick.
    if let Some(ticket) = tickets.acquire(chunk.dimension, chunk.x, chunk.z, 1, true) {
        leases.insert(
            uuid,
            Lease {
                chunk,
                refreshed: now,
                _ticket: ticket,
            },
        );
    }
}

pub(crate) fn release(mob: Entity<'_>) {
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    if let Some(leases) = LEASES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        leases.remove(&uuid);
    }
}

fn expired(refreshed: u64, now: u64) -> bool {
    now.saturating_sub(refreshed) > LEASE_TIMEOUT
}

pub(crate) fn sweep(now: u64) {
    if now.is_multiple_of(100)
        && let Some(leases) = LEASES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        // Covers non-death removal (despawn, disband, administrative discard).
        leases.retain(|_, lease| !expired(lease.refreshed, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_source_chunk_loader_subclasses_hold_tickets() {
        assert_eq!(
            crate::model::CLASSES
                .into_iter()
                .filter(|class| loads_chunks(*class))
                .collect::<Vec<_>>(),
            [Class::Messenger, Class::PatrolLeader, Class::Captain]
        );
    }

    #[test]
    fn ticket_coordinates_floor_negative_positions_and_track_dimension() {
        let chunk = chunk_at("minecraft:overworld", [-0.1, 64., -16.1]);
        assert_eq!((chunk.x, chunk.z), (-1, -2));
        assert_ne!(chunk, chunk_at("minecraft:the_nether", [-0.1, 64., -16.1]));
        assert!(!expired(10, 210));
        assert!(expired(10, 211));
    }
}
