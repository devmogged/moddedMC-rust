//! Declarative single-tank endpoints in Create's fluid pipe network.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:fluid_tanks";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u32, u8, abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct Tanks(&'static Table);

pub fn require() -> Result<Tanks, InterfaceUnavailable> {
    // SAFETY: the name/version identify this process-lifetime C table.
    unsafe { services::require(NAME, VERSION) }.map(Tanks)
}

impl Tanks {
    /// Declare an exact state during registration. The loaded block entity
    /// stores one fluid in a root compound `field` with the Create tank
    /// format `{Fluid:{id:string,amount:int,components:compound?}}`.
    /// A missing field or empty compound represents an empty tank. The
    /// capacity is in mB; face bits are down/up/north/south/west/east.
    /// All declared faces allow both insertion and extraction. The provider
    /// changes only that tank field using a guarded entity transaction.
    pub fn declare_state(self, selector: &str, capacity: u32, faces: u8, field: &str) -> bool {
        // SAFETY: the strings are borrowed for this synchronous call.
        unsafe {
            (self.0.declare_state)(
                abi::Str::from(selector),
                capacity,
                faces,
                abi::Str::from(field),
            )
        }
    }
}
