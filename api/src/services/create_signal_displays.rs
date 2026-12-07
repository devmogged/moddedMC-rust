//! Create train signal sources and add-on signal display receivers.
use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, services};

pub const NAME: &str = "create:signal_displays";
pub const VERSION: u32 = 1;

/// A signal display refresh. The receiver must not call back into Create while
/// its display link is updating; it may copy this observation for its own tick.
#[repr(C)]
pub struct Context {
    pub size: usize,
    pub world: abi::WorldRef,
    pub source: Pos,
    pub target: Pos,
    pub tick: u64,
    pub lifetime: u32,
    /// Numeric `create_tracks::SignalAspect`; unknown values mean invalid.
    pub aspect: u8,
    /// True when the source is a live train signal rather than a text relay.
    pub direct: bool,
    pub distant: bool,
}

pub type Receive = unsafe extern "C" fn(*const Context) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, Receive) -> i32,
}

#[derive(Clone, Copy)]
pub struct SignalDisplays(&'static Table);

pub fn require() -> Result<SignalDisplays, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(SignalDisplays)
}

impl SignalDisplays {
    /// Register an owned signal display block and its namespaced source mode
    /// for Create's train signals. Two target lines select normal/distant.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        target: &str,
        source_id: &str,
        label: &str,
        receive: Receive,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the strings are borrowed during registration; receive is static.
        let code = unsafe {
            (self.0.register)(
                registry.reg,
                target.into(),
                source_id.into(),
                label.into(),
                receive,
            )
        };
        RegistrationError::from_code(code)
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout() {
        assert_eq!(size_of::<Context>(), 56);
        assert_eq!(offset_of!(Context, world), 8);
        assert_eq!(offset_of!(Context, source), 16);
        assert_eq!(offset_of!(Context, target), 28);
        assert_eq!(offset_of!(Context, tick), 40);
        assert_eq!(offset_of!(Context, aspect), 52);
        assert_eq!(size_of::<Table>(), 16);
    }
}
