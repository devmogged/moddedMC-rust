//! Companion catalogue pages. The client selects an index in a server-owned snapshot.
//! The existing managed ghost callback performs the actual inventory transaction.

use std::{
    collections::{BTreeMap, HashSet},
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
    CHANNEL, CLIENTS, InventoryInteractEvent, Layout, ManagedScreen, NEXT_TOKEN, Ordering, Player,
    Server, Texture, VERSION, abi, lock, open_player, with_view,
};
use crate::inventory_menu::{KINDS, recipe_book};

pub(super) const HELLO: u8 = 7;
const FRAME: u8 = 8;
pub(super) const CLICK: u8 = 9;
const RESTORE: u8 = 10;
pub(super) const WHEEL_HELLO: u8 = 11;
const WHEEL_OPEN: u8 = 12;
pub(super) const WHEEL_INPUT: u8 = 13;
static WHEEL_CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub(super) const INSERT_HELLO: u8 = 14;
const INSERT_OPEN: u8 = 15;
pub(super) const INSERT_INPUT: u8 = 16;
static INSERT_CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub(super) const PREVIEW_HELLO: u8 = 17;
const PREVIEW_OPEN: u8 = 18;
const RESULT_PREVIEW_OPEN: u8 = 20;
pub(super) const PREVIEW_INPUT: u8 = 19;
static PREVIEW_CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub(super) struct Binding {
    preview_rows: u64,
    token: u64,
    sequence: u32,
    owner: usize,
    // None is the unchanged V2 item-wheel contract. Some enrolls only these
    // declared real result rows, never physical slots or a catalogue button.
    insert_rows: Option<u64>,
}

impl Binding {
    const fn admits(&self, input: Selection, cursor: &ItemStack) -> bool {
        match (self.insert_rows, input.button) {
            (Some(_), abi::MENU_CATALOGUE_PREVIEW) => {
                input.index < u64::BITS as usize
                    && self.preview_rows & (1 << input.index) != 0
                    && cursor.is_empty()
            }
            (Some(rows), abi::MENU_CATALOGUE_INSERT_ENTIRE | abi::MENU_CATALOGUE_INSERT_SINGLE) => {
                input.index < u64::BITS as usize
                    && rows & (1 << input.index) != 0
                    && !cursor.is_empty()
            }
            (
                None,
                abi::MENU_CATALOGUE_WHEEL_FROM_INVENTORY
                | abi::MENU_CATALOGUE_WHEEL_TO_INVENTORY
                | abi::MENU_CATALOGUE_WHEEL_TO_CURSOR,
            ) => true,
            _ => false,
        }
    }
}

pub(super) fn preview_join(player: &Player) {
    if lock(&INSERT_CLIENTS).contains(&player.entity_id()) {
        lock(&PREVIEW_CLIENTS).insert(player.entity_id());
    }
}

pub(super) fn insert_join(player: &Player) {
    if lock(&CAPABLE).contains(&player.entity_id()) {
        lock(&INSERT_CLIENTS).insert(player.entity_id());
    }
}

pub(super) fn wheel_join(player: &Player) {
    if lock(&CAPABLE).contains(&player.entity_id()) {
        lock(&WHEEL_CLIENTS).insert(player.entity_id());
    }
}

pub(super) unsafe extern "C" fn enable_wheel(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
) -> bool {
    enable_modified(raw, kind, inventory, None)
}

pub(super) unsafe extern "C" fn enable_insert(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    rows: u64,
) -> bool {
    enable_modified(raw, kind, inventory, Some(rows))
}

/// Mark only current results in the same already-registered modified catalogue binding.
/// Called on first draw and after a change to the visible craftable rows.
pub(super) unsafe extern "C" fn enable_preview(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    rows: u64,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    if !lock(&PREVIEW_CLIENTS).contains(&player.entity_id()) {
        return false;
    }
    let Some(owner) = KINDS.read().ok().and_then(|k| {
        k.get(&kind)
            .filter(|entry| entry.catalogue_preview)
            .map(|entry| entry.mod_idx)
    }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        let sync = menu.sync_id();
        let results = menu.registered_results();
        let Some(search) = &mut menu.search else {
            return false;
        };
        if search.panel.is_some() {
            return false;
        }
        let Some((input, native)) = preview_binding(&mut search.input, owner, results, rows) else {
            return false;
        };
        let mut bytes = vec![
            VERSION,
            if native {
                RESULT_PREVIEW_OPEN
            } else {
                PREVIEW_OPEN
            },
            sync,
        ];
        bytes.extend(search.token.to_be_bytes());
        bytes.extend(input.token.to_be_bytes());
        if native {
            bytes.extend(results.to_be_bytes());
        }
        bytes.extend(rows.to_be_bytes());
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

fn preview_binding(
    stored: &mut Option<Binding>,
    owner: usize,
    results: u64,
    rows: u64,
) -> Option<(&Binding, bool)> {
    // A standalone binding is read-only and is available only for actual registered result slots.
    // Some(0) admits no V3 deposit and is never a V2 wheel binding.
    if stored.is_none() && (results == 0 || rows & !results != 0) {
        return None;
    }
    let input = stored.get_or_insert_with(|| Binding {
        token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
        sequence: 0,
        owner,
        preview_rows: 0,
        insert_rows: Some(0),
    });
    let insert = input.insert_rows?;
    let native = insert == 0;
    let allowed = if native { results } else { insert };
    if input.owner != owner || allowed == 0 || rows & !allowed != 0 {
        return None;
    }
    input.preview_rows = rows;
    Some((input, native))
}

fn enable_modified(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    insert_rows: Option<u64>,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    let clients = if insert_rows.is_some() {
        &*INSERT_CLIENTS
    } else {
        &*WHEEL_CLIENTS
    };
    if !lock(clients).contains(&player.entity_id()) {
        return false;
    }
    let Some(owner) = KINDS.read().ok().and_then(|k| {
        k.get(&kind)
            .filter(|entry| {
                if insert_rows.is_some() {
                    entry.catalogue_insert
                } else {
                    entry.catalogue_wheel
                }
            })
            .map(|entry| entry.mod_idx)
    }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        let Some(samples) = menu.wheel_samples() else {
            return false;
        };
        let (opcode, samples) = match insert_rows {
            Some(rows) if rows != 0 && rows & !samples == 0 => (INSERT_OPEN, rows),
            Some(_) => return false,
            None => (WHEEL_OPEN, samples),
        };
        let sync = menu.sync_id();
        let Some(search) = &mut menu.search else {
            return false;
        };
        if search.input.is_some() || search.panel.is_some() {
            return false;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut bytes = vec![VERSION, opcode, sync];
        bytes.extend(search.token.to_be_bytes());
        bytes.extend(token.to_be_bytes());
        bytes.extend(samples.to_be_bytes());
        search.input = Some(Binding {
            preview_rows: 0,
            insert_rows,
            token,
            sequence: 0,
            owner,
        });
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}
const MAX_PACKET: usize = 512 * 1024;
const MAX_HEIGHT: u16 = 640;
static CAPABLE: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub static TABLE: abi::CataloguePanelV1 = abi::CataloguePanelV1 {
    size: size_of::<abi::CataloguePanelV1>(),
    available,
    show,
};

pub(super) fn join(player: &Player) {
    if lock(&CLIENTS).contains(&player.entity_id()) {
        lock(&CAPABLE).insert(player.entity_id());
    }
}

pub(super) fn leave(id: i32) {
    lock(&WHEEL_CLIENTS).remove(&id);
    lock(&INSERT_CLIENTS).remove(&id);
    lock(&PREVIEW_CLIENTS).remove(&id);
    lock(&CAPABLE).remove(&id);
    lock(&PENDING).remove(&id);
}

unsafe extern "C" fn available(raw: abi::PlayerRef) -> bool {
    open_player(raw).is_some_and(|p| lock(&CAPABLE).contains(&p.entity_id()))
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
    if !lock(&CAPABLE).contains(&player.entity_id()) {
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
    revision: Option<u32>,
    kind: GhostClickKind,
    button: i32,
}

fn decode(bytes: &[u8]) -> Option<Selection> {
    if let [
        VERSION,
        opcode @ (WHEEL_INPUT | INSERT_INPUT | PREVIEW_INPUT),
        token @ ..,
        a,
        b,
        c,
        d,
        e,
        f,
        g,
        h,
        slot,
        mode,
    ] = bytes
    {
        if !matches!(
            (*opcode, *mode),
            (WHEEL_INPUT, 3..=5) | (INSERT_INPUT, 6..=7) | (PREVIEW_INPUT, 8)
        ) {
            return None;
        }
        return Some(Selection {
            token: u64::from_be_bytes(token.try_into().ok()?),
            sequence: u32::from_be_bytes([*a, *b, *c, *d]),
            index: usize::from(*slot),
            revision: Some(u32::from_be_bytes([*e, *f, *g, *h])),
            kind: GhostClickKind::Pickup,
            button: i32::from(*mode),
        });
    }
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
        revision: None,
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
    wheel_stack: Option<ItemStack>,
}

// A storage transaction may require the serial world tick. Keep one request per player.
static PENDING: LazyLock<Mutex<BTreeMap<i32, Pending>>> = LazyLock::new(Mutex::default);
static HAS_WORK: AtomicBool = AtomicBool::new(false);

fn eligible(player: &Player) -> bool {
    player.living_entity.is_alive()
        && !player.is_spectator()
        && lock(&CAPABLE).contains(&player.entity_id())
}

pub(super) async fn dispatch(server: &Arc<Server>, player: &Arc<Player>, bytes: &[u8]) {
    let Some(input) = decode(bytes) else { return };
    if !eligible(player) {
        return;
    }
    let handler = lock(&player.current_screen_handler).clone();
    let (cursor, wheel_stack) = {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        if !menu.can_use(player.as_ref()) {
            return;
        }
        let observed = if let Some(revision) = input.revision {
            if menu.search.as_ref().is_none_or(|s| s.panel.is_some())
                || menu.get_behaviour().revision.load(Ordering::Relaxed) != revision
            {
                return;
            }
            let Some(click) = menu.modified_target(input.index, input.button) else {
                return;
            };
            let Some(wheel) = menu.search.as_mut().and_then(|s| s.input.as_mut()) else {
                return;
            };
            if wheel.token != input.token
                || wheel.sequence >= input.sequence
                || !wheel.admits(input, &click.cursor)
            {
                return;
            }
            wheel.sequence = input.sequence;
            Some(click.stack)
        } else {
            if !menu
                .search
                .as_mut()
                .and_then(|s| s.panel.as_mut())
                .is_some_and(|p| p.claim(input))
            {
                return;
            }
            None
        };
        (lock(&menu.get_behaviour().cursor_stack).clone(), observed)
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
            wheel_stack,
        },
    );
    HAS_WORK.store(true, Ordering::Release);
}

pub fn tick() {
    super::slot_sweep::tick();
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
        if !menu.can_use(player)
            || !crate::player_transactions::same(
                &request.cursor,
                &lock(&menu.get_behaviour().cursor_stack),
            )
        {
            return;
        }
        let (click, owner) = if let Some(revision) = input.revision {
            let Some(wheel) = menu
                .search
                .as_ref()
                .filter(|s| s.panel.is_none())
                .and_then(|s| s.input.as_ref())
            else {
                return;
            };
            if wheel.token != input.token
                || wheel.sequence != input.sequence
                || !wheel.admits(input, &request.cursor)
                || menu.get_behaviour().revision.load(Ordering::Relaxed) != revision
            {
                return;
            }
            let Some(click) = menu.modified_target(input.index, input.button) else {
                return;
            };
            if !request
                .wheel_stack
                .as_ref()
                .is_some_and(|shown| crate::player_transactions::same(shown, &click.stack))
            {
                return;
            }
            (click, wheel.owner)
        } else {
            let Some(page) = menu.search.as_ref().and_then(|s| s.panel.as_ref()) else {
                return;
            };
            if page.token != input.token || page.sequence != input.sequence {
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
            (click, owner)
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
    fn wheel_input_carries_only_a_revision_address_and_mode() -> Result<(), &'static str> {
        let mut bytes = vec![VERSION, WHEEL_INPUT];
        bytes.extend(19u64.to_be_bytes());
        bytes.extend(4u32.to_be_bytes());
        bytes.extend(1234u32.to_be_bytes());
        bytes.extend([83, 3]);
        let input = decode(&bytes).ok_or("complete request")?;
        assert_eq!(
            (
                input.index,
                input.revision,
                input.token,
                input.sequence,
                input.button
            ),
            (83, Some(1234), 19, 4, 3)
        );
        assert!(decode(&bytes[..19]).is_none());
        bytes[19] = 2;
        assert!(decode(&bytes).is_none());
        bytes[19] = 6;
        assert!(decode(&bytes).is_none());
        bytes[1] = INSERT_INPUT;
        assert_eq!(
            decode(&bytes).ok_or("insert input")?.button,
            abi::MENU_CATALOGUE_INSERT_ENTIRE
        );
        bytes[19] = 8;
        assert!(decode(&bytes).is_none());
        bytes[1] = PREVIEW_INPUT;
        assert_eq!(
            decode(&bytes).ok_or("preview input")?.button,
            abi::MENU_CATALOGUE_PREVIEW
        );
        bytes[19] = 4;
        assert!(decode(&bytes).is_none());
        Ok(())
    }

    #[test]
    fn preview_grants_no_edit_to_a_genuine_result_row() -> Result<(), &'static str> {
        let mut binding = None;
        assert!(preview_binding(&mut binding, 5, 1, 2).is_none());
        assert!(binding.is_none());
        let (binding, native) =
            preview_binding(&mut binding, 5, 0b11, 0b10).ok_or("native binding")?;
        assert!(native);
        let mut click = Selection {
            token: binding.token,
            sequence: 1,
            index: 1,
            revision: Some(7),
            kind: GhostClickKind::Pickup,
            button: abi::MENU_CATALOGUE_PREVIEW,
        };
        assert!(binding.admits(click, ItemStack::EMPTY));
        click.index = 0;
        assert!(!binding.admits(click, ItemStack::EMPTY));
        click.index = 1;
        click.button = abi::MENU_CATALOGUE_INSERT_ENTIRE;
        let bucket = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
        assert!(!binding.admits(click, &bucket));
        click.button = abi::MENU_CATALOGUE_PREVIEW;
        assert!(!binding.admits(click, &bucket));
        click.button = abi::MENU_CATALOGUE_WHEEL_TO_CURSOR;
        assert!(!binding.admits(click, ItemStack::EMPTY));
        Ok(())
    }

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
