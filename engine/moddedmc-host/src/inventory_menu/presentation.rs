//! Versioned companion view of a managed inventory. Item traffic stays on the native menu.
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
static CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub static TABLE: abi::NativeScreenV1 = abi::NativeScreenV1 {
    size: size_of::<abi::NativeScreenV1>(),
    show,
    update,
    available,
    context,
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

unsafe extern "C" fn available(player: abi::PlayerRef) -> bool {
    open_player(player).is_some_and(|player| lock(&CLIENTS).contains(&player.entity_id()))
}

#[derive(Serialize)]
struct Position {
    index: u8,
    role: u8,
    x: u16,
    y: u16,
}

#[derive(Serialize)]
pub(super) struct Layout {
    width: u16,
    height: u16,
    inventory: [u16; 3],
    slots: Vec<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    texture: Option<Texture>,
}

#[derive(Serialize)]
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
    text: Option<(String, abi::NativeScreenTextFn)>,
}

impl Layout {
    fn decode(raw: &NativeScreenLayout) -> Option<Self> {
        let [x, y, hotbar] = raw.inventory;
        let fits = |x: u16, y: u16, w: u16, h: u16| {
            x.saturating_add(w) <= raw.width && y.saturating_add(h) <= raw.height
        };
        if !(176..=512).contains(&raw.width)
            || !(100..=512).contains(&raw.height)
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
        self.status.disabled & bit == 0 && (empty || self.cursor_controls & bit != 0)
    }

    #[cfg(test)]
    pub(super) fn status(&self) -> (&str, i16, u64) {
        (
            &self.status.text,
            self.status.progress,
            self.status.disabled,
        )
    }

    pub(super) fn claim_input(&mut self, token: u64, sequence: u32, slot: u8) -> bool {
        let bit = 1u64.checked_shl(u32::from(slot)).unwrap_or_default();
        if token != self.token || sequence <= self.last_input || self.controls & bit == 0 {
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

fn checked_text(bytes: &[u8]) -> Option<&str> {
    if bytes.len() > 150 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    (text.encode_utf16().count() <= 50 && !text.chars().any(char::is_control)).then_some(text)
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
    if initial.len > 150 || (initial.len != 0 && initial.ptr.is_null()) {
        return false;
    }
    // SAFETY: the mod borrows the bounded initial string for this call.
    let Some(initial) = checked_text(unsafe { initial.bytes() }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        let sync_id = menu.sync_id();
        let Some(presentation) = &mut menu.presentation else {
            return false;
        };
        if presentation.token != token || presentation.text.is_some() {
            return false;
        }
        presentation.text = Some((initial.to_owned(), submit));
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
        checked_text(text)?,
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

async fn dispatch_text(
    server: &Arc<Server>,
    player: &Arc<Player>,
    (token, sequence, text): (u64, u32, &str),
) {
    if !player.living_entity.is_alive()
        || player.is_spectator()
        || !lock(&CLIENTS).contains(&player.entity_id())
    {
        return;
    }
    let handler = lock(&player.current_screen_handler).clone();
    let is_current = || Arc::ptr_eq(&handler, &lock(&player.current_screen_handler));
    let (submit, context) = {
        let mut screen = lock(&handler);
        let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
            return;
        };
        if !menu.can_use(player.as_ref()) {
            return;
        }
        let Some(presentation) = &mut menu.presentation else {
            return;
        };
        let Some((_, submit)) = presentation.text else {
            return;
        };
        if token != presentation.token || sequence <= presentation.last_input {
            return;
        }
        presentation.last_input = sequence;
        (submit, Arc::clone(&menu.context))
    };
    if is_current()
        && !server
            .plugin_manager
            .fire(server, InventoryInteractEvent::new(player.clone()))
            .await
            .cancelled
        && is_current()
    {
        player.update_last_action_time();
        let world = player.world();
        // SAFETY: the callback borrows the current world, context and validated input.
        unsafe {
            submit(
                Arc::as_ptr(&world).cast(),
                abi::Str::new(&context),
                abi::Str::new(text.as_bytes()),
            );
        };
    }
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
            if bytes == [VERSION, 0] {
                lock(&CLIENTS).insert(player.entity_id());
                return;
            }
            if let Some(input) = text_input(bytes) {
                dispatch_text(server, player, input).await;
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_uses_the_view_token_and_bounds_utf16() {
        let mut data = vec![VERSION, 4];
        data.extend_from_slice(&42u64.to_be_bytes());
        data.extend_from_slice(&3u32.to_be_bytes());
        data.extend_from_slice(b"Anvil");
        assert_eq!(text_input(&data), Some((42, 3, "Anvil")));
        assert_eq!(text_input(&data[..14]), Some((42, 3, "")));
        data.push(b'\n');
        assert_eq!(text_input(&data), None);
        assert_eq!(checked_text("\u{1f7e2}".repeat(26).as_bytes()), None);
        assert!(checked_text("\u{1f7e2}".repeat(25).as_bytes()).is_some());
    }

    #[test]
    fn texture_regions_are_bounded_on_both_surfaces() {
        let layout = Layout {
            width: 176,
            height: 182,
            inventory: [8, 100, 158],
            slots: Vec::new(),
            texture: None,
        };
        let mut region = abi::ScreenTextureRegion {
            x: 0,
            y: 0,
            u: 0,
            v: 0,
            width: 176,
            height: 182,
        };
        let texture =
            |resource: &'static [u8], region: &abi::ScreenTextureRegion| abi::NativeScreenTexture {
                resource: abi::Str::new(resource),
                width: 256,
                height: 256,
                status_y: 17,
                regions: std::ptr::from_ref(region),
                count: 1,
            };
        let resource = b"example:textures/gui/screen.png";
        assert!(Texture::decode(&texture(resource, &region), &layout).is_some());
        region.u = 81;
        assert!(Texture::decode(&texture(resource, &region), &layout).is_none());
        region.u = 0;
        region.x = 1;
        assert!(Texture::decode(&texture(resource, &region), &layout).is_none());
        region.x = 0;
        assert!(
            Texture::decode(
                &texture(b"example:textures/../screen.png", &region),
                &layout
            )
            .is_none()
        );
    }

    #[test]
    fn input_has_fixed_length_version_and_no_replay() {
        let mut data = vec![VERSION, 2];
        data.extend_from_slice(&42u64.to_be_bytes());
        data.extend_from_slice(&3u32.to_be_bytes());
        data.push(1);
        assert_eq!(input(&data), Some((42, 3, 1)));
        assert_eq!(input(&data[..14]), None);
        data[0] += 1;
        assert_eq!(input(&data), None);

        let mut presentation = Presentation {
            token: 42,
            result: 0,
            controls: 1 << 1 | 1 << 2,
            cursor_controls: 1 << 2,
            status: Status {
                text: String::new(),
                progress: -1,
                disabled: 0,
            },
            last_input: 0,
            text: None,
        };
        assert!(!presentation.claim_input(41, 3, 1));
        assert!(!presentation.claim_input(42, 3, 9));
        assert!(presentation.claim_input(42, 3, 1));
        assert!(!presentation.claim_input(42, 3, 2));
        assert!(presentation.permits_control(1, true));
        assert!(!presentation.permits_control(1, false));
        assert!(presentation.permits_control(2, false));
        presentation.status.disabled = 1 << 2;
        assert!(!presentation.permits_control(2, true));
    }

    #[test]
    fn result_role_requires_native_take_only_slot() {
        let layout = Layout {
            texture: None,
            width: 176,
            height: 182,
            inventory: [8, 100, 160],
            slots: vec![Position {
                index: 0,
                role: Role::Result as u8,
                x: 8,
                y: 20,
            }],
        };
        let status = || Status {
            text: String::new(),
            progress: -1,
            disabled: 0,
        };
        let rule = |insert| SlotAccess { insert, take: true };
        assert!(Presentation::new(&layout, status(), &[rule(true)], 0).is_none());
        assert!(Presentation::new(&layout, status(), &[], 0).is_none());
        let presentation = Presentation::new(&layout, status(), &[rule(false)], 0);
        assert_eq!(presentation.map(|screen| screen.result), Some(1));
    }
}
