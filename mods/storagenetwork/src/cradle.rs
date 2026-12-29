//! The Storage Cradle exposes the contents of its nine removable items to the network.
//! The block owns the carriers. A menu or a display is only a view of that record.

pub(crate) mod storage;
pub use storage::{Edit, View, plan, view};

use crate::{RUNTIME, Runtime, blocks, comparator, holder_menu};
use moddedmc_api::{
    InterfaceUnavailable, Pos, containers,
    content::{self, ContentEvent, EntitySnapshot, World},
    inventory_menu, multi_entity_cas, services,
    stacks::{self, ItemDisplay, StacksExtension},
};
use std::collections::{HashMap, HashSet};
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const ID: &str = {
    let [id] = crate::release_machine_owners::CRADLE;
    id
};
pub fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require()?.require_extension(StacksExtension::Match)?;
    stacks::require_displays()?;
    services::require_host()?;
    inventory_menu::require_managed()?.require_limits()?;
    inventory_menu::require_durable_checkpoint()?;
    containers::require_content_inventory_transfer()?;
    multi_entity_cas::require()?;
    multi_entity_cas::require_archive()?;
    Ok(())
}

fn snapshot(world: World<'_>, site: Pos) -> Option<EntitySnapshot> {
    let snap = world.entity_snapshot(site)?;
    (snap.incarnation != 0 && blocks::kind(RUNTIME.get()?.content, snap.state)?.0.id == ID)
        .then_some(snap)
}

pub fn contents(nbt: &[u8]) -> Option<Vec<Vec<u8>>> {
    Some(storage::holders(nbt)?.into_iter().flatten().collect())
}

pub fn readable(world: World<'_>, site: Pos) -> bool {
    snapshot(world, site)
        .and_then(|snap| contents(&snap.nbt))
        .is_some_and(|carriers| carriers.iter().all(|item| storage::accepts(item)))
}

impl Edit {
    /// Only queue side effects for committed replacements, never for a simulation.
    pub fn settle(&self, world: World<'_>, committed: bool) -> bool {
        if committed {
            mark(world, self.position);
        }
        committed
    }

    pub fn commit(&self, world: World<'_>) -> bool {
        self.settle(
            world,
            world.compare_entity(self.position, &self.before, &self.after),
        )
    }

    pub fn with_archive(
        &self,
        world: World<'_>,
        archive: moddedmc_api::block_output::ArchiveEdit<'_>,
    ) -> bool {
        self.settle(
            world,
            multi_entity_cas::require_archive()
                .is_ok_and(|cas| cas.compare_archive(world, &[self.participant()], archive)),
        )
    }
}

type DisplayIds = [Option<i32>; storage::HOLDERS];
static DISPLAYS: LazyLock<Mutex<HashMap<String, HashMap<Pos, DisplayIds>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static DIRTY: LazyLock<Mutex<HashMap<String, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_DIRTY: AtomicBool = AtomicBool::new(false);

pub(super) fn mark(world: World<'_>, site: Pos) {
    if let Some(dimension) = world.dimension_id()
        && let Ok(mut dirty) = DIRTY.lock()
    {
        dirty.entry(dimension.into()).or_default().insert(site);
        HAS_DIRTY.store(true, Ordering::Release);
    }
    comparator::mark_dimension(world);
}

pub fn tick(api: Runtime, world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_DIRTY.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut due = if HAS_DIRTY.load(Ordering::Acquire) {
        DIRTY
            .lock()
            .ok()
            .and_then(|mut queue| {
                let removed = queue.remove(dimension);
                HAS_DIRTY.store(!queue.is_empty(), Ordering::Release);
                removed
            })
            .unwrap_or_default()
    } else {
        HashSet::new()
    };
    for event in events {
        if event.reason != content::NEIGHBOR_CHANGED
            && [event.state, event.previous].into_iter().any(|state| {
                blocks::kind(api.content, state).is_some_and(|(block, _)| block.id == ID)
            })
        {
            due.insert(event.position);
        }
    }
    if due.is_empty() {
        return;
    }
    let Ok(displays) = stacks::require_displays() else {
        return;
    };
    for site in due {
        let mut ids = DISPLAYS
            .lock()
            .ok()
            .and_then(|mut map| map.get_mut(dimension)?.remove(&site))
            .unwrap_or_default();
        let snap = snapshot(world, site);
        let items = snap
            .as_ref()
            .and_then(|snap| storage::holders(&snap.nbt))
            .unwrap_or_default();
        for (index, (id, item)) in ids.iter_mut().zip(&items).enumerate() {
            let Some(item) = item else {
                if let Some(previous) = id.take() {
                    displays.remove(world, previous);
                }
                continue;
            };
            if id.is_some_and(|id| displays.set_item(world, id, item)) {
                continue;
            }
            let half = std::f32::consts::FRAC_1_SQRT_2;
            *id = displays.spawn_item(
                world,
                item,
                &ItemDisplay {
                    position: [
                        f64::from(site.x) + ((index % 3) as f64 + 0.5) / 3.,
                        f64::from(site.y) + 1.001,
                        f64::from(site.z) + ((index / 3) as f64 + 0.5) / 3.,
                    ],
                    rotation: [half, 0., 0., half],
                    scale: 0.28,
                    context: 8,
                    interpolation: 0,
                },
            );
        }
        if ids.iter().any(Option::is_some)
            && let Ok(mut map) = DISPLAYS.lock()
        {
            map.entry(dimension.into()).or_default().insert(site, ids);
        }
        if let Some(snap) = snap {
            holder_menu::refresh(world, site, &snap, items);
        }
    }
}
