//! Owner-dispatched Create ScrollValueBehaviour settings for add-on blocks.

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    interaction::UseBlock, services,
};

pub const NAME: &str = "create:value_settings";
pub const VERSION: u32 = 1;
pub const VERSION_2: u32 = 2;

/// The value box is active with a wrench only.
pub const REQUIRE_WRENCH: u32 = 1;

/// Read the setting for a sided value-box interaction.
pub const EDIT: u32 = 0;
/// Read the setting for ClipboardCloneable (not restricted to the value-box hit).
pub const COPY: u32 = 1;

#[repr(C)]
pub struct Context {
    pub size: usize,
    /// Borrowed world handle, valid only during this synchronous call.
    pub world: abi::WorldRef,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub purpose: u32,
    /// Vanilla face order: down, up, north, south, west, east.
    pub face: u8,
    /// Block-local hit coordinates.
    pub hit: [f32; 3],
}

/// The released ValueSettings row and value, with the selectable range.
/// Two rows denote negative (0) and positive (1) rotation direction.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub row: i32,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub rows: i32,
}

/// Return false for an inactive behavior, unsupported face/hit, or stale entity.
/// Only EDIT requires the value-box hit test; COPY is the clipboard read.
pub type Read = unsafe extern "C" fn(*const Context, *mut Reading) -> bool;
/// Validate the live state/incarnation and expected reading, then commit the
/// requested row/value through the owning mod's guarded setting update.
/// The owner applies its released clamping, callbacks and state changes.
pub type Write = unsafe extern "C" fn(*const Context, *const Reading, i32, i32) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, Read, Write) -> i32,
}

/// Version 2 keeps the v1 callback layouts and adds owner-selected input policy.
pub type OpenEmpty =
    unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, Pos, u8, *const [f32; 3]) -> bool;

#[repr(C)]
pub struct TableV2 {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, u32, Read, Write) -> i32,
    pub open_empty: OpenEmpty,
}

#[derive(Clone, Copy)]
pub struct ValueSettingsV2(&'static TableV2);

pub fn require_v2() -> Result<ValueSettingsV2, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION_2 identify the immutable C table below.
    unsafe { services::require(NAME, VERSION_2) }.map(ValueSettingsV2)
}

impl ValueSettingsV2 {
    #[allow(
        clippy::too_many_arguments,
        reason = "Mirrors the stable C registration contract"
    )]
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        clipboard_key: &str,
        label: &str,
        flags: u32,
        read: Read,
        write: Write,
    ) -> Result<(), RegistrationError> {
        // SAFETY: strings and registration are live for the call; callbacks are static.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                registration.reg,
                abi::Str::from(block_id),
                abi::Str::from(clipboard_key),
                abi::Str::from(label),
                flags,
                read,
                write,
            )
        })
    }

    /// Call from the owning block's useWithoutItem callback. Only main-hand,
    /// non-sneaking, empty-hand interactions are forwarded.
    pub fn open_empty(self, context: &UseBlock<'_>) -> bool {
        if !context.main_hand || context.with_item || context.sneaking || context.stack.count() != 0
        {
            return false;
        }
        let Some(player) = context.player else {
            return false;
        };
        // SAFETY: the handles and coordinates are borrowed for this call only.
        unsafe {
            (self.0.open_empty)(
                context.world.raw(),
                player.raw(),
                context.position,
                context.face,
                &raw const context.hit,
            )
        }
    }
}

/// Borrow the handles received by a version-2 open callback.
/// # Safety
/// Both handles must be live for this synchronous service call only.
pub unsafe fn with_open_context<R>(
    world: abi::WorldRef,
    player: abi::EntityRef,
    call: impl for<'a> FnOnce(World<'a>, Entity<'a>) -> R,
) -> Option<R> {
    Some(call(World::borrowed(world)?, Entity::borrowed(player)?))
}

#[derive(Clone, Copy)]
pub struct ValueSettings(&'static Table);

pub fn require() -> Result<ValueSettings, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table below.
    unsafe { services::require(NAME, VERSION) }.map(ValueSettings)
}

impl ValueSettings {
    /// Register one ScrollValueBehaviour per block ID during Mod::register.
    /// `clipboard_key` is the released key, normally Settings or Speed.
    /// Callbacks must not retain either context or output pointers or unwind.
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        clipboard_key: &str,
        label: &str,
        read: Read,
        write: Write,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the strings and registration are live for the call, callbacks are static.
        let result = unsafe {
            (self.0.register)(
                registration.reg,
                abi::Str::from(block_id),
                abi::Str::from(clipboard_key),
                abi::Str::from(label),
                read,
                write,
            )
        };
        RegistrationError::from_code(result)
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn value_settings_v1_layout() {
        assert_eq!(size_of::<Context>(), 64);
        assert_eq!(offset_of!(Context, world), 8);
        assert_eq!(offset_of!(Context, position), 16);
        assert_eq!(offset_of!(Context, incarnation), 32);
        assert_eq!(offset_of!(Context, hit), 48);
        assert_eq!(size_of::<Reading>(), 24);
        assert_eq!(size_of::<Table>(), 16);
        assert_eq!(size_of::<TableV2>(), 24);
        assert_eq!(offset_of!(TableV2, register), 8);
        assert_eq!(offset_of!(TableV2, open_empty), 16);
    }
}
