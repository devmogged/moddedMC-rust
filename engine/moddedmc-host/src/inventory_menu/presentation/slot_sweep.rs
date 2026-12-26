//! A real pointer sweep addresses read-only settings samples in one current
//! native frame. Reuse the installed ghost callback, never vanilla cargo drag.
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, LazyLock, Mutex, Weak, atomic::AtomicBool},
};

use pumpkin_core::plugin::api::events::inventory::inventory_drag::InventoryDragEvent;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::screen_handler::{ClickType, ScreenHandler};
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::Serialize;

use super::{
    CHANNEL, CLIENTS, CLIENTS_SLOT_STYLE, InventoryClickEvent, InventoryInteractEvent, ManagedScreen, NEXT_TOKEN,
    Ordering, Player, SLOT_STYLE_OPEN, Server, VERSION, abi, lock, open_player, with_view,
};
use crate::inventory_menu::{KINDS, ScreenView};

pub(super) const HELLO: u8 = 37;
pub(super) const INPUT: u8 = 38;

static CAPABLE: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static PENDING: LazyLock<Mutex<BTreeMap<i32, Pending>>> = LazyLock::new(Mutex::default);
static HAS_WORK: AtomicBool = AtomicBool::new(false);

pub(super) fn join(player: &Player) {
    lock(&CAPABLE).insert(player.entity_id());
}

pub(super) fn leave(id: i32) {
    lock(&CAPABLE).remove(&id);
    let pending = lock(&PENDING).remove(&id);
    if let Some(pending) = pending {
        finish(&pending.handler, pending.request);
    }
}

fn eligible(player: &Player) -> bool {
    player.living_entity.is_alive()
        && !player.is_spectator()
        && lock(&CLIENTS).contains(&player.entity_id())
        && lock(&CLIENTS_SLOT_STYLE).contains(&player.entity_id())
        && lock(&CAPABLE).contains(&player.entity_id())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::inventory_menu) struct Request {
    pub token: u64,
    pub sequence: u32,
    pub revision: u32,
    pub mask: u64,
    pub button: u8,
}

fn decode(bytes: &[u8]) -> Option<Request> {
    let [VERSION, INPUT, token @ .., a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, button] =
        bytes
    else {
        return None;
    };
    let request = Request {
        token: u64::from_be_bytes(token.try_into().ok()?),
        sequence: u32::from_be_bytes([*a, *b, *c, *d]),
        revision: u32::from_be_bytes([*e, *f, *g, *h]),
        mask: u64::from_be_bytes([*i, *j, *k, *l, *m, *n, *o, *p]),
        button: *button,
    };
    (request.token != 0
        && request.sequence != 0
        && request.button <= 1
        && request.mask.count_ones() >= 2
        && request.mask >> 54 == 0)
        .then_some(request)
}

pub(in crate::inventory_menu) struct Lease {
    token: u64,
    sequence: u32,
    pending: bool,
    pub mask: u64,
    owner: usize,
}

impl Lease {
    const fn new(token: u64, mask: u64, owner: usize) -> Self {
        Self {
            token,
            sequence: 0,
            pending: false,
            mask,
            owner,
        }
    }

    pub(in crate::inventory_menu) fn matches(&self, request: Request) -> bool {
        self.token == request.token
            && request.button <= 1
            && request.mask.count_ones() >= 2
            && request.mask & !self.mask == 0
    }

    pub(in crate::inventory_menu) fn claim(&mut self, request: Request) -> bool {
        if !self.matches(request) || self.pending || request.sequence <= self.sequence {
            return false;
        }
        self.sequence = request.sequence;
        self.pending = true;
        true
    }

    pub(in crate::inventory_menu) fn pending_owner(&self, request: Request) -> Option<usize> {
        (self.matches(request) && self.pending && request.sequence == self.sequence)
            .then_some(self.owner)
    }

    pub(in crate::inventory_menu) fn finish(&mut self, request: Request) {
        if self.pending_owner(request).is_some() {
            self.pending = false;
        }
    }
}

pub(super) unsafe extern "C" fn attach(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    samples: u64,
    gestures: u64,
    sweep: u64,
) -> bool {
    #[derive(Serialize)]
    struct Open {
        menu: u8,
        samples: u64,
        gestures: u64,
        sweep: u64,
        token: u64,
    }
    let Some(player) = open_player(raw) else {
        return false;
    };
    if !eligible(player) || sweep == 0 || sweep & !gestures != 0 || gestures & !samples != 0 {
        return false;
    }
    let Some(owner) = KINDS.read().ok().and_then(|kinds| kinds.get(&kind).map(|k| k.mod_idx)) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if !menu.admits_slot_style(samples, gestures) {
            return false;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        if token == 0 || !menu.install_slot_sweep(Lease::new(token, sweep, owner)) {
            return false;
        }
        let mut bytes = vec![VERSION, SLOT_STYLE_OPEN];
        if serde_json::to_writer(
            &mut bytes,
            &Open {
                menu: menu.sync_id(),
                samples,
                gestures,
                sweep,
                token,
            },
        )
        .is_err()
        {
            menu.clear_slot_sweep();
            return false;
        }
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

struct Pending {
    player: Weak<Player>,
    handler: ScreenView,
    request: Request,
    shown: Vec<ItemStack>,
}

fn current(player: &Player, handler: &ScreenView) -> bool {
    Arc::ptr_eq(handler, &lock(&player.current_screen_handler))
}

fn finish(handler: &ScreenView, request: Request) {
    if let Some(menu) = lock(handler).as_any_mut().downcast_mut::<ManagedScreen>() {
        menu.finish_slot_sweep(request);
    }
}

pub(super) async fn dispatch(server: &Arc<Server>, player: &Arc<Player>, bytes: &[u8]) {
    let Some(request) = decode(bytes) else { return };
    if !eligible(player) {
        return;
    }
    let handler = lock(&player.current_screen_handler).clone();
    let (shown, window_type) = {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        let Some(shown) = menu.claim_slot_sweep(player.as_ref(), request) else {
            return;
        };
        (shown, menu.window_type())
    };
    let plugins = &server.plugin_manager;
    let click_type = if request.button == 0 { ClickType::Left } else { ClickType::Right };
    // Real native sample clicks use this same existing cancellable event.
    // The batch is all-or-nothing if any addressed sample is vetoed.
    for (slot, sample) in (0i16..54)
        .filter(|slot| request.mask & (1u64 << *slot) != 0)
        .zip(&shown)
    {
        if !current(player, &handler)
            || plugins.fire(server, InventoryClickEvent::new(
                player,
                window_type,
                click_type,
                slot,
                slot,
                Some(sample.clone()),
                Some(ItemStack::EMPTY.clone()),
                -1,
            )).await.cancelled
        {
            finish(&handler, request);
            return;
        }
    }
    if !current(player, &handler)
        || plugins
            .fire(server, InventoryInteractEvent::new(player.clone()))
            .await
            .cancelled
        || !current(player, &handler)
        || plugins.fire(server, InventoryDragEvent::new(player.clone())).await.cancelled
        || !current(player, &handler)
        || !eligible(player)
    {
        finish(&handler, request);
        return;
    }
    player.update_last_action_time();
    let mut pending = lock(&PENDING);
    let id = player.entity_id();
    if pending.contains_key(&id) {
        drop(pending);
        finish(&handler, request);
        return;
    }
    pending.insert(
        id,
        Pending {
            player: Arc::downgrade(player),
            handler,
            request,
            shown,
        },
    );
    HAS_WORK.store(true, Ordering::Release);
}

pub(super) fn tick() {
    if !HAS_WORK.swap(false, Ordering::AcqRel) {
        return;
    }
    let pending = std::mem::take(&mut *lock(&PENDING));
    for request in pending.into_values() {
        let Some(player) = request.player.upgrade().filter(|p| eligible(p)) else {
            finish(&request.handler, request.request);
            continue;
        };
        if !current(&player, &request.handler) {
            finish(&request.handler, request.request);
            continue;
        }
        let action = {
            let mut screen = lock(&request.handler);
            let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
                continue;
            };
            let action = menu.slot_sweep_action(player.as_ref(), request.request, &request.shown);
            menu.finish_slot_sweep(request.request);
            action
        };
        if let Some((action, owner)) = action
            && current(&player, &request.handler)
        {
            let world = player.world();
            crate::content::with_tick_owner(Arc::as_ptr(&world).cast(), owner, || action(player.as_ref()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_packet_is_bounded_and_lease_rejects_old_or_overlapping_claims() -> Result<(), &'static str> {
        let mut wire = vec![VERSION, INPUT];
        wire.extend(17u64.to_be_bytes());
        wire.extend(5u32.to_be_bytes());
        wire.extend(31u32.to_be_bytes());
        wire.extend(3u64.to_be_bytes());
        wire.push(1);
        for end in 0..wire.len() {
            assert!(decode(&wire[..end]).is_none());
        }
        let request = decode(&wire).ok_or("sweep request")?;
        assert_eq!((request.token, request.sequence, request.revision, request.mask, request.button),
            (17, 5, 31, 3, 1));
        let mut lease = Lease::new(17, 7, 2);
        assert!(lease.claim(request));
        assert_eq!(lease.pending_owner(request), Some(2));
        assert!(!lease.claim(Request { sequence: 6, ..request }));
        assert!(!lease.claim(Request { mask: 9, ..request }));
        lease.finish(request);
        assert!(!lease.claim(request));
        assert!(lease.claim(Request { sequence: 6, ..request }));
        assert_eq!(lease.pending_owner(request), None);
        wire.push(0);
        assert!(decode(&wire).is_none());
        Ok(())
    }
}
