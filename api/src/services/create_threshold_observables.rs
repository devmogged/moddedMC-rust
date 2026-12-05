//! Released Create ThresholdSwitchObservable contract for native add-ons.
use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, services};

pub const NAME: &str = "create:threshold_observables";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Context {
    pub size: usize,
    /// Borrowed only for this synchronous callback.
    pub world: abi::WorldRef,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub min: i32,
    pub current: i32,
    pub max: i32,
}

/// Read the owner's live scalar range. Return false if unavailable or stale.
pub type Read = unsafe extern "C" fn(*const Context, *mut Reading) -> bool;
/// Emit a single plain UTF-8 formatted value at sink key zero.
pub type Format = unsafe extern "C" fn(*const Context, i32, abi::Sink) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, Read, Format) -> i32,
}

#[derive(Clone, Copy)]
pub struct Observables(&'static Table);

pub fn require() -> Result<Observables, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Observables)
}

impl Observables {
    /// Register one observable per owned block during mod registration.
    /// Callbacks must revalidate the live context and must not retain pointers or unwind.
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        read: Read,
        format: Format,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and block id are borrowed; callbacks are static.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registration.reg, abi::Str::from(block_id), read, format)
        })
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn threshold_observable_v1_layout() {
        assert_eq!(size_of::<Context>(), 40);
        assert_eq!(offset_of!(Context, world), 8);
        assert_eq!(offset_of!(Context, position), 16);
        assert_eq!(offset_of!(Context, state), 28);
        assert_eq!(offset_of!(Context, incarnation), 32);
        assert_eq!(size_of::<Reading>(), 12);
        assert_eq!(size_of::<Table>(), 16);
    }
}
