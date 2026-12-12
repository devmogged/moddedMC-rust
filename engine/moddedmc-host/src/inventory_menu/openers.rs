use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Arc, LazyLock, Mutex, Weak},
};

use moddedmc_api::abi::{Pos, WorldRef};
use pumpkin_core::{block::entities::content::ContentBlockEntity, world::World};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

use crate::{content, lock};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Anchor {
    world: Uuid,
    pos: BlockPos,
    incarnation: u64,
}

#[derive(Default)]
struct Viewers {
    active: HashMap<Anchor, HashMap<Uuid, usize>>,
    changed: HashMap<(Uuid, BlockPos), Weak<World>>,
}

impl Viewers {
    fn begin(&mut self, anchor: Anchor, player: Uuid) -> bool {
        let count = self
            .active
            .entry(anchor)
            .or_default()
            .entry(player)
            .or_default();
        *count += 1;
        *count == 1
    }

    fn end(&mut self, anchor: Anchor, player: Uuid) -> bool {
        let Entry::Occupied(mut site) = self.active.entry(anchor) else {
            return false;
        };
        let Entry::Occupied(mut lease) = site.get_mut().entry(player) else {
            return false;
        };
        if *lease.get() > 1 {
            *lease.get_mut() -= 1;
            return false;
        }
        lease.remove();
        if site.get().is_empty() {
            site.remove();
        }
        true
    }

    fn count(&self, anchor: Anchor) -> u32 {
        self.active.get(&anchor).map_or(0, |players| {
            u32::try_from(players.len()).unwrap_or(u32::MAX)
        })
    }

    fn notify(&mut self, anchor: Anchor, world: Weak<World>) {
        self.changed.insert((anchor.world, anchor.pos), world);
        HAS_CHANGED_VIEWERS.store(true, std::sync::atomic::Ordering::Release);
    }
}

static VIEWERS: LazyLock<Mutex<Viewers>> = LazyLock::new(Mutex::default);
static HAS_CHANGED_VIEWERS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(super) struct Viewer {
    anchor: Anchor,
    player: Uuid,
    world: Weak<World>,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut viewers = lock(&VIEWERS);
        if viewers.end(self.anchor, self.player) {
            viewers.notify(self.anchor, self.world.clone());
        }
    }
}

fn loaded_incarnation(world: &World, pos: BlockPos) -> Option<u64> {
    let entities = world.block_entities.get(&pos.chunk_position())?;
    let entity = entities
        .get(&pos)?
        .as_any()
        .downcast_ref::<ContentBlockEntity>()?;
    Some(entity.incarnation())
}

pub(super) fn track(
    world: &Arc<World>,
    pos: Pos,
    incarnation: u64,
    player: Uuid,
) -> Option<Viewer> {
    let pos = content::block_pos(pos);
    if loaded_incarnation(world, pos)? != incarnation {
        return None;
    }
    let anchor = Anchor {
        world: world.uuid,
        pos,
        incarnation,
    };
    let world = Arc::downgrade(world);
    let mut viewers = lock(&VIEWERS);
    if viewers.begin(anchor, player) {
        viewers.notify(anchor, world.clone());
    }
    Some(Viewer {
        anchor,
        player,
        world,
    })
}

pub(super) unsafe extern "C" fn count(raw: WorldRef, pos: Pos) -> u32 {
    // SAFETY: the world is borrowed for the synchronous count.
    let Some(world) = (unsafe { content::world(raw) }) else {
        return 0;
    };
    let pos = content::block_pos(pos);
    let Some(incarnation) = loaded_incarnation(world, pos) else {
        return 0;
    };
    lock(&VIEWERS).count(Anchor {
        world: world.uuid,
        pos,
        incarnation,
    })
}

pub fn tick() {
    if !HAS_CHANGED_VIEWERS.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    // Menu drops can run under a screen lock. Publish redstone updates from the game tick.
    let changed = std::mem::take(&mut lock(&VIEWERS).changed);
    for ((_, pos), world) in changed {
        let Some(world) = world.upgrade() else {
            continue;
        };
        let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
            continue;
        };
        let block = state.to_block();
        world.update_neighbors_at(&pos, block, None);
        world.update_neighbors_at(&pos.down(), block, None);
    }
}
