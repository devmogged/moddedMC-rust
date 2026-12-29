//! Ordinary placed Barrel item-display template category and its non-cargo front witness.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::{self, ItemDisplay as RenderedItem},
};
use sophisticated_template_data::{DisplaySide, DisplaySlot, ItemDisplay};

use crate::{
    View,
    blocks::{Family, storage},
    inventory::{Compound, Inventory},
    limited::Direction,
    upgrade_limits::Kind,
};

const KEY: &str = "sophisticatedstorage:itemDisplay";
const PER_TICK: usize = 64;
const REFRESH_TICKS: u64 = 20;

pub(crate) fn supported(display: &ItemDisplay, capacity: usize) -> bool {
    display.color < 16
        && display.side == DisplaySide::Front
        && display.slots.len() <= 1
        && display
            .slots
            .iter()
            .all(|slot| slot.index < capacity && slot.rotation == 0 && slot.depth == 0)
}

// The native persisted first implementation deliberately represents only the
// supported ordinary front, unrotated, zero-depth category. An absent field
// remains distinct from a released explicit empty selection.
pub(crate) fn read(data: &Compound, capacity: usize) -> Option<ItemDisplay> {
    let Value::Compound(fields) = data.get(KEY)? else {
        return None;
    };
    let Value::Byte(color) = fields.get("color")? else {
        return None;
    };
    let color = u8::try_from(*color).ok()?;
    let slots = match fields.get("slot") {
        None if fields.len() == 1 => Vec::new(),
        Some(Value::Int(index)) if fields.len() == 2 => vec![DisplaySlot {
            index: usize::try_from(*index).ok()?,
            rotation: 0,
            depth: 0,
        }],
        _ => return None,
    };
    let display = ItemDisplay {
        color,
        slots,
        side: DisplaySide::Front,
    };
    supported(&display, capacity).then_some(display)
}

pub(crate) fn write(data: &mut Compound, display: &ItemDisplay, capacity: usize) -> bool {
    if !supported(display, capacity) {
        return false;
    }
    let mut fields = Compound::from([("color".into(), Value::Byte(display.color as i8))]);
    if let Some(slot) = display.slots.first() {
        let Ok(index) = i32::try_from(slot.index) else {
            return false;
        };
        fields.insert("slot".into(), Value::Int(index));
    }
    data.insert(KEY.into(), Value::Compound(fields));
    true
}

fn ordinary(state: u32) -> bool {
    storage(state).is_some_and(|storage| storage.family == Family::Barrel && !storage.is_limited())
}

pub(crate) fn target(world: World<'_>, view: View) -> bool {
    view.kind == Kind::Barrel
        && view.partner == 0
        && !view.compression
        && world
            .entity_snapshot(view.position)
            .is_some_and(|snapshot| {
                snapshot.incarnation == view.incarnation
                    && ordinary(snapshot.state)
                    && !crate::packing::is_packed_bytes(&snapshot.nbt)
                    && !crate::linked_storage::has_marker(&snapshot.nbt)
                    && crate::blocks::storage(snapshot.state)
                        .and_then(|profile| Inventory::read_storage(&snapshot.nbt, profile))
                        .is_some_and(|inv| {
                            ordinary_data(&inv)
                                && (!inv.entity_data().contains_key(KEY)
                                    || read(inv.entity_data(), inv.capacity()).is_some())
                        })
            })
}

fn ordinary_data(inv: &Inventory) -> bool {
    matches!(
        inv.entity_data().get(crate::packing::PACKED),
        None | Some(Value::Byte(0))
    ) && !crate::linked_storage::is_pair_primary(inv.entity_data())
        && !crate::compression::has_mode(inv.entity_data())
}

struct Visual {
    state: u32,
    handle: i32,
    sample: Vec<u8>,
}

struct Active {
    due: u64,
    visual: Option<Visual>,
}

#[derive(Default)]
struct WorldState {
    active: HashMap<Pos, Active>,
    queue: VecDeque<Pos>,
    queued: HashSet<Pos>,
}

type Worlds = HashMap<usize, WorldState>;
static WORLDS: LazyLock<Mutex<Worlds>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static DIRTY: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_WORK: AtomicBool = AtomicBool::new(false);

fn remove(world: World<'_>, visual: Option<Visual>) {
    if let (Some(visual), Ok(displays)) = (visual, stacks::require_displays()) {
        displays.remove(world, visual.handle);
    }
}

fn changed(world: World<'_>, site: Pos) {
    if let Ok(mut dirty) = DIRTY.lock() {
        dirty.entry(world.id()).or_default().insert(site);
        HAS_WORK.store(true, Ordering::Release);
    }
}

pub(crate) fn template_changed(world: World<'_>, site: Pos) {
    changed(world, site);
}

pub(crate) fn cargo_changed(world: World<'_>, site: Pos) {
    if WORLDS.lock().is_ok_and(|all| {
        all.get(&world.id())
            .is_some_and(|w| w.active.contains_key(&site))
    }) {
        changed(world, site);
    }
}

// Resolve the actual paid bank stack first, otherwise the release's remembered
// sample. The public display is always one ghost item and never a cargo source.
fn sample(inv: &Inventory, index: usize) -> Option<Vec<u8>> {
    inv.preview(index).map(|(_, sample)| sample).or_else(|| {
        let mut sample = crate::memory::sample(inv.entity_data(), index)?;
        sample.insert("count".into(), Value::Int(1));
        fastnbt::to_bytes(&sample).ok()
    })
}

fn load(world: World<'_>, site: Pos) -> Option<(u32, Direction, Option<Vec<u8>>)> {
    let snapshot = world.entity_snapshot(site)?;
    if !ordinary(snapshot.state)
        || crate::packing::is_packed_bytes(&snapshot.nbt)
        || crate::linked_storage::has_marker(&snapshot.nbt)
    {
        return None;
    }
    let profile = storage(snapshot.state)?;
    let inv = Inventory::read_storage(&snapshot.nbt, profile)?;
    if !ordinary_data(&inv) {
        return None;
    }
    let display = read(inv.entity_data(), inv.capacity())?;
    let slot = display.slots.first()?;
    let direction = Direction::read(snapshot.state)?;
    Some((snapshot.state, direction, sample(&inv, slot.index)))
}

fn render(
    world: World<'_>,
    site: Pos,
    state: u32,
    direction: Direction,
    sample: Option<Vec<u8>>,
    before: Option<Visual>,
) -> Option<Visual> {
    let Some(sample) = sample else {
        remove(world, before);
        return None;
    };
    let Ok(displays) = stacks::require_displays() else {
        remove(world, before);
        return None;
    };
    if let Some(mut before) = before {
        if before.state == state {
            let same = before.sample == sample
                || matches!(
                    (fastnbt::from_bytes::<Compound>(&before.sample), fastnbt::from_bytes::<Compound>(&sample)),
                    (Ok(old), Ok(new)) if old == new
                );
            if same {
                return Some(before);
            }
            if displays.set_item(world, before.handle, &sample) {
                before.sample = sample;
                return Some(before);
            }
        }
        displays.remove(world, before.handle);
    }
    let (position, rotation) = direction.display(site, 0.0, 0.0, 0.54);
    let handle = displays.spawn_item(
        world,
        &sample,
        &RenderedItem {
            position,
            rotation,
            scale: 0.5,
            context: 8,
            interpolation: 0,
        },
    )?;
    Some(Visual {
        state,
        handle,
        sample,
    })
}

fn refresh(world: World<'_>, time: u64, site: Pos, active: &mut WorldState) {
    let before = active.active.remove(&site).and_then(|old| old.visual);
    let Some((state, direction, sample)) = load(world, site) else {
        remove(world, before);
        return;
    };
    let visual = render(world, site, state, direction, sample, before);
    active.active.insert(
        site,
        Active {
            due: time.saturating_add(REFRESH_TICKS),
            visual,
        },
    );
    if active.queued.insert(site) {
        active.queue.push_back(site);
    }
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_WORK.load(Ordering::Acquire) {
        return;
    }
    let mut dirty = DIRTY
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&world.id()))
        .unwrap_or_default();
    let mut active = WORLDS
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&world.id()))
        .unwrap_or_default();
    for event in events {
        if !ordinary(event.state) && !ordinary(event.previous) {
            continue;
        }
        if event.reason == content::UNLOADED {
            dirty.remove(&event.position);
            remove(
                world,
                active
                    .active
                    .remove(&event.position)
                    .and_then(|old| old.visual),
            );
        } else {
            dirty.insert(event.position);
        }
    }
    for site in dirty {
        refresh(world, time, site, &mut active);
    }
    // The common SDK does not notify every direct automation transaction.
    // Only loaded, explicitly selected ordinary display sites are revisited,
    // with fixed per-tick work and no scan over unselected storage.
    let limit = active.queue.len().min(PER_TICK);
    for _ in 0..limit {
        let Some(site) = active.queue.pop_front() else {
            break;
        };
        active.queued.remove(&site);
        if active
            .active
            .get(&site)
            .is_some_and(|entry| entry.due <= time)
        {
            refresh(world, time, site, &mut active);
        } else if active.active.contains_key(&site) && active.queued.insert(site) {
            active.queue.push_back(site);
        }
    }
    if let Ok(mut map) = WORLDS.lock() {
        if !active.active.is_empty() {
            map.insert(world.id(), active);
        }
        if let Ok(dirty) = DIRTY.lock() {
            HAS_WORK.store(!map.is_empty() || !dirty.is_empty(), Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_display_roundtrips_only_the_supported_front_category() {
        let mut data = Compound::new();
        let display = ItemDisplay {
            color: 5,
            slots: vec![DisplaySlot {
                index: 2,
                rotation: 0,
                depth: 0,
            }],
            side: DisplaySide::Front,
        };
        assert!(read(&data, 27).is_none());
        assert!(write(&mut data, &display, 27));
        assert_eq!(read(&data, 27), Some(display.clone()));
        assert!(read(&data, 2).is_none());
        let preserved = data.clone();
        let mut unsupported = display.clone();
        unsupported.slots[0].rotation = 45;
        assert!(!write(&mut data, &unsupported, 27));
        assert_eq!(data, preserved);
        let empty = ItemDisplay {
            slots: Vec::new(),
            ..display
        };
        assert!(write(&mut data, &empty, 27));
        assert_eq!(read(&data, 27), Some(empty));
    }
}
