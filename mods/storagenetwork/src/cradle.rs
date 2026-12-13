//! The Storage Cradle exposes the contents of its nine removable items to the network.
//! The block owns the carriers. A menu or a display is only a view of that record.

mod storage;
pub use storage::{Edit, View, plan, view};

use crate::{OPERATIONS, RUNTIME, Runtime, blocks, comparator, craft, within_reach};
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, containers,
    content::{self, ContentEvent, EntitySnapshot, World},
    inventory_menu::{self, Access, ManagedChange, ManagedSlots, Validity},
    multi_entity_cas, services,
    stacks::{self, ItemDisplay, StacksExtension},
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

pub const ID: &str = "storagenetwork:cradle";
const SLOTS: usize = 27;
const HOLDER: [usize; storage::HOLDERS] = [3, 4, 5, 12, 13, 14, 21, 22, 23];
const CONTEXT: usize = 3 * size_of::<i32>() + size_of::<u64>();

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

fn inventory_id(incarnation: u64) -> u64 {
    (incarnation & 0x00ff_ffff_ffff_ffff) | (0x43 << 56)
}

fn access() -> [Access; SLOTS] {
    let mut access = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    for slot in HOLDER {
        access[slot] = Access {
            take: true,
            insert: true,
        };
    }
    access
}

fn image(holders: storage::Slots) -> Vec<Option<Vec<u8>>> {
    let mut slots = vec![None; SLOTS];
    for (slot, item) in HOLDER.into_iter().zip(holders) {
        slots[slot] = item;
    }
    slots
}

pub fn open(player: &Player<'_>, world: World<'_>, site: Pos) -> bool {
    let (Some((managed, kind)), Some(snap), Some(dimension)) = (
        craft::managed(),
        snapshot(world, site),
        world.dimension_id(),
    ) else {
        return false;
    };
    if !within_reach(player, dimension, site) {
        return false;
    }
    let mut context = Vec::with_capacity(CONTEXT);
    for coord in [site.x, site.y, site.z] {
        context.extend(coord.to_le_bytes());
    }
    context.extend(snap.incarnation.to_le_bytes());
    managed.open_limited(
        player,
        kind,
        inventory_id(snap.incarnation),
        "Network Storage Cradle",
        ManagedSlots {
            world,
            access: &access(),
            controls: &[],
            context: &context,
        },
        &[1; SLOTS],
        || {
            let current = snapshot(world, site)?;
            if current.incarnation != snap.incarnation {
                return None;
            }
            Some(image(storage::holders(&current.nbt)?))
        },
    )
}

pub fn is_view(context: &[u8]) -> bool {
    context.len() == CONTEXT
}

fn current(world: World<'_>, inventory: u64, context: &[u8]) -> Option<(Pos, EntitySnapshot)> {
    let site = Pos {
        x: i32::from_le_bytes(context.get(..4)?.try_into().ok()?),
        y: i32::from_le_bytes(context.get(4..8)?.try_into().ok()?),
        z: i32::from_le_bytes(context.get(8..12)?.try_into().ok()?),
    };
    let incarnation = u64::from_le_bytes(context.get(12..)?.try_into().ok()?);
    let snap = snapshot(world, site)?;
    (inventory == inventory_id(incarnation) && snap.incarnation == incarnation)
        .then_some((site, snap))
}

pub fn valid(view: Validity<'_>) -> bool {
    current(view.world, view.inventory, view.context).is_some_and(|(site, _)| {
        view.world
            .dimension_id()
            .is_some_and(|dimension| within_reach(&view.player, dimension, site))
    })
}

pub fn route(context: &[u8], _: &[u8]) -> u64 {
    if is_view(context) {
        HOLDER.iter().fold(0, |mask, slot| mask | (1 << slot))
    } else {
        0
    }
}

pub fn accepts(slot: u8, bytes: &[u8]) -> bool {
    HOLDER.contains(&usize::from(slot)) && storage::accepts(bytes)
}

pub fn changed(mut event: ManagedChange<'_>) {
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let world = event.change.world;
    let Some((site, snap)) = current(world, event.change.inventory, event.context) else {
        return;
    };
    let Some(before) = event
        .change
        .before_slots()
        .map(|slots| slots.collect::<Vec<_>>())
    else {
        return;
    };
    let after: Vec<_> = event.change.slots().collect();
    let Some(mut holders) = storage::holders(&snap.nbt) else {
        return;
    };
    if event.change.overflow().len() != 0
        || before.len() != SLOTS
        || after.len() != SLOTS
        || (0..SLOTS).any(|slot| {
            !HOLDER.contains(&slot) && (before[slot].is_some() || after[slot].is_some())
        })
    {
        return;
    }
    for (saved, slot) in holders.iter_mut().zip(HOLDER) {
        // A cable can have changed a disk while a click was in flight. Never turn
        // the old client-visible cartridge into the source of a second withdrawal.
        if !craft::same_stack(saved.as_deref(), before[slot]) {
            return;
        }
        if !craft::same_stack(before[slot], after[slot]) {
            if after[slot].is_some_and(|bytes| !storage::accepts(bytes)) {
                return;
            }
            *saved = after[slot].map(<[u8]>::to_vec);
        }
    }
    if let Some(replacement) = storage::encode(&snap.nbt, &holders)
        && event.commit_block_entity(site, &snap, &replacement)
    {
        mark(world, site);
    }
}

pub fn contents(nbt: &[u8]) -> Option<Vec<Vec<u8>>> {
    Some(storage::holders(nbt)?.into_iter().flatten().collect())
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

fn mark(world: World<'_>, site: Pos) {
    if let Some(dimension) = world.dimension_id()
        && let Ok(mut dirty) = DIRTY.lock()
    {
        dirty.entry(dimension.into()).or_default().insert(site);
    }
    comparator::mark_dimension(world);
}

pub fn tick(api: Runtime, world: World<'_>, events: &[ContentEvent]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut due = DIRTY
        .lock()
        .ok()
        .and_then(|mut queue| queue.remove(dimension))
        .unwrap_or_default();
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
        if let Some(snap) = snap
            && let Some((managed, kind)) = craft::managed()
        {
            let id = inventory_id(snap.incarnation);
            if managed.is_open(world, kind, id) {
                managed.mutate(world, kind, id, &access(), &image(items), || {
                    snapshot(world, site).is_some_and(|live| {
                        live.incarnation == snap.incarnation && live.nbt == snap.nbt
                    })
                });
            }
        }
    }
}
