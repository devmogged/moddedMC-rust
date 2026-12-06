//! Presentation and control input for an open managed inventory.
use std::num::NonZeroU64;

use crate::{InterfacePrefix, InterfaceUnavailable, Player, abi, inventory_menu::MenuKind};

#[derive(Clone, Copy)]
pub struct Screens(InterfacePrefix<abi::NativeScreenV1>);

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
    .map(Screens)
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
        let layout = abi::NativeScreenLayout {
            width: layout.width,
            height: layout.height,
            inventory: layout.inventory,
            slots: layout.slots.as_ptr().cast(),
            count: layout.slots.len(),
        };
        let state = state.raw();
        // SAFETY: C-layout descriptors and all borrowed fields live through this call.
        let token = unsafe {
            ((&raw const (*self.0.ptr).show).read())(
                player.raw,
                kind.0,
                inventory,
                &raw const layout,
                &raw const state,
            )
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

pub type TextSubmit = fn(crate::content::World<'_>, &[u8], &str);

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
