//! Single-item slots backed by a real block entity, shared by Cradles and Receivers.
use crate::{OPERATIONS, RUNTIME, blocks, cradle, craft, receiver, within_reach};
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    inventory_menu::{Access, ManagedChange, ManagedSlots, Validity, layout_title},
};
use std::sync::Mutex;

type Image = Vec<Option<Vec<u8>>>;
const SLOTS: usize = 27;
const STATE: usize = 0;
const CONTEXT: usize = 1 + 3 * size_of::<i32>() + size_of::<u64>();
const CRADLE_POSITIONS: [usize; crate::release_layouts::CRADLE_HOLDERS] =
    [3, 4, 5, 12, 13, 14, 21, 22, 23];
const RECEIVER_POSITIONS: [usize; crate::release_layouts::RECEIVER_UPGRADE_SLOTS] = [13];

#[derive(Clone, Copy)]
pub enum Kind {
    Cradle = 0x43,
    Receiver = 0x52,
}

impl Kind {
    fn positions(self) -> &'static [usize] {
        match self {
            Self::Cradle => &CRADLE_POSITIONS,
            Self::Receiver => &RECEIVER_POSITIONS,
        }
    }

    fn slot_limits(self) -> [u8; SLOTS] {
        [match self {
            Self::Cradle => crate::release_layouts::CRADLE_HOLDER_LIMIT,
            Self::Receiver => crate::release_layouts::RECEIVER_UPGRADE_LIMIT,
        }; SLOTS]
    }

    fn snapshot(self, world: World<'_>, site: Pos) -> Option<EntitySnapshot> {
        let snap = world.entity_snapshot(site)?;
        let id = match self {
            Self::Cradle => cradle::ID,
            Self::Receiver => receiver::ID,
        };
        (snap.incarnation != 0 && blocks::kind(RUNTIME.get()?.content, snap.state)?.0.id == id)
            .then_some(snap)
    }

    fn read(self, nbt: &[u8]) -> Option<Image> {
        match self {
            Self::Cradle => Some(cradle::storage::holders(nbt)?.into()),
            Self::Receiver => Some(vec![receiver::upgrade(nbt)?]),
        }
    }

    fn encode(self, nbt: &[u8], slots: Image) -> Option<Vec<u8>> {
        match self {
            Self::Cradle => cradle::storage::encode(nbt, &slots.try_into().ok()?),
            Self::Receiver => receiver::set_upgrade(nbt, slots.first()?.as_deref()),
        }
    }

    fn accepts(self, bytes: &[u8]) -> bool {
        match self {
            Self::Cradle => cradle::storage::accepts(bytes),
            Self::Receiver => receiver::accepts(bytes),
        }
    }
    fn inventory_id(self, incarnation: u64) -> u64 {
        (incarnation & 0x00ff_ffff_ffff_ffff) | ((self as u64) << 56)
    }

    fn access(self) -> [Access; SLOTS] {
        let mut access = [Access {
            take: false,
            insert: false,
        }; SLOTS];
        for &slot in self.positions() {
            access[slot] = Access {
                take: true,
                insert: true,
            };
        }
        access
    }

    fn image(self, holders: Image) -> Image {
        let mut slots = vec![None; SLOTS];
        for (&slot, item) in self.positions().iter().zip(holders) {
            slots[slot] = item;
        }
        slots
    }

    fn publish(self, world: World<'_>, site: Pos, snap: &EntitySnapshot, image: &Image) -> bool {
        let Some((managed, menu)) = craft::managed() else {
            return false;
        };
        managed.mutate(
            world,
            menu,
            self.inventory_id(snap.incarnation),
            &self.access(),
            image,
            || {
                self.snapshot(world, site).is_some_and(|live| {
                    live.incarnation == snap.incarnation && live.nbt == snap.nbt
                })
            },
        )
    }

    pub fn open(self, player: &Player<'_>, world: World<'_>, site: Pos) -> bool {
        let (Some((managed, kind)), Some(snap), Some(dimension)) = (
            craft::managed(),
            self.snapshot(world, site),
            world.dimension_id(),
        ) else {
            return false;
        };
        if !within_reach(player, dimension, site) {
            return false;
        }
        let mut context = Vec::with_capacity(CONTEXT);
        context.push(self as u8);
        for coord in [site.x, site.y, site.z] {
            context.extend(coord.to_le_bytes());
        }
        context.extend(snap.incarnation.to_le_bytes());
        let mut panel = None;
        let opened = managed.open_limited(
            player,
            kind,
            self.inventory_id(snap.incarnation),
            &match self {
                Self::Cradle => layout_title("storagenetwork:cradle", "Network Storage Cradle"),
                Self::Receiver => layout_title("storagenetwork:receiver", "Network Receiver"),
            },
            ManagedSlots {
                world,
                access: &self.access(),
                controls: &[],
                context: &context,
            },
            &self.slot_limits(),
            || {
                let current = self.snapshot(world, site)?;
                if current.incarnation != snap.incarnation {
                    return None;
                }
                let mut image = self.image(self.read(&current.nbt)?);
                if let Self::Receiver = self {
                    let status = receiver::Panel::read(*RUNTIME.get()?, &current.nbt);
                    image[STATE] = Some(status.marker()?);
                    panel = Some(status);
                }
                Some(image)
            },
        );
        if opened && let Some(panel) = panel {
            ReceiverView {
                site: receiver::Address::new(dimension, site),
                incarnation: snap.incarnation,
                panel,
            }
            .watch(true);
        }
        opened
    }
}

fn kind(context: &[u8]) -> Option<Kind> {
    if context.len() != CONTEXT {
        return None;
    }
    match context[0] {
        b'C' => Some(Kind::Cradle),
        b'R' => Some(Kind::Receiver),
        _ => None,
    }
}

pub fn is_view(context: &[u8]) -> bool {
    kind(context).is_some()
}

fn current(world: World<'_>, inventory: u64, context: &[u8]) -> Option<(Pos, EntitySnapshot)> {
    let kind = kind(context)?;
    let context = &context[1..];
    let site = Pos {
        x: i32::from_le_bytes(context.get(..4)?.try_into().ok()?),
        y: i32::from_le_bytes(context.get(4..8)?.try_into().ok()?),
        z: i32::from_le_bytes(context.get(8..12)?.try_into().ok()?),
    };
    let incarnation = u64::from_le_bytes(context.get(12..)?.try_into().ok()?);
    let snap = kind.snapshot(world, site)?;
    (inventory == kind.inventory_id(incarnation) && snap.incarnation == incarnation)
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
    if let Some(kind) = kind(context) {
        kind.positions()
            .iter()
            .fold(0, |mask, slot| mask | (1 << slot))
    } else {
        0
    }
}

pub fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    kind(context)
        .is_some_and(|kind| kind.positions().contains(&usize::from(slot)) && kind.accepts(bytes))
}

pub fn changed(mut event: ManagedChange<'_>) {
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let Some(kind) = kind(event.context) else {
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
    let Some(mut holders) = kind.read(&snap.nbt) else {
        return;
    };
    if event.change.overflow().len() != 0
        || before.len() != SLOTS
        || after.len() != SLOTS
        || (0..SLOTS).any(|slot| {
            if slot == STATE && matches!(kind, Kind::Receiver) {
                return before[slot].is_none() || !craft::same_stack(before[slot], after[slot]);
            }
            !kind.positions().contains(&slot) && (before[slot].is_some() || after[slot].is_some())
        })
    {
        return;
    }
    for (saved, &slot) in holders.iter_mut().zip(kind.positions()) {
        // A cable can have changed a disk while a click was in flight. Never turn
        // the old client-visible cartridge into the source of a second withdrawal.
        if !craft::same_stack(saved.as_deref(), before[slot]) {
            return;
        }
        if !craft::same_stack(before[slot], after[slot]) {
            if after[slot].is_some_and(|bytes| !kind.accepts(bytes)) {
                return;
            }
            *saved = after[slot].map(<[u8]>::to_vec);
        }
    }
    if let Some(replacement) = kind.encode(&snap.nbt, holders)
        && event.commit_block_entity(site, &snap, &replacement)
    {
        match kind {
            Kind::Cradle => cradle::mark(world, site),
            Kind::Receiver => receiver::changed(world, site),
        }
    }
}

struct ReceiverView {
    site: receiver::Address,
    incarnation: u64,
    panel: receiver::Panel,
}

static VIEWS: Mutex<Vec<ReceiverView>> = Mutex::new(Vec::new());
static HAS_VIEWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl ReceiverView {
    fn watch(self, opened: bool) {
        let Ok(mut views) = VIEWS.lock() else { return };
        // A player can close and reopen the same block between two ticks.
        if let Some(previous) = views.iter_mut().find(|v| v.site == self.site) {
            if opened {
                *previous = self;
            }
        } else {
            views.push(self);
        }
        HAS_VIEWS.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Poll only visible receivers. Their roots can load or unload in another dimension.
pub fn tick(api: crate::Runtime, world: World<'_>) {
    if !HAS_VIEWS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let pending: Vec<_> = {
        let Ok(mut views) = VIEWS.lock() else { return };
        if views.is_empty() {
            HAS_VIEWS.store(false, std::sync::atomic::Ordering::Release);
            return;
        }
        let Some(dimension) = world.dimension_id() else {
            return;
        };
        let extracted = views
            .extract_if(.., |view| view.site.dimension == dimension)
            .collect();
        HAS_VIEWS.store(!views.is_empty(), std::sync::atomic::Ordering::Release);
        extracted
    };
    let Some((managed, menu)) = craft::managed() else {
        return;
    };
    let kind = Kind::Receiver;
    for mut view in pending {
        let site = view.site.pos;
        let id = kind.inventory_id(view.incarnation);
        if !managed.is_open(world, menu, id) {
            continue;
        }
        let Some(snap) = kind
            .snapshot(world, site)
            .filter(|s| s.incarnation == view.incarnation)
        else {
            continue;
        };
        let panel = receiver::Panel::read(api, &snap.nbt);
        if view.panel != panel
            && let Some(holders) = kind.read(&snap.nbt)
            && let Some(marker) = panel.marker()
        {
            let mut image = kind.image(holders);
            image[STATE] = Some(marker);
            if kind.publish(world, site, &snap, &image) {
                view.panel = panel;
            }
        }
        view.watch(false);
    }
}

pub fn refresh(world: World<'_>, site: Pos, snap: &EntitySnapshot, items: cradle::storage::Slots) {
    let Some((managed, menu)) = craft::managed() else {
        return;
    };
    let kind = Kind::Cradle;
    let id = kind.inventory_id(snap.incarnation);
    if managed.is_open(world, menu, id) {
        kind.publish(world, site, snap, &kind.image(items.into()));
    }
}

#[test]
fn released_holder_widths_preserve_existing_physical_menu_positions() {
    assert_eq!(Kind::Cradle.positions(), &[3, 4, 5, 12, 13, 14, 21, 22, 23]);
    assert_eq!(Kind::Receiver.positions(), &[13]);
}

#[test]
fn released_holder_limits_preserve_existing_menu_limits() {
    assert_eq!(Kind::Cradle.slot_limits(), [1; SLOTS]);
    assert_eq!(Kind::Receiver.slot_limits(), [1; SLOTS]);
}
