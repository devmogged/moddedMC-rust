//! Companion catalogue pages. The client selects an index in a server-owned snapshot.
//! The existing managed ghost callback performs the actual inventory transaction.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex, Weak, atomic::AtomicBool},
};

use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::{
    native_menu::{GhostClick, GhostClickKind},
    screen_handler::ScreenHandler,
};
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::Serialize;

use super::{
    CHANNEL, InventoryInteractEvent, Layout, ManagedScreen, NEXT_TOKEN, Ordering, Player, Server,
    Texture, VERSION, abi, is_client, lock, open_player, remove_session, same_owner,
    session_matches, with_view,
};
use crate::inventory_menu::{KINDS, recipe_book};

pub(super) const HELLO: u8 = 7;
const FRAME: u8 = 8;
pub(super) const CLICK: u8 = 9;
const RESTORE: u8 = 10;
const MAX_PACKET: usize = 512 * 1024;
const MAX_HEIGHT: u16 = 640;
static CAPABLE: LazyLock<Mutex<HashMap<i32, Weak<Player>>>> = LazyLock::new(Mutex::default);

pub static TABLE: abi::CataloguePanelV1 = abi::CataloguePanelV1 {
    size: size_of::<abi::CataloguePanelV1>(),
    available,
    show,
};

pub(super) fn join(player: &Arc<Player>) {
    let mut capable = lock(&CAPABLE);
    if is_client(player) {
        capable.insert(player.entity_id(), Arc::downgrade(player));
    }
}

pub(super) fn leave(player: &Player) {
    let id = player.entity_id();
    remove_session(&mut lock(&CAPABLE), id, player);
    let mut pending = lock(&PENDING);
    if pending
        .get(&id)
        .is_some_and(|entry| same_owner(&entry.player, player))
    {
        pending.remove(&id);
    }
}

fn capable(player: &Player) -> bool {
    session_matches(&lock(&CAPABLE), player.entity_id(), player) && is_client(player)
}

unsafe extern "C" fn available(raw: abi::PlayerRef) -> bool {
    open_player(raw).is_some_and(capable)
}

#[derive(Serialize, PartialEq, Eq)]
struct Geometry {
    layout: Layout,
    grid: [u16; 4],
    search: [u16; 3],
    scroll: [u8; 2],
}

impl Geometry {
    fn decode(page: &abi::CataloguePage) -> Option<Self> {
        let mut layout = Layout::bounded(&page.layout, MAX_HEIGHT)?;
        let [x, y, cols, rows] = page.grid;
        let [sx, sy, width] = page.search;
        let size = usize::from(cols) * usize::from(rows);
        if !(1..=abi::MAX_CATALOGUE_CELLS).contains(&size)
            || page.count > size
            || page.samples.is_null()
            || x.saturating_add(cols.saturating_mul(18) - 2) > layout.width
            || y.saturating_add(rows.saturating_mul(18) - 2) > layout.height
            || width < 16
            || sx.saturating_add(width) > layout.width
            || sy.saturating_add(9) > layout.height
            || page.scroll[0] == page.scroll[1]
            || page.scroll.iter().any(|&index| index >= 54)
        {
            return None;
        }
        // SAFETY: the mod borrows this optional texture descriptor until show returns.
        if let Some(raw) = unsafe { page.texture.as_ref() } {
            layout.texture = Some(Texture::decode(raw, &layout)?);
        }
        Some(Self {
            layout,
            grid: page.grid,
            search: page.search,
            scroll: page.scroll,
        })
    }
}

pub(super) struct Page {
    token: u64,
    sequence: u32,
    geometry: Geometry,
    mod_idx: usize,
    stacks: Vec<ItemStack>,
}

fn encode(page: &abi::CataloguePage, geometry: &Geometry) -> Option<(Vec<u8>, Vec<ItemStack>)> {
    let json = serde_json::to_vec(geometry).ok()?;
    if json.len() > 8192 {
        return None;
    }
    let mut wire = Vec::new();
    wire.extend_from_slice(&u16::try_from(json.len()).ok()?.to_be_bytes());
    wire.extend_from_slice(&json);
    wire.extend_from_slice(&u16::try_from(page.count).ok()?.to_be_bytes());
    // SAFETY: Geometry::decode bounded count and checked the borrowed array.
    let entries = unsafe { std::slice::from_raw_parts(page.samples, page.count) };
    let mut stacks = Vec::with_capacity(page.count);
    let mut remaining = 8 * 1024 * 1024usize;
    for entry in entries {
        remaining = remaining.checked_sub(entry.stack.len)?;
        let stack = crate::stacks::read_stack(entry.stack)?;
        if stack.is_empty() || entry.total == 0 {
            return None;
        }
        let data = recipe_book::wire(&stack)?;
        if wire.len() + data.len() + 12 + 19 > MAX_PACKET {
            return None;
        }
        wire.extend_from_slice(&entry.total.to_be_bytes());
        wire.extend_from_slice(&u32::try_from(data.len()).ok()?.to_be_bytes());
        wire.extend_from_slice(&data);
        stacks.push(stack);
    }
    Some((wire, stacks))
}

unsafe extern "C" fn show(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    page: *const abi::CataloguePage,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    if !capable(player) {
        return false;
    }
    // SAFETY: the provider lends the complete descriptor during this call.
    let Some(page) = (unsafe { page.as_ref() }) else {
        return false;
    };
    let encoded = Geometry::decode(page).and_then(|geometry| {
        let (data, stacks) = encode(page, &geometry)?;
        Some((geometry, data, stacks))
    });
    let Some(mod_idx) = KINDS
        .read()
        .ok()
        .and_then(|kinds| kinds.get(&kind).map(|entry| entry.mod_idx))
    else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        let slots = menu.get_behaviour().slots.len().saturating_sub(36);
        let Some((geometry, data, stacks)) = encoded.filter(|(geometry, _, _)| {
            menu.panel_controls(geometry.scroll)
                && menu
                    .search
                    .as_ref()
                    .and_then(|search| search.panel.as_ref())
                    .is_none_or(|old| old.geometry == *geometry)
                && geometry
                    .layout
                    .slots
                    .iter()
                    .all(|p| usize::from(p.index) < slots)
        }) else {
            // A refresh can exceed the packet budget after a new item arrives.
            // Retire the old token before restoring the searchable chest.
            if let Some(search) = &mut menu.search
                && search.panel.take().is_some()
            {
                let mut bytes = vec![VERSION, RESTORE];
                bytes.extend_from_slice(&search.token.to_be_bytes());
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
            }
            return false;
        };
        let sync = menu.sync_id();
        let Some(search) = &mut menu.search else {
            return false;
        };
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut bytes = vec![VERSION, FRAME, sync];
        bytes.extend_from_slice(&search.token.to_be_bytes());
        bytes.extend_from_slice(&token.to_be_bytes());
        bytes.extend_from_slice(&data);
        search.panel = Some(Page {
            token,
            sequence: 0,
            geometry,
            mod_idx,
            stacks,
        });
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

#[derive(Clone, Copy)]
struct Selection {
    token: u64,
    sequence: u32,
    index: usize,
    kind: GhostClickKind,
    button: i32,
}

fn decode(bytes: &[u8]) -> Option<Selection> {
    let [VERSION, CLICK, token @ .., a, b, c, d, hi, lo, kind, button] = bytes else {
        return None;
    };
    let kind = match (*kind, *button) {
        (0, 0 | 1) => GhostClickKind::Pickup,
        (1, 0 | 1) => GhostClickKind::QuickMove,
        (2, 0) => GhostClickKind::SelectOne,
        _ => return None,
    };
    Some(Selection {
        token: u64::from_be_bytes(token.try_into().ok()?),
        sequence: u32::from_be_bytes([*a, *b, *c, *d]),
        index: usize::from(u16::from_be_bytes([*hi, *lo])),
        kind,
        button: i32::from(*button),
    })
}

impl Page {
    fn claim(&mut self, input: Selection) -> bool {
        let [_, _, columns, rows] = self.geometry.grid;
        if self.token != input.token
            || self.sequence >= input.sequence
            || input.index >= usize::from(columns) * usize::from(rows)
        {
            return false;
        }
        self.sequence = input.sequence;
        true
    }
}

struct Pending {
    player: Weak<Player>,
    input: Selection,
    cursor: ItemStack,
}

// A storage transaction may require the serial world tick. Keep one request per player.
static PENDING: LazyLock<Mutex<BTreeMap<i32, Pending>>> = LazyLock::new(Mutex::default);
static HAS_WORK: AtomicBool = AtomicBool::new(false);

fn eligible(player: &Player) -> bool {
    player.living_entity.is_alive() && !player.is_spectator() && capable(player)
}

pub(super) async fn dispatch(server: &Arc<Server>, player: &Arc<Player>, bytes: &[u8]) {
    let Some(input) = decode(bytes) else { return };
    if !eligible(player) {
        return;
    }
    let handler = lock(&player.current_screen_handler).clone();
    let cursor = {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        if !menu.can_use(player.as_ref())
            || !menu
                .search
                .as_mut()
                .and_then(|s| s.panel.as_mut())
                .is_some_and(|p| p.claim(input))
        {
            return;
        }
        lock(&menu.get_behaviour().cursor_stack).clone()
    };
    if server
        .plugin_manager
        .fire(server, InventoryInteractEvent::new(player.clone()))
        .await
        .cancelled
        || !Arc::ptr_eq(&handler, &lock(&player.current_screen_handler))
        || !eligible(player)
    {
        return;
    }
    player.update_last_action_time();
    let mut pending = lock(&PENDING);
    let id = player.entity_id();
    if pending
        .get(&id)
        .is_some_and(|p| (p.input.token, p.input.sequence) >= (input.token, input.sequence))
    {
        return;
    }
    pending.insert(
        id,
        Pending {
            player: Arc::downgrade(player),
            input,
            cursor,
        },
    );
    HAS_WORK.store(true, Ordering::Release);
}

pub fn tick() {
    if !HAS_WORK.swap(false, Ordering::AcqRel) {
        return;
    }
    let pending = std::mem::take(&mut *lock(&PENDING));
    for request in pending.into_values() {
        if let Some(player) = request.player.upgrade().filter(|p| eligible(p)) {
            apply(&player, request);
        }
    }
}

fn apply(player: &Player, request: Pending) {
    let input = request.input;
    let handler = lock(&player.current_screen_handler).clone();
    let (action, owner) = {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        let Some(page) = menu.search.as_ref().and_then(|s| s.panel.as_ref()) else {
            return;
        };
        if page.token != input.token
            || page.sequence != input.sequence
            || !menu.can_use(player)
            || !crate::player_transactions::same(
                &request.cursor,
                &lock(&menu.get_behaviour().cursor_stack),
            )
        {
            return;
        }
        let owner = page.mod_idx;
        let click = GhostClick {
            kind: input.kind,
            slot: Some(abi::CATALOGUE_CELL + input.index),
            player_slot: None,
            button: input.button,
            drag_slots: 0,
            stack: page
                .stacks
                .get(input.index)
                .cloned()
                .unwrap_or_else(|| ItemStack::EMPTY.clone()),
            cursor: request.cursor,
        };
        (menu.panel_action(click), owner)
    };
    if let Some(action) = action
        && Arc::ptr_eq(&handler, &lock(&player.current_screen_handler))
    {
        let world = player.world();
        crate::content::with_tick_owner(Arc::as_ptr(&world).cast(), owner, || action(player));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_geometry_is_refused_before_reading_samples() {
        let mut page = abi::CataloguePage {
            layout: abi::NativeScreenLayout {
                width: 176,
                height: 256,
                inventory: [8, 174, 232],
                slots: std::ptr::NonNull::dangling().as_ptr(),
                count: 0,
            },
            texture: std::ptr::null(),
            grid: [8, 10, 9, 8],
            search: [81, 160, 85],
            scroll: [45, 53],
            samples: std::ptr::NonNull::dangling().as_ptr(),
            count: 0,
        };
        assert!(Geometry::decode(&page).is_some());
        page.count = 73;
        assert!(Geometry::decode(&page).is_none());
        page.count = 0;
        for grid in [[8, 10, 0, 8], [8, 10, 10, 8], [8, 10, u16::MAX, u16::MAX]] {
            page.grid = grid;
            assert!(Geometry::decode(&page).is_none());
        }
        page.grid = [8, 10, 9, 8];
        page.scroll = [45, 45];
        assert!(Geometry::decode(&page).is_none());
    }

    #[test]
    fn a_cell_click_cannot_replay_or_select_a_new_page() -> Result<(), &'static str> {
        let mut page = Page {
            token: 42,
            sequence: 0,
            geometry: Geometry {
                layout: Layout {
                    width: 472,
                    height: 538,
                    inventory: [8, 452, 510],
                    slots: vec![],
                    texture: None,
                },
                grid: [10, 10, 25, 21],
                search: [161, 396, 85],
                scroll: [45, 53],
            },
            stacks: Vec::new(),
            mod_idx: 0,
        };
        let mut bytes = vec![1, 9, 0, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0, 1, 2, 12, 0, 1];
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_none());
        }
        let last = decode(&bytes).ok_or("last valid cell")?;
        assert_eq!((last.index, last.button), (524, 1));
        assert!(page.claim(last));
        assert!(!page.claim(last));
        bytes[13] = 2;
        bytes[15] = 13;
        assert!(!page.claim(decode(&bytes).ok_or("outside cell")?));
        bytes[15] = 12;
        page.token += 1;
        assert!(!page.claim(decode(&bytes).ok_or("old token")?));
        bytes[16] = 2;
        assert!(decode(&bytes).is_none());
        Ok(())
    }
}
