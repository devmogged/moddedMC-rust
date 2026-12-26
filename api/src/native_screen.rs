//! Presentation and control input for an open managed inventory.
use std::num::NonZeroU64;

use crate::{InterfacePrefix, InterfaceUnavailable, Player, abi, inventory_menu::MenuKind};

#[derive(Clone, Copy)]
pub struct Screens(
    InterfacePrefix<abi::NativeScreenV1>,
    Option<InterfacePrefix<abi::NativeScreenV2>>,
);

pub use abi::ScreenTextureRegion as TextureRegion;

pub struct Texture<'a> {
    pub resource: &'a str,
    pub width: u16,
    pub height: u16,
    /// Vertical position of the status line, measured from the screen top.
    pub status_y: u16,
    pub regions: &'a [TextureRegion],
}

impl Texture<'_> {
    pub(crate) fn raw(&self) -> abi::NativeScreenTexture {
        abi::NativeScreenTexture {
            resource: abi::Str::new(self.resource.as_bytes()),
            width: self.width,
            height: self.height,
            status_y: self.status_y,
            regions: self.regions.as_ptr(),
            count: self.regions.len(),
        }
    }
}

/// Identifies one open managed inventory presentation.
#[derive(Clone, Copy)]
pub struct View {
    kind: MenuKind,
    inventory: u64,
    token: NonZeroU64,
}

pub fn require() -> Result<Screens, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:native_screen v1.
    unsafe {
        InterfacePrefix::require(
            abi::NATIVE_SCREEN,
            1,
            std::mem::offset_of!(abi::NativeScreenV1, update) + size_of::<usize>(),
        )
    }
    .map(|v1| {
        // SAFETY: v2 appends the textured show operation to the v1 prefix.
        let v2 = unsafe {
            InterfacePrefix::require(abi::NATIVE_SCREEN, 2, size_of::<abi::NativeScreenV2>())
        };
        Screens(v1, v2.ok())
    })
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Role {
    Storage = 0,
    Input = 1,
    Result = 2,
    Control = 3,
    CursorControl = 4,
    Head = 5,
    Chest = 6,
    Legs = 7,
    Feet = 8,
    Display = 9,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Slot {
    pub index: u8,
    pub role: Role,
    pub x: u16,
    pub y: u16,
}

pub struct Layout<'a> {
    pub width: u16,
    pub height: u16,
    pub inventory: [u16; 3],
    pub slots: &'a [Slot],
}

impl Layout<'_> {
    pub(crate) fn raw(&self) -> abi::NativeScreenLayout {
        abi::NativeScreenLayout {
            width: self.width,
            height: self.height,
            inventory: self.inventory,
            slots: self.slots.as_ptr().cast(),
            count: self.slots.len(),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct State<'a> {
    /// A short status line. Empty hides the line.
    pub text: &'a str,
    /// A progress bar from 0 to 100. None hides the bar.
    pub progress: Option<u8>,
    /// Native control slots suppressed in both the companion and the host.
    pub disabled_controls: u64,
}

impl State<'_> {
    fn raw(self) -> abi::NativeScreenState {
        abi::NativeScreenState {
            text: abi::Str::new(self.text.as_bytes()),
            progress: self.progress.map_or(-1, i16::from),
            disabled_controls: self.disabled_controls,
        }
    }
}

impl Screens {
    /// Copy the opening context and capture a status-update handle for this exact view.
    pub fn context(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
    ) -> Option<(View, Vec<u8>)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::NativeScreenV1, context))?;
        let mut context = Vec::new();
        // SAFETY: the checked extension writes to this borrowed sink synchronously.
        let token = unsafe {
            ((&raw const (*api).context).read())(
                player.raw,
                kind.0,
                inventory,
                crate::content::sink(&mut context),
            )
        };
        Some((
            View {
                kind,
                inventory,
                token: NonZeroU64::new(token)?,
            },
            context,
        ))
    }

    /// False for clients that only support the native container fallback.
    pub fn available(self, player: &Player<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::NativeScreenV1, available))
        else {
            return false;
        };
        // SAFETY: the checked table includes available and the handle is borrowed.
        unsafe { ((&raw const (*api).available).read())(player.raw) }
    }

    /// Decorate the current managed view and apply its slot and control policies.
    /// Each open gets a new session. Call once immediately after opening the view.
    pub fn show(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        layout: Layout<'_>,
        state: State<'_>,
    ) -> bool {
        self.show_view(player, kind, inventory, layout, state)
            .is_some()
    }

    /// Decorate the current view and return its handle for later status updates.
    pub fn show_view(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        layout: Layout<'_>,
        state: State<'_>,
    ) -> Option<View> {
        self.install(player, kind, inventory, layout, state, None)
    }

    /// Use resource-pack art when available. The managed slot layout is used
    /// even on a companion without the texture.
    pub fn show_textured(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        layout: Layout<'_>,
        state: State<'_>,
        texture: Texture<'_>,
    ) -> Option<View> {
        self.install(player, kind, inventory, layout, state, Some(texture))
    }

    fn install(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        layout: Layout<'_>,
        state: State<'_>,
        texture: Option<Texture<'_>>,
    ) -> Option<View> {
        let texture = texture.as_ref().map(Texture::raw);
        let layout = layout.raw();
        let state = state.raw();
        // SAFETY: C-layout descriptors and all borrowed fields live through this call.
        let token = unsafe {
            match (self.1, texture) {
                (Some(api), Some(texture)) => ((&raw const (*api.ptr).show_textured).read())(
                    player.raw,
                    kind.0,
                    inventory,
                    &raw const layout,
                    &raw const state,
                    &raw const texture,
                ),
                _ => ((&raw const (*self.0.ptr).show).read())(
                    player.raw,
                    kind.0,
                    inventory,
                    &raw const layout,
                    &raw const state,
                ),
            }
        };
        Some(View {
            kind,
            inventory,
            token: NonZeroU64::new(token)?,
        })
    }

    /// Replace the status if the view returned by `show_view` is still open.
    pub fn update(self, player: &Player<'_>, view: View, state: State<'_>) -> bool {
        let state = state.raw();
        // SAFETY: the player and state bytes are borrowed for the synchronous call.
        unsafe {
            ((&raw const (*self.0.ptr).update).read())(
                player.raw,
                view.kind.0,
                view.inventory,
                view.token.get(),
                &raw const state,
            )
        }
    }
}

/// Declare wheel support during registration of this module's own managed kind.
/// An older host leaves the capability absent without disabling normal controls.
pub fn register_catalogue_wheel(
    reg: &mut crate::Registry<'_>,
    kind: MenuKind,
) -> Result<bool, crate::RegistrationError> {
    // SAFETY: registration lends its context and V2 has the complete table.
    unsafe {
        let Ok(api) =
            crate::require_interface::<abi::NativeScreenSearchV2>(abi::NATIVE_SCREEN_SEARCH, 2)
        else {
            return Ok(false);
        };
        crate::RegistrationError::from_code((api.register_catalogue_wheel)(reg.reg, kind.0))?;
    }
    Ok(true)
}

/// Enable modified wheel gestures only on this already open, searchable item catalogue.
/// Older hosts/clients remain ordinary search and never generate synthetic clicks.
pub fn enable_catalogue_wheel(player: &Player<'_>, kind: MenuKind, inventory: u64) -> bool {
    // SAFETY: the V2 table extends the search table, and the player is borrowed for this call.
    unsafe {
        crate::require_interface::<abi::NativeScreenSearchV2>(abi::NATIVE_SCREEN_SEARCH, 2)
            .is_ok_and(|api| (api.enable_catalogue_wheel)(player.raw, kind.0, inventory))
    }
}

/// Declare command-click insertion for this module's managed catalogue kind.
/// Older hosts retain their native actions and report the extension as unavailable.
pub fn register_catalogue_insert(
    reg: &mut crate::Registry<'_>,
    kind: MenuKind,
) -> Result<bool, crate::RegistrationError> {
    // SAFETY: the current registrar is borrowed and V3 includes the complete table.
    unsafe {
        let Ok(api) =
            crate::require_interface::<abi::NativeScreenSearchV3>(abi::NATIVE_SCREEN_SEARCH, 3)
        else {
            return Ok(false);
        };
        crate::RegistrationError::from_code((api.register_catalogue_insert)(reg.reg, kind.0))?;
    }
    Ok(true)
}

/// Enroll only these real catalogue sample slots, never player slots or menu controls.
pub fn enable_catalogue_insert(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    samples: u64,
) -> bool {
    // SAFETY: the player is borrowed for this call and interface version matches the layout.
    unsafe {
        crate::require_interface::<abi::NativeScreenSearchV3>(abi::NATIVE_SCREEN_SEARCH, 3)
            .is_ok_and(|api| (api.enable_catalogue_insert)(player.raw, kind.0, inventory, samples))
    }
}

/// Declare empty-cursor crafting previews for this module's managed catalogue kind.
/// Older hosts retain their native actions and report the extension as unavailable.
pub fn register_catalogue_preview(
    reg: &mut crate::Registry<'_>,
    kind: MenuKind,
) -> Result<bool, crate::RegistrationError> {
    // SAFETY: the current registrar is borrowed and V4 includes the complete table.
    unsafe {
        let Ok(api) =
            crate::require_interface::<abi::NativeScreenSearchV4>(abi::NATIVE_SCREEN_SEARCH, 4)
        else {
            return Ok(false);
        };
        crate::RegistrationError::from_code((api.register_catalogue_preview)(reg.reg, kind.0))?;
    }
    Ok(true)
}

/// Update the craftable subset of the current catalogue rows. A zero mask clears it.
pub fn enable_catalogue_preview(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    samples: u64,
) -> bool {
    // SAFETY: the player is borrowed for this call and interface version matches the layout.
    unsafe {
        crate::require_interface::<abi::NativeScreenSearchV4>(abi::NATIVE_SCREEN_SEARCH, 4)
            .is_ok_and(|api| (api.enable_catalogue_preview)(player.raw, kind.0, inventory, samples))
    }
}

pub type SearchSubmit = fn(crate::content::World<'_>, &Player<'_>, u64, &str);

/// Add live search to a managed chest menu without replacing its click handlers.
/// The mod supplies one callback for all such views and receives the open inventory ID.
/// The length limit is in UTF-16 code units, from 1 to 256.
pub fn search_input(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    limit: u16,
    initial: &str,
    submit: SearchSubmit,
) -> bool {
    static SUBMIT: std::sync::OnceLock<SearchSubmit> = std::sync::OnceLock::new();
    unsafe extern "C" fn dispatch(
        world: abi::WorldRef,
        player: abi::PlayerRef,
        inventory: u64,
        input: abi::Str,
    ) {
        crate::guard("native screen search", (), || {
            let (Some(world), Some(player), Some(submit)) = (
                crate::content::World::borrowed(world),
                Player::new(player),
                SUBMIT.get(),
            ) else {
                return;
            };
            // SAFETY: the host lends validated UTF-8 for this synchronous callback.
            submit(world, &player, inventory, unsafe { input.str() });
        });
    }
    // SAFETY: this is the published, complete search table.
    let Ok(api) = (unsafe {
        crate::require_interface::<abi::NativeScreenSearchV1>(abi::NATIVE_SCREEN_SEARCH, 1)
    }) else {
        return false;
    };
    if !std::ptr::fn_addr_eq(*SUBMIT.get_or_init(|| submit), submit) {
        return false;
    }
    // SAFETY: the player and initial value are borrowed, and the trampoline is static.
    unsafe {
        (api.attach)(
            player.raw,
            kind.0,
            inventory,
            limit,
            abi::Str::new(initial.as_bytes()),
            dispatch,
        )
    }
}

/// Search text for the exact currently usable physical view. The host passes
/// an immutable copy of the menu context and the live authenticated viewer.
pub trait PhysicalSearch {
    fn submit(world: crate::content::World<'_>, viewer: &Player<'_>, context: &[u8], phrase: &str);
}

/// Add client-only visibility filtering to declared physical cargo slots.
/// This cannot change server slot identity, values, policies, or click handlers.
pub fn physical_search_input<T: PhysicalSearch>(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    slots: u64,
    limit: u16,
    initial: &str,
) -> bool {
    unsafe extern "C" fn dispatch<T: PhysicalSearch>(
        world: abi::WorldRef,
        player: abi::PlayerRef,
        context: abi::Str,
        phrase: abi::Str,
    ) {
        crate::guard("native physical inventory search", (), || {
            let (Some(world), Some(player)) =
                (crate::content::World::borrowed(world), Player::new(player))
            else {
                return;
            };
            // SAFETY: the host lends the context and checked UTF-8 for this callback.
            let (context, phrase) = unsafe { (context.bytes(), phrase.str()) };
            T::submit(world, &player, context, phrase);
        });
    }
    // SAFETY: the published V5 table checks the current view and copies initial
    // text; the callback code and the player's borrowed reference are valid here.
    unsafe {
        crate::require_interface::<abi::NativeScreenSearchV5>(abi::NATIVE_SCREEN_SEARCH, 5)
            .is_ok_and(|api| {
                (api.attach_physical)(
                    player.raw,
                    kind.0,
                    inventory,
                    slots,
                    limit,
                    abi::Str::new(initial.as_bytes()),
                    dispatch::<T>,
                )
            })
    }
}

/// Enable projected slot styling on this already open, authorized read-only view.
/// A gesture can only use its existing physical GhostClick route; this API
/// supplies no actions or inventory authority.
pub fn projected_slot_style(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    samples: u64,
    native_gestures: u64,
) -> bool {
    // SAFETY: the published V1 table checks both masks against the current
    // view and borrows the player handle only while writing the style packet.
    unsafe {
        crate::require_interface::<abi::NativeScreenSlotStyleV1>(abi::NATIVE_SCREEN_SLOT_STYLE, 1)
            .is_ok_and(|api| (api.attach)(player.raw, kind.0, inventory, samples, native_gestures))
    }
}

/// Opt in only the sample cells that accept an idempotent selection sweep.
/// Callers retain the existing physical ghost-click callback and its complete
/// menu, cursor and backing-store validation. Color or navigation controls
/// remain ordinary gestures, never part of a sweep.
pub fn projected_slot_sweep(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    samples: u64,
    native_gestures: u64,
    sweep: u64,
) -> bool {
    if sweep == 0 || sweep & !native_gestures != 0 || native_gestures & !samples != 0 {
        return false;
    }
    // SAFETY: version 2 retains the complete v1 layout. The host checks the
    // live read-only catalogue cells before attaching the negotiated input.
    unsafe {
        crate::require_interface::<abi::NativeScreenSlotStyleV2>(abi::NATIVE_SCREEN_SLOT_STYLE, 2)
            .is_ok_and(|api| {
                (api.attach_sweep)(player.raw, kind.0, inventory, samples, native_gestures, sweep)
            })
    }
}

pub type TextSubmit = fn(crate::content::World<'_>, &[u8], &str);

/// A complete, server-computed tree for the current view; only vanilla item
/// rendering and local navigation are exposed to the companion.
pub struct TreeNode {
    /// Zero for the root, otherwise the one-based index of the parent.
    pub parent: u16,
    pub stack: Vec<u8>,
    pub needed: u64,
    pub available: u64,
    pub to_craft: u64,
    pub missing: u64,
}

pub fn tree_available(player: &Player<'_>) -> bool {
    // SAFETY: this is the published v3 read-only presentation extension.
    unsafe {
        crate::require_interface::<abi::NativeScreenV3>(abi::NATIVE_SCREEN, 3)
            .is_ok_and(|api| (api.tree_available)(player.raw))
    }
}

pub fn tree(player: &Player<'_>, view: View, nodes: &[TreeNode]) -> bool {
    if nodes.len() > abi::MAX_SCREEN_TREE_NODES {
        return false;
    }
    let raw: Vec<_> = nodes
        .iter()
        .map(|node| abi::ScreenTreeNode {
            parent: node.parent,
            stack: abi::Str::new(&node.stack),
            needed: node.needed,
            available: node.available,
            to_craft: node.to_craft,
            missing: node.missing,
        })
        .collect();
    // SAFETY: both the descriptors and their borrowed stack bytes remain live
    // until this synchronous, read-only attachment returns.
    unsafe {
        crate::require_interface::<abi::NativeScreenV3>(abi::NATIVE_SCREEN, 3).is_ok_and(|api| {
            (api.tree)(
                player.raw,
                view.kind.0,
                view.inventory,
                view.token.get(),
                raw.as_ptr(),
                raw.len(),
            )
        })
    }
}

/// Optional live cost preview for a negotiated client. Other clients retain explicit text submission.
pub fn live_preview_available(player: &Player<'_>) -> bool {
    // SAFETY: the published v2 table reports the companion capability for this borrowed player.
    unsafe {
        crate::require_interface::<abi::NativeScreenTextV2>(abi::NATIVE_SCREEN_TEXT, 2)
            .is_ok_and(|api| (api.preview_available)(player.raw))
    }
}

/// A type-level handler; dispatch never assumes native function addresses uniquely identify callbacks.
pub trait PreviewText {
    fn quote(world: crate::content::World<'_>, context: &[u8], text: &str) -> bool;
}

/// The input only updates a draft. The separate confirmation remains an ordinary registered control.
pub fn live_preview_input<T: PreviewText>(
    player: &Player<'_>,
    view: View,
    initial: &str,
    confirm_slot: u8,
) -> bool {
    unsafe extern "C" fn dispatch<T: PreviewText>(
        world: abi::WorldRef,
        context: abi::Str,
        input: abi::Str,
    ) -> bool {
        crate::guard("native live draft", false, || {
            let Some(world) = crate::content::World::borrowed(world) else {
                return false;
            };
            // SAFETY: both strings are borrowed synchronously from the current view.
            unsafe { T::quote(world, context.bytes(), input.str()) }
        })
    }
    // SAFETY: all arguments are borrowed for this call; the callback is static.
    unsafe {
        crate::require_interface::<abi::NativeScreenTextV2>(abi::NATIVE_SCREEN_TEXT, 2).is_ok_and(
            |api| {
                (api.attach_preview)(
                    player.raw,
                    view.kind.0,
                    view.inventory,
                    view.token.get(),
                    abi::Str::new(initial.as_bytes()),
                    confirm_slot,
                    dispatch::<T>,
                )
            },
        )
    }
}

/// Attach a text field to a current presentation. The submit callback receives
/// its exact opening context and the validated text for that view.
pub fn text_input(player: &Player<'_>, view: View, initial: &str, submit: TextSubmit) -> bool {
    static SUBMIT: std::sync::OnceLock<TextSubmit> = std::sync::OnceLock::new();
    unsafe extern "C" fn dispatch(world: abi::WorldRef, context: abi::Str, input: abi::Str) {
        crate::guard("native screen text", (), || {
            let (Some(world), Some(submit)) =
                (crate::content::World::borrowed(world), SUBMIT.get())
            else {
                return;
            };
            // SAFETY: the host lends both strings for this synchronous callback.
            let (context, input) = unsafe { (context.bytes(), input.str()) };
            submit(world, context, input);
        });
    }
    // SAFETY: this is the published, complete text-input table.
    let Ok(api) = (unsafe {
        crate::require_interface::<abi::NativeScreenTextV1>(abi::NATIVE_SCREEN_TEXT, 1)
    }) else {
        return false;
    };
    if !std::ptr::fn_addr_eq(*SUBMIT.get_or_init(|| submit), submit) {
        return false;
    }
    // SAFETY: the player and initial value are borrowed, and the trampoline is static.
    unsafe {
        (api.attach)(
            player.raw,
            view.kind.0,
            view.inventory,
            view.token.get(),
            abi::Str::new(initial.as_bytes()),
            dispatch,
        )
    }
}
