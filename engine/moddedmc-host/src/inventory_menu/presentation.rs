//! Versioned companion view of a managed inventory. Item traffic stays on the native menu.
mod graph;
mod live_text;
pub mod panel;
pub(in crate::inventory_menu) mod slot_sweep;
pub use live_text::LIVE_TEXT_TABLE;
pub mod transfer;
use std::{
    collections::HashSet,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    abi::{self, NativeScreenLayout, NativeScreenState},
    native_screen::Role,
};
use pumpkin_core::{
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        api::events::inventory::inventory_interact::InventoryInteractEvent,
        player::{
            inventory_interact::InventoryClickEvent,
            player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent,
        },
    },
    server::Server,
};
use pumpkin_inventory::screen_handler::{ClickType, ScreenHandler};
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::Serialize;

use super::{Player, SlotAccess, lock, managed, open_player};
use managed::screen::ManagedScreen;

const CHANNEL: &str = "moddedmc:native_screen";
const VERSION: u8 = 1;
const PHYSICAL_SEARCH_HELLO: u8 = 25;
const PHYSICAL_SEARCH_OPEN: u8 = 26;
const SLOT_STYLE_HELLO: u8 = 27;
const SLOT_STYLE_OPEN: u8 = 28;
static CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static CLIENTS_PHYSICAL_SEARCH: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static CLIENTS_SLOT_STYLE: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub static TABLE: abi::NativeScreenV1 = abi::NativeScreenV1 {
    size: size_of::<abi::NativeScreenV1>(),
    show,
    update,
    available,
    context,
};

pub static SEARCH_TABLE: abi::NativeScreenSearchV1 = abi::NativeScreenSearchV1 {
    size: size_of::<abi::NativeScreenSearchV1>(),
    attach: attach_search,
};

pub static WHEEL_TABLE: abi::NativeScreenSearchV2 = abi::NativeScreenSearchV2 {
    v1: abi::NativeScreenSearchV1 {
        size: size_of::<abi::NativeScreenSearchV2>(),
        attach: attach_search,
    },
    register_catalogue_wheel: super::stage_catalogue_wheel,
    enable_catalogue_wheel: panel::enable_wheel,
};

pub static INSERT_TABLE: abi::NativeScreenSearchV3 = abi::NativeScreenSearchV3 {
    v2: abi::NativeScreenSearchV2 {
        v1: abi::NativeScreenSearchV1 {
            size: size_of::<abi::NativeScreenSearchV3>(),
            attach: attach_search,
        },
        register_catalogue_wheel: super::stage_catalogue_wheel,
        enable_catalogue_wheel: panel::enable_wheel,
    },
    register_catalogue_insert: super::stage_catalogue_insert,
    enable_catalogue_insert: panel::enable_insert,
};

pub static PREVIEW_TABLE: abi::NativeScreenSearchV4 = abi::NativeScreenSearchV4 {
    v3: abi::NativeScreenSearchV3 {
        v2: abi::NativeScreenSearchV2 {
            v1: abi::NativeScreenSearchV1 {
                size: size_of::<abi::NativeScreenSearchV4>(),
                attach: attach_search,
            },
            register_catalogue_wheel: super::stage_catalogue_wheel,
            enable_catalogue_wheel: panel::enable_wheel,
        },
        register_catalogue_insert: super::stage_catalogue_insert,
        enable_catalogue_insert: panel::enable_insert,
    },
    register_catalogue_preview: super::stage_catalogue_preview,
    enable_catalogue_preview: panel::enable_preview,
};

pub static PHYSICAL_SEARCH_TABLE: abi::NativeScreenSearchV5 = abi::NativeScreenSearchV5 {
    v4: abi::NativeScreenSearchV4 {
        v3: abi::NativeScreenSearchV3 {
            v2: abi::NativeScreenSearchV2 {
                v1: abi::NativeScreenSearchV1 {
                    size: size_of::<abi::NativeScreenSearchV5>(),
                    attach: attach_search,
                },
                register_catalogue_wheel: super::stage_catalogue_wheel,
                enable_catalogue_wheel: panel::enable_wheel,
            },
            register_catalogue_insert: super::stage_catalogue_insert,
            enable_catalogue_insert: panel::enable_insert,
        },
        register_catalogue_preview: super::stage_catalogue_preview,
        enable_catalogue_preview: panel::enable_preview,
    },
    attach_physical,
};

pub static SLOT_STYLE_TABLE: abi::NativeScreenSlotStyleV1 = abi::NativeScreenSlotStyleV1 {
    size: size_of::<abi::NativeScreenSlotStyleV1>(),
    attach: attach_slot_style,
};

pub static SLOT_STYLE_SWEEP_TABLE: abi::NativeScreenSlotStyleV2 = abi::NativeScreenSlotStyleV2 {
    v1: abi::NativeScreenSlotStyleV1 {
        size: size_of::<abi::NativeScreenSlotStyleV2>(),
        attach: attach_slot_style,
    },
    attach_sweep: slot_sweep::attach,
};

pub static TEXT_TABLE: abi::NativeScreenTextV1 = abi::NativeScreenTextV1 {
    size: size_of::<abi::NativeScreenTextV1>(),
    attach: attach_text,
};

pub static TEXTURED_TABLE: abi::NativeScreenV2 = abi::NativeScreenV2 {
    v1: abi::NativeScreenV1 {
        size: size_of::<abi::NativeScreenV2>(),
        show,
        update,
        available,
        context,
    },
    show_textured,
};

pub static TREE_TABLE: abi::NativeScreenV3 = abi::NativeScreenV3 {
    v2: abi::NativeScreenV2 {
        v1: abi::NativeScreenV1 {
            size: size_of::<abi::NativeScreenV3>(),
            show,
            update,
            available,
            context,
        },
        show_textured,
    },
    tree_available: graph::available,
    tree: graph::attach,
};

unsafe extern "C" fn available(player: abi::PlayerRef) -> bool {
    open_player(player).is_some_and(|player| lock(&CLIENTS).contains(&player.entity_id()))
}

#[derive(Serialize, PartialEq, Eq)]
struct Position {
    index: u8,
    role: u8,
    x: u16,
    y: u16,
}

#[derive(Serialize, PartialEq, Eq)]
pub(super) struct Layout {
    width: u16,
    height: u16,
    inventory: [u16; 3],
    slots: Vec<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    texture: Option<Texture>,
}

#[derive(Serialize, PartialEq, Eq)]
struct Texture {
    resource: String,
    width: u16,
    height: u16,
    status_y: u16,
    regions: Vec<[u16; 6]>,
}

impl Texture {
    fn decode(raw: &abi::NativeScreenTexture, layout: &Layout) -> Option<Self> {
        if !(1..=4096).contains(&raw.width)
            || !(1..=4096).contains(&raw.height)
            || raw.status_y > layout.height.saturating_sub(9)
            || !(1..=8).contains(&raw.count)
            || raw.regions.is_null()
            || raw.resource.ptr.is_null()
            || !(1..=200).contains(&raw.resource.len)
        {
            return None;
        }
        // SAFETY: the mod borrows a bounded UTF-8 resource and the region array for this call.
        let resource = std::str::from_utf8(unsafe { raw.resource.bytes() }).ok()?;
        let (_, path) = resource.split_once(':')?;
        if !path.starts_with("textures/")
            || !std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            || resource.contains("..")
            || !crate::content_pack::valid_model(resource)
        {
            return None;
        }
        // SAFETY: the ABI caller provides count initialized regions.
        let regions = unsafe { std::slice::from_raw_parts(raw.regions, raw.count) }
            .iter()
            .map(|r| {
                let fits = |origin: u16, size: u16, limit: u16| {
                    size != 0 && origin.checked_add(size).is_some_and(|end| end <= limit)
                };
                (fits(r.x, r.width, layout.width)
                    && fits(r.y, r.height, layout.height)
                    && fits(r.u, r.width, raw.width)
                    && fits(r.v, r.height, raw.height))
                .then_some([r.x, r.y, r.u, r.v, r.width, r.height])
            })
            .collect::<Option<_>>()?;
        Some(Self {
            resource: resource.to_owned(),
            width: raw.width,
            height: raw.height,
            status_y: raw.status_y,
            regions,
        })
    }
}

#[derive(Serialize, PartialEq, Eq)]
pub(super) struct Status {
    text: String,
    progress: i16,
    disabled: u64,
}

pub(super) struct Presentation {
    pub token: u64,
    pub result: u64,
    controls: u64,
    cursor_controls: u64,
    status: Status,
    last_input: u32,
    text: Option<(String, live_text::Field)>,
}

impl Layout {
    fn decode(raw: &NativeScreenLayout) -> Option<Self> {
        Self::bounded(raw, 512)
    }

    fn bounded(raw: &NativeScreenLayout, max_height: u16) -> Option<Self> {
        let [x, y, hotbar] = raw.inventory;
        let fits = |x: u16, y: u16, w: u16, h: u16| {
            x.saturating_add(w) <= raw.width && y.saturating_add(h) <= raw.height
        };
        if !(176..=512).contains(&raw.width)
            || !(100..=max_height).contains(&raw.height)
            || !fits(x, y, 160, 52)
            || !fits(x, hotbar, 160, 16)
            || raw.count > 54
            || raw.slots.is_null()
        {
            return None;
        }
        // SAFETY: the ABI caller provides count initialized slot descriptors for this call.
        let positions = unsafe { std::slice::from_raw_parts(raw.slots, raw.count) };
        let mut seen = 0u64;
        let mut slots = Vec::with_capacity(raw.count);
        for slot in positions {
            if slot.index >= 54
                || slot.role > Role::Display as u8
                || !fits(slot.x, slot.y, 16, 16)
                || seen & (1 << slot.index) != 0
            {
                return None;
            }
            seen |= 1 << slot.index;
            slots.push(Position {
                index: slot.index,
                role: slot.role,
                x: slot.x,
                y: slot.y,
            });
        }
        Some(Self {
            width: raw.width,
            height: raw.height,
            inventory: raw.inventory,
            slots,
            texture: None,
        })
    }
}

impl Status {
    fn decode(raw: &NativeScreenState) -> Option<Self> {
        if raw.text.len > 256 || !(-1..=100).contains(&raw.progress) {
            return None;
        }
        // SAFETY: the ABI caller borrows the status bytes during this synchronous call.
        let text = std::str::from_utf8(unsafe { raw.text.bytes() }).ok()?;
        if text.chars().any(char::is_control) {
            return None;
        }
        Some(Self {
            text: text.to_owned(),
            progress: raw.progress,
            disabled: raw.disabled_controls,
        })
    }
}

impl Presentation {
    pub(super) fn new(
        layout: &Layout,
        status: Status,
        access: &[SlotAccess],
        controls: u64,
    ) -> Option<Self> {
        let mut result = 0;
        let mut declared_controls = 0;
        let mut cursor_controls = 0;
        for slot in &layout.slots {
            let rule = access.get(usize::from(slot.index))?;
            let bit = 1 << slot.index;
            let control =
                slot.role == Role::Control as u8 || slot.role == Role::CursorControl as u8;
            if control != (controls & bit != 0) {
                return None;
            }
            if slot.role == Role::Result as u8 {
                if rule.insert || !rule.take {
                    return None;
                }
                result |= bit;
            }
            if slot.role == Role::Display as u8 && (rule.insert || rule.take) {
                return None;
            }
            if control {
                declared_controls |= bit;
                if slot.role == Role::CursorControl as u8 {
                    cursor_controls |= bit;
                }
            }
        }
        if status.disabled & !declared_controls != 0 {
            return None;
        }
        Some(Self {
            token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
            result,
            controls: declared_controls,
            cursor_controls,
            status,
            last_input: 0,
            text: None,
        })
    }

    fn send(&self, player: &Player, sync_id: u8, layout: Option<&Layout>) {
        #[derive(Serialize)]
        struct MenuMessage<'a> {
            menu: u8,
            token: u64,
            state: &'a Status,
            #[serde(skip_serializing_if = "Option::is_none")]
            live_confirm: Option<u8>,
            #[serde(skip_serializing_if = "Option::is_none")]
            input: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            layout: Option<&'a Layout>,
        }
        if !lock(&CLIENTS).contains(&player.entity_id()) {
            return;
        }
        let message = MenuMessage {
            menu: sync_id,
            token: self.token,
            state: &self.status,
            live_confirm: self.text.as_ref().and_then(|(_, field)| field.confirm()),
            input: self.text.as_ref().map(|(initial, _)| initial.as_str()),
            layout,
        };
        let mut bytes = vec![VERSION, if layout.is_some() { 1 } else { 3 }];
        if serde_json::to_writer(&mut bytes, &message).is_ok() {
            player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        }
    }

    pub(super) fn permits_control(&self, slot: usize, empty: bool) -> bool {
        let bit = 1u64.checked_shl(slot as u32).unwrap_or_default();
        self.status.disabled & bit == 0
            && (empty || self.cursor_controls & bit != 0)
            && !self
                .text
                .as_ref()
                .is_some_and(|(_, field)| field.blocked(slot))
    }

    pub(super) fn claim_input(&mut self, token: u64, sequence: u32, slot: u8) -> bool {
        let bit = 1u64.checked_shl(u32::from(slot)).unwrap_or_default();
        if token != self.token
            || sequence <= self.last_input
            || self.controls & bit == 0
            || self
                .text
                .as_ref()
                .is_some_and(|(_, field)| field.blocked(usize::from(slot)))
        {
            return false;
        }
        self.last_input = sequence;
        true
    }
}

fn with_view<T: Default>(
    player: &Player,
    kind: u64,
    inventory: u64,
    apply: impl FnOnce(&mut ManagedScreen) -> T,
) -> T {
    // Keep the current handler installed through mutation and packet enqueue.
    let current = lock(&player.current_screen_handler);
    let mut handler = lock(&current);
    let id = (player.world().uuid, kind, inventory);
    if !managed::is_open_view(&*handler, id) {
        return T::default();
    }
    handler
        .as_any_mut()
        .downcast_mut::<ManagedScreen>()
        .filter(|menu| menu.can_use(player))
        .map_or_else(T::default, apply)
}

unsafe extern "C" fn context(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    out: abi::Sink,
) -> u64 {
    let Some(player) = open_player(player) else {
        return 0;
    };
    with_view(player, kind, inventory, |menu| {
        let Some(presentation) = &menu.presentation else {
            return 0;
        };
        // SAFETY: the caller supplies a sink live for the synchronous copy.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&menu.context)) };
        presentation.token
    })
}

unsafe extern "C" fn show(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    layout: *const NativeScreenLayout,
    status: *const NativeScreenState,
) -> u64 {
    // SAFETY: the caller supplies the same borrowed descriptors.
    unsafe { show_textured(player, kind, inventory, layout, status, std::ptr::null()) }
}

unsafe extern "C" fn show_textured(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    layout: *const NativeScreenLayout,
    status: *const NativeScreenState,
    texture: *const abi::NativeScreenTexture,
) -> u64 {
    // SAFETY: the mod borrows the layout and status for this call.
    let (Some(player), Some(mut layout), Some(status)) = (
        open_player(player),
        unsafe { layout.as_ref() }.and_then(Layout::decode),
        unsafe { status.as_ref() }.and_then(Status::decode),
    ) else {
        return 0;
    };
    // SAFETY: the optional texture descriptor is borrowed for this call.
    if let Some(texture) = unsafe { texture.as_ref() } {
        let Some(texture) = Texture::decode(texture, &layout) else {
            return 0;
        };
        layout.texture = Some(texture);
    }
    with_view(player, kind, inventory, |menu| {
        let sync_id = menu.sync_id();
        let Some(presentation) = menu.install_presentation(&layout, status) else {
            return 0;
        };
        presentation.send(player, sync_id, Some(&layout));
        presentation.token
    })
}

unsafe extern "C" fn update(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    token: u64,
    status: *const NativeScreenState,
) -> bool {
    // SAFETY: the mod borrows the status for this call.
    let (Some(player), Some(status)) = (
        open_player(player),
        unsafe { status.as_ref() }.and_then(Status::decode),
    ) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        let sync_id = menu.sync_id();
        let Some(presentation) = &mut menu.presentation else {
            return false;
        };
        if token != presentation.token || status.disabled & !presentation.controls != 0 {
            return false;
        }
        if presentation.status != status {
            presentation.status = status;
            presentation.send(player, sync_id, None);
        }
        true
    })
}

const MAX_SEARCH_UNITS: u16 = 256;
const TEXT_UNITS: u16 = 50;

fn checked_text(bytes: &[u8], limit: u16) -> Option<&str> {
    if bytes.len() > 3 * usize::from(limit) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    (text.encode_utf16().count() <= usize::from(limit) && !text.chars().any(char::is_control))
        .then_some(text)
}

pub(super) struct Search {
    panel: Option<panel::Page>,
    input: Option<panel::Binding>,
    token: u64,
    last_input: u32,
    inventory: u64,
    limit: u16,
    handler: SearchHandler,
}

#[derive(Clone, Copy)]
enum SearchHandler {
    Catalogue(abi::NativeScreenSearchFn),
    Physical(abi::NativeScreenPhysicalSearchFn),
}

unsafe extern "C" fn attach_search(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    limit: u16,
    initial: abi::Str,
    submit: abi::NativeScreenSearchFn,
) -> bool {
    #[derive(Serialize)]
    struct OpenSearch<'a> {
        menu: u8,
        token: u64,
        input: &'a str,
        limit: u16,
    }
    let Some(player) = open_player(player) else {
        return false;
    };
    if !lock(&CLIENTS).contains(&player.entity_id()) {
        return false;
    }
    // SAFETY: the mod borrows the initial text for this call.
    let Some(input) = (unsafe { initial_text(initial, limit) }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if menu.search.is_some() || menu.presentation.is_some() {
            return false;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let message = OpenSearch {
            menu: menu.sync_id(),
            token,
            input,
            limit,
        };
        let mut bytes = vec![VERSION, 5];
        if serde_json::to_writer(&mut bytes, &message).is_err() {
            return false;
        }
        menu.search = Some(Search {
            panel: None,
            input: None,
            token,
            last_input: 0,
            inventory,
            limit,
            handler: SearchHandler::Catalogue(submit),
        });
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

unsafe extern "C" fn attach_slot_style(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    samples: u64,
    gestures: u64,
) -> bool {
    #[derive(Serialize)]
    struct SlotStyle {
        menu: u8,
        samples: u64,
        gestures: u64,
    }
    let Some(player) = open_player(player) else {
        return false;
    };
    if !lock(&CLIENTS_SLOT_STYLE).contains(&player.entity_id()) {
        return false;
    }
    with_view(player, kind, inventory, |menu| {
        if !menu.admits_slot_style(samples, gestures) {
            return false;
        }
        menu.clear_slot_sweep();
        let mut bytes = vec![VERSION, SLOT_STYLE_OPEN];
        if serde_json::to_writer(
            &mut bytes,
            &SlotStyle {
                menu: menu.sync_id(),
                samples,
                gestures,
            },
        )
        .is_err()
        {
            return false;
        }
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

unsafe extern "C" fn attach_physical(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    slots: u64,
    limit: u16,
    initial: abi::Str,
    submit: abi::NativeScreenPhysicalSearchFn,
) -> bool {
    #[derive(Serialize)]
    struct OpenPhysicalSearch<'a> {
        menu: u8,
        token: u64,
        input: &'a str,
        limit: u16,
        slots: u64,
    }
    let Some(player) = open_player(player) else {
        return false;
    };
    if !lock(&CLIENTS_PHYSICAL_SEARCH).contains(&player.entity_id()) {
        return false;
    }
    // SAFETY: the mod borrows the initial text for this call.
    let Some(input) = (unsafe { initial_text(initial, limit) }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if menu.search.is_some()
            || menu.presentation.as_ref().is_some_and(|p| p.text.is_some())
            || !menu.admits_physical_search(slots)
        {
            return false;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let message = OpenPhysicalSearch {
            menu: menu.sync_id(),
            token,
            input,
            limit,
            slots,
        };
        let mut bytes = vec![VERSION, PHYSICAL_SEARCH_OPEN];
        if serde_json::to_writer(&mut bytes, &message).is_err() {
            return false;
        }
        menu.search = Some(Search {
            panel: None,
            input: None,
            token,
            last_input: 0,
            inventory,
            limit,
            handler: SearchHandler::Physical(submit),
        });
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        true
    })
}

// SAFETY: the caller must keep the ABI string alive for the returned borrow.
unsafe fn initial_text<'a>(initial: abi::Str, limit: u16) -> Option<&'a str> {
    if !(1..=MAX_SEARCH_UNITS).contains(&limit)
        || initial.len > 3 * usize::from(limit)
        || (initial.len != 0 && initial.ptr.is_null())
    {
        return None;
    }
    // SAFETY: the mod lends this bounded string for the duration of the call.
    checked_text(unsafe { initial.bytes() }, limit)
}

unsafe extern "C" fn attach_text(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    token: u64,
    initial: abi::Str,
    submit: abi::NativeScreenTextFn,
) -> bool {
    let Some(player) = open_player(player) else {
        return false;
    };
    // SAFETY: the mod borrows the initial text for this call.
    let Some(initial) = (unsafe { initial_text(initial, TEXT_UNITS) }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if menu.search.is_some() {
            return false;
        }
        let sync_id = menu.sync_id();
        let Some(presentation) = &mut menu.presentation else {
            return false;
        };
        if presentation.token != token || presentation.text.is_some() {
            return false;
        }
        presentation.text = Some((initial.to_owned(), live_text::Field::Explicit(submit)));
        presentation.send(player, sync_id, None);
        true
    })
}

fn text_input(bytes: &[u8]) -> Option<(u64, u32, &str)> {
    let [VERSION, 4, token @ ..] = bytes else {
        return None;
    };
    let (token, rest) = token.split_at_checked(8)?;
    let (sequence, text) = rest.split_at_checked(4)?;
    Some((
        u64::from_be_bytes(token.try_into().ok()?),
        u32::from_be_bytes(sequence.try_into().ok()?),
        checked_text(text, MAX_SEARCH_UNITS)?,
    ))
}

fn input(bytes: &[u8]) -> Option<(u64, u32, u8)> {
    let [VERSION, 2, token @ .., a, b, c, d, slot] = bytes else {
        return None;
    };
    Some((
        u64::from_be_bytes(token.try_into().ok()?),
        u32::from_be_bytes([*a, *b, *c, *d]),
        *slot,
    ))
}

pub fn attach(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(Payload),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}

enum Submission {
    Text,
    Recipe,
}

impl Submission {
    fn begin(&self, menu: &mut ManagedScreen, token: u64, sequence: u32) -> bool {
        if self
            .sequence(menu, token)
            .is_none_or(|last| sequence <= *last)
        {
            return false;
        }
        if matches!(self, Self::Text)
            && let Some((_, field)) = menu.presentation.as_mut().and_then(|p| p.text.as_mut())
            && !field.begin(sequence)
        {
            return false;
        }
        self.sequence(menu, token).is_some_and(|last| {
            *last = sequence;
            true
        })
    }

    fn action(
        &self,
        handler: &crate::inventory_menu::ScreenView,
        player: &Player,
        token: u64,
        sequence: u32,
    ) -> Option<InputAction> {
        let mut screen = lock(handler);
        let menu = screen.as_any_mut().downcast_mut::<ManagedScreen>()?;
        if !menu.can_use(player) || self.sequence(menu, token).as_deref() != Some(&sequence) {
            return None;
        }
        if matches!(self, Self::Recipe) {
            return menu.transfer.map(InputAction::Transfer);
        }
        if let Some(search) = &menu.search {
            return Some(match search.handler {
                SearchHandler::Catalogue(submit) => InputAction::Search(submit, search.inventory),
                SearchHandler::Physical(submit) => {
                    InputAction::SearchPhysical(submit, Arc::clone(&menu.context))
                }
            });
        }
        let (_, submit) = menu.presentation.as_ref()?.text.as_ref()?;
        Some(InputAction::Submit(*submit, Arc::clone(&menu.context)))
    }

    fn sequence<'m>(&self, menu: &'m mut ManagedScreen, token: u64) -> Option<&'m mut u32> {
        match self {
            Self::Text => text_sequence(menu, token),
            Self::Recipe => {
                if !lock(&menu.get_behaviour().cursor_stack).is_empty() {
                    return None;
                }
                menu.transfer.as_mut()?.sequence(token)
            }
        }
    }
}

enum InputAction {
    Transfer(transfer::Binding),
    Submit(live_text::Field, Arc<[u8]>),
    Search(abi::NativeScreenSearchFn, u64),
    SearchPhysical(abi::NativeScreenPhysicalSearchFn, Arc<[u8]>),
}

fn text_sequence(menu: &mut ManagedScreen, token: u64) -> Option<&mut u32> {
    if let Some(search) = &mut menu.search {
        return (search.token == token).then_some(&mut search.last_input);
    }
    let presentation = menu.presentation.as_mut()?;
    (presentation.text.is_some() && presentation.token == token)
        .then_some(&mut presentation.last_input)
}

async fn dispatch_input(
    submission: Submission,
    server: &Arc<Server>,
    player: &Arc<Player>,
    (token, sequence, text): (u64, u32, &str),
) {
    let eligible = || {
        player.living_entity.is_alive()
            && !player.is_spectator()
            && lock(&CLIENTS).contains(&player.entity_id())
    };
    if !eligible() {
        return;
    }
    let handler = lock(&player.current_screen_handler).clone();
    let is_current = || Arc::ptr_eq(&handler, &lock(&player.current_screen_handler));
    {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        if !menu.can_use(player.as_ref()) {
            return;
        }
        let limit = menu
            .search
            .as_ref()
            .map_or(TEXT_UNITS, |search| search.limit);
        if matches!(submission, Submission::Text)
            && text.encode_utf16().count() > usize::from(limit)
        {
            return;
        }
        if !submission.begin(menu, token, sequence) {
            return;
        }
    };
    if !is_current()
        || server
            .plugin_manager
            .fire(server, InventoryInteractEvent::new(player.clone()))
            .await
            .cancelled
        || !eligible()
        || !is_current()
    {
        live_text::acknowledge(player, &handler, token, sequence, false);
        return;
    }
    // A newer edit or a changed menu during plugin dispatch supersedes this request.
    let Some(action) = submission.action(&handler, player, token, sequence) else {
        live_text::acknowledge(player, &handler, token, sequence, false);
        return;
    };
    if !is_current() {
        return;
    }
    player.update_last_action_time();
    let world = player.world();
    let world_ref = Arc::as_ptr(&world).cast();
    let input = abi::Str::new(text.as_bytes());
    // SAFETY: the callbacks borrow the current world, player, context and validated input.
    unsafe {
        match action {
            InputAction::Transfer(binding) => binding.enqueue(player, text),
            InputAction::Submit(live_text::Field::Explicit(submit), context) => {
                submit(world_ref, abi::Str::new(&context), input);
            }
            InputAction::Submit(live_text::Field::Preview { edit, .. }, context) => {
                let accepted = edit(world_ref, abi::Str::new(&context), input);
                live_text::acknowledge(player, &handler, token, sequence, accepted);
            }
            InputAction::SearchPhysical(submit, context) => submit(
                world_ref,
                abi::PlayerRef(Arc::as_ptr(player).cast()),
                abi::Str::new(&context),
                input,
            ),
            InputAction::Search(submit, inventory) => submit(
                world_ref,
                abi::PlayerRef(Arc::as_ptr(player).cast()),
                inventory,
                input,
            ),
        }
    }
}

fn accept_capability(player: &Player, bytes: &[u8]) -> bool {
    match bytes {
        [VERSION, 0] => {
            lock(&CLIENTS).insert(player.entity_id());
        }
        [VERSION, PHYSICAL_SEARCH_HELLO] => {
            lock(&CLIENTS_PHYSICAL_SEARCH).insert(player.entity_id());
        }
        [VERSION, SLOT_STYLE_HELLO] => {
            lock(&CLIENTS_SLOT_STYLE).insert(player.entity_id());
        }
        [VERSION, slot_sweep::HELLO] => slot_sweep::join(player),
        [VERSION, live_text::HELLO] => live_text::join(player),
        [VERSION, graph::HELLO] => graph::join(player),
        [VERSION, panel::HELLO] => panel::join(player),
        [VERSION, panel::WHEEL_HELLO] => panel::wheel_join(player),
        [VERSION, panel::INSERT_HELLO] => panel::insert_join(player),
        [VERSION, panel::PREVIEW_HELLO] => panel::preview_join(player),
        _ => return false,
    }
    true
}

struct Payload;
impl EventRwHandler<PlayerCustomPayloadEvent> for Payload {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL {
                return;
            }
            let player = &event.player;
            let bytes = event.data.as_ref();
            if accept_capability(player, bytes) {
                return;
            }
            if bytes.starts_with(&[VERSION, panel::CLICK])
                || bytes.starts_with(&[VERSION, panel::WHEEL_INPUT])
                || bytes.starts_with(&[VERSION, panel::INSERT_INPUT])
                || bytes.starts_with(&[VERSION, panel::PREVIEW_INPUT])
            {
                panel::dispatch(server, player, bytes).await;
                return;
            }
            if bytes.starts_with(&[VERSION, slot_sweep::INPUT]) {
                slot_sweep::dispatch(server, player, bytes).await;
                return;
            }
            if let Some(input) = text_input(bytes) {
                dispatch_input(Submission::Text, server, player, input).await;
                return;
            }
            if let Some(recipe) = transfer::request(bytes) {
                dispatch_input(Submission::Recipe, server, player, recipe).await;
                return;
            }
            let Some((token, sequence, slot)) = input(bytes) else {
                return;
            };
            if !player.living_entity.is_alive() || !lock(&CLIENTS).contains(&player.entity_id()) {
                return;
            }
            let handler = lock(&player.current_screen_handler).clone();
            let is_current = || Arc::ptr_eq(&handler, &lock(&player.current_screen_handler));
            let click = {
                let mut screen = lock(&handler);
                let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
                    return;
                };
                if !menu.claim_presentation_input(player.as_ref(), token, sequence, slot) {
                    return;
                }
                let behaviour = menu.get_behaviour();
                InventoryClickEvent::new(
                    player,
                    menu.window_type(),
                    ClickType::Left,
                    i16::from(slot),
                    i16::from(slot),
                    behaviour
                        .slots
                        .get(usize::from(slot))
                        .map(|slot| slot.get_cloned_stack()),
                    Some(lock(&behaviour.cursor_stack).clone()),
                    -1,
                )
            };
            if !is_current() {
                return;
            }
            player.update_last_action_time();
            // The payload handler already runs inside Pumpkin's event dispatch.
            let plugins = &server.plugin_manager;
            if plugins.fire(server, click).await.cancelled
                || plugins
                    .fire(server, InventoryInteractEvent::new(player.clone()))
                    .await
                    .cancelled
            {
                if is_current() {
                    lock(&handler).cancel();
                }
                return;
            }

            // Plugins may have changed the view or cursor during dispatch.
            if !player.living_entity.is_alive() || !is_current() {
                return;
            }
            let action = lock(&handler)
                .as_any()
                .downcast_ref::<ManagedScreen>()
                .and_then(|menu| menu.presentation_action(player.as_ref(), slot));
            if let Some(action) = action
                && is_current()
            {
                action(player.as_ref());
            }
        })
    }
}

struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            lock(&CLIENTS).remove(&event.player.entity_id());
            lock(&CLIENTS_PHYSICAL_SEARCH).remove(&event.player.entity_id());
            lock(&CLIENTS_SLOT_STYLE).remove(&event.player.entity_id());
            slot_sweep::leave(event.player.entity_id());
            live_text::leave(event.player.entity_id());
            graph::leave(event.player.entity_id());
            panel::leave(event.player.entity_id());
            transfer::leave(event.player.entity_id());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::text_input;

    #[test]
    fn native_text_frames_use_big_endian_ids_and_count_utf16_units() {
        let mut packet = vec![1, 4, 0, 0, 0, 0, 0, 0, 1, 2, 0, 0, 1, 3];
        assert_eq!(text_input(&packet), Some((258, 259, "")));
        assert_eq!(text_input(&packet[..13]), None);
        packet.extend_from_slice("\u{1fab5}".repeat(128).as_bytes());
        assert_eq!(
            text_input(&packet).map(|(_, _, s)| s.chars().count()),
            Some(128)
        );
        packet.push(b'x');
        assert_eq!(text_input(&packet), None);
        packet.truncate(14);
        packet.push(b'\n');
        assert_eq!(text_input(&packet), None);
        packet[14] = 0xff;
        assert_eq!(text_input(&packet), None);
    }
}
