//! Owner-dispatched Create ScrollValueBehaviour settings for add-on blocks.

use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, services};

pub const NAME: &str = "create:value_settings";
pub const VERSION: u32 = 1;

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
    }
}
