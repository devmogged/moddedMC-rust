//! Heat sources shared by Create basins, boilers and add-ons.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:heat";
pub const VERSION: u32 = 1;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heat {
    None = 0,
    Smouldering = 1,
    Fading = 2,
    Kindled = 3,
    Seething = 4,
}

impl Heat {
    pub const fn from_raw(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Smouldering),
            2 => Some(Self::Fading),
            3 => Some(Self::Kindled),
            4 => Some(Self::Seething),
            _ => None,
        }
    }
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u8) -> bool,
    pub heat_for_state: unsafe extern "C" fn(u32) -> u8,
}

#[derive(Clone, Copy)]
pub struct HeatSources(&'static Table);

pub fn require() -> Result<HeatSources, InterfaceUnavailable> {
    // SAFETY: the name and version identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(HeatSources)
}

impl HeatSources {
    /// Declare each exact heater block state during registration, before world startup.
    /// Conflicting declarations are rejected. The add-on owns the state transitions.
    pub fn declare_state(self, selector: &str, heat: Heat) -> bool {
        // SAFETY: the selector is borrowed for this synchronous call.
        unsafe { (self.0.declare_state)(abi::Str::from(selector), heat as u8) }
    }

    /// Read the heat of a registered runtime state after world startup. `None`
    /// means the block is not a recognized heater; `Some(Heat::None)` is a cold heater.
    pub fn heat_for_state(self, state: u32) -> Option<Heat> {
        // SAFETY: the table is live for the process and the argument is a value.
        Heat::from_raw(unsafe { (self.0.heat_for_state)(state) })
    }
}
