//! Add-on train schedule wait conditions. Create owns the train and timetable.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:schedule_conditions";
pub const VERSION: u32 = 1;
pub const INVALID: u8 = 0;
pub const WAITING: u8 = 1;
pub const READY: u8 = 2;
pub const MAX_SETTINGS_BYTES: usize = 1024;
pub const MAX_CONTEXT_BYTES: usize = 1024;
pub const MAX_STATUS_BYTES: usize = 256;

#[repr(C)]
pub struct Context {
    pub size: usize,
    /// Provider-defined UTF-8 configuration and persistent wait context.
    pub settings: abi::Str,
    pub saved: abi::Str,
    /// One authoritative stored-FE observation per available carriage.
    /// No duplicate controller/member or visual entity identities.
    pub energy: *const i64,
    pub carriage_count: usize,
}

pub type Validate = unsafe extern "C" fn(abi::Str) -> bool;
/// Return INVALID, WAITING or READY. Emit replacement context (key 0) and
/// human-readable waiting status (key 1). Both are UTF-8, copied immediately.
/// Omitted keys retain their previous values. INVALID discards all outputs.
/// Callbacks must not mutate or reenter Create, retain pointers, or unwind.
pub type Evaluate = unsafe extern "C" fn(*const Context, abi::Sink) -> u8;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Str, Validate, Evaluate) -> bool,
}

#[derive(Clone, Copy)]
pub struct Conditions(&'static Table);

pub fn require() -> Result<Conditions, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Conditions)
}

impl Conditions {
    /// Register a unique namespaced condition, display label, item icon ID
    /// and valid default settings during mod registration.
    pub fn register(
        self,
        id: &str,
        label: &str,
        icon: &str,
        defaults: &str,
        validate: Validate,
        evaluate: Evaluate,
    ) -> bool {
        // SAFETY: strings live throughout this call; callbacks are static.
        unsafe {
            (self.0.register)(
                id.into(),
                label.into(),
                icon.into(),
                defaults.into(),
                validate,
                evaluate,
            )
        }
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout() {
        assert_eq!(size_of::<Context>(), 56);
        assert_eq!(offset_of!(Context, settings), 8);
        assert_eq!(offset_of!(Context, saved), 24);
        assert_eq!(offset_of!(Context, energy), 40);
        assert_eq!(offset_of!(Context, carriage_count), 48);
        assert_eq!(size_of::<Table>(), 16);
    }
}
