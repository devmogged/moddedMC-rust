//! Common ownership, rendering and settlement for paid moving terrain.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::{BlockDisplay, NativeTerrainCell},
    block_displays,
    content::{self, World},
    entities::{self, Entity},
    native_entity::{self, ActorKind, Spawn},
};
use serde::{Deserialize, Serialize};

pub type Key = (&'static str, [u8; 16]);

#[derive(Serialize, Deserialize)]
pub struct Component {
    pub offset: [i32; 3],
    pub state: String,
}

pub fn snapshot(
    world: World<'_>,
    root: Pos,
    cells: &[NativeTerrainCell],
) -> Option<Vec<Component>> {
    let content = content::require().ok()?;
    cells
        .iter()
        .map(|cell| {
            if world.block_state(cell.position) != Some(cell.state)
                || world.block_entity(cell.position).is_some()
            {
                return None;
            }
            Some(Component {
                offset: [
                    cell.position.x - root.x,
                    cell.position.y - root.y,
                    cell.position.z - root.z,
                ],
                state: content.describe_state(cell.state)?,
            })
        })
        .collect()
}

pub fn takeoff(
    world: World<'_>,
    source: Entity<'_>,
    kind: ActorKind,
    position: [f64; 3],
    data: &[u8],
    cells: &[NativeTerrainCell],
    require_mob_griefing: bool,
) -> Option<bool> {
    let capture = native_entity::require()
        .ok()?
        .require_terrain_capture()
        .ok()?;
    let mut uuid: [u8; 16] = rand::random();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    Some(capture.capture(
        world,
        source,
        kind,
        &Spawn {
            uuid,
            position,
            width: 0.99,
            height: 0.99,
            physics: false,
            data,
        },
        cells,
        require_mob_griefing,
    ))
}

pub struct Views(Vec<Option<i32>>);

impl Views {
    pub fn new(len: usize) -> Self {
        Self(vec![None; len])
    }

    pub fn draw(
        &mut self,
        world: World<'_>,
        blocks: &[Component],
        pose: impl Fn(&Component) -> BlockDisplay,
    ) {
        let (Ok(displays), Ok(content)) = (block_displays::require(), content::require()) else {
            return;
        };
        for (stored, block) in self.0.iter_mut().zip(blocks) {
            let display = pose(block);
            if !stored.is_some_and(|id| displays.update(world, id, &display)) {
                *stored = content
                    .state(&block.state)
                    .and_then(|state| displays.spawn(world, state, &display));
            }
        }
    }

    pub fn remove(self, world: World<'_>) {
        if let Ok(displays) = block_displays::require() {
            for id in self.0.into_iter().flatten() {
                displays.remove(world, id);
            }
        }
    }
}

struct Landing {
    actor: i32,
    raw: Vec<u8>,
    states: Vec<NativeTerrainCell>,
}

static SETTLING: LazyLock<Mutex<HashMap<Key, Landing>>> = LazyLock::new(Mutex::default);
static HAS_SETTLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn queue_landing(key: Key, actor: i32, raw: Vec<u8>, states: Vec<NativeTerrainCell>) {
    SETTLING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key)
        .or_insert(Landing { actor, raw, states });
    HAS_SETTLING.store(true, std::sync::atomic::Ordering::Release);
}

pub fn cancel_landing(key: Key) {
    let mut map = SETTLING.lock().unwrap_or_else(PoisonError::into_inner);
    map.remove(&key);
    if map.is_empty() {
        HAS_SETTLING.store(false, std::sync::atomic::Ordering::Release);
    }
}

pub fn settle_ready(world: World<'_>) {
    if !HAS_SETTLING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Ok(entities), Ok(actors)) = (
        world.dimension_id(),
        entities::require(),
        native_entity::require(),
    ) else {
        return;
    };
    let Ok(capture) = actors.require_terrain_capture() else {
        return;
    };
    let entries = {
        let mut map = SETTLING.lock().unwrap_or_else(PoisonError::into_inner);
        let entries = map
            .extract_if(|(dim, _), _| *dim == dimension)
            .collect::<Vec<_>>();
        if map.is_empty() {
            HAS_SETTLING.store(false, std::sync::atomic::Ordering::Release);
        }
        entries
    };
    for ((_, uuid), landing) in entries {
        entities.with_entity(world, landing.actor, |actor| {
            capture.settle_loot(world, actor, uuid, &landing.raw, &landing.states);
        });
        // On refusal the real actor may retry outside its frame callback.
    }
}
