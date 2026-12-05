//! Generic Create Display Link source providers for add-on blocks.
//!
//! Providers register one or more labelled modes for a block. Create calls the
//! provider synchronously while updating a linked display and copies each
//! emitted UTF-8 line before returning to the server.

use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, services};

pub const NAME: &str = "create:display_sources";
pub const VERSION: u32 = 1;

/// Allow the Display Link's companion label editor for this source.
pub const ALLOW_LABEL: u32 = 1;
/// The provider emits a list of lines, clearing unused target rows each refresh.
pub const MULTI_LINE: u32 = 2;
/// Use the released numeric flap cycle for a single-line mode (e.g. percentage).
pub const NUMERIC_LAYOUT: u32 = 4;
/// Use wide pixel flaps for a single-line progress bar mode.
pub const PROGRESS_LAYOUT: u32 = 8;

#[repr(C)]
pub struct Context {
    /// Size of this context, for append-only extensions.
    pub size: usize,
    /// Borrowed for this synchronous provider call only.
    pub world: abi::WorldRef,
    pub source: Pos,
    pub display_link: Pos,
    pub target: Pos,
    /// Maximum visible character columns in the target.
    pub target_width: u32,
    /// Number of rows available from `target_line` onward.
    pub max_lines: u32,
    pub target_line: u32,
    /// Provider-defined mode selected in the Display Link menu.
    pub mode: i32,
    /// UTF-8 JSON representation of the Display Link's `Source` compound, borrowed for this call.
    pub source_config: abi::Str,
}

/// Emit zero-based UTF-8 text lines through the sink. The Create host copies
/// every line during the callback; providers must not retain the sink or context.
pub type Read = unsafe extern "C" fn(*const Context, abi::Sink) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Register one mode for a source block during the provider mod's register callback.
    /// `source_id` is saved in Display Link NBT; `mode` distinguishes choices sharing that id.
    pub register:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, i32, abi::Str, u32, Read) -> i32,
}

#[derive(Clone, Copy)]
pub struct DisplaySources(&'static Table);

/// Require Create's generic Display Link source registration service.
pub fn require() -> Result<DisplaySources, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table below.
    unsafe { services::require(NAME, VERSION) }.map(DisplaySources)
}

impl DisplaySources {
    /// Register a source mode for one of the provider mod's blocks.
    ///
    /// The block and source ids must use the provider's namespace. `mode` is a
    /// stable provider-defined integer, and `label` is shown in the source menu.
    #[allow(
        clippy::too_many_arguments,
        reason = "Mirrors the stable C registration contract"
    )]
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        source_id: &str,
        mode: i32,
        label: &str,
        flags: u32,
        read: Read,
    ) -> Result<(), RegistrationError> {
        // SAFETY: all strings are borrowed for the registration call and the callback is static.
        let result = unsafe {
            (self.0.register)(
                registration.reg,
                abi::Str::from(block_id),
                abi::Str::from(source_id),
                mode,
                abi::Str::from(label),
                flags,
                read,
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
    fn external_display_source_context_and_table_have_stable_layout() {
        assert_eq!(size_of::<Context>(), 88);
        assert_eq!(offset_of!(Context, world), 8);
        assert_eq!(offset_of!(Context, source), 16);
        assert_eq!(offset_of!(Context, display_link), 28);
        assert_eq!(offset_of!(Context, target), 40);
        assert_eq!(offset_of!(Context, target_width), 52);
        assert_eq!(offset_of!(Context, mode), 64);
        assert_eq!(offset_of!(Context, source_config), 72);
        assert_eq!(size_of::<Table>(), 16);
        assert_eq!(offset_of!(Table, register), 8);
    }
}
