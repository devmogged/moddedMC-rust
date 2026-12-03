//! Heat sources shared by Create basins, boilers and add-ons.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:heat";
pub const VERSION: u32 = 1;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heat {
    /// No basin heat requirement or a cold block.
    None = 0,
    /// A weak burner heat level.
    Smouldering = 1,
    /// A fading burner or heat source.
    Fading = 2,
    /// A normal active burner.
    Kindled = 3,
    /// A superheated burner.
    Seething = 4,
    /// A basin cooling source (also satisfied by frozen sources).
    Cooled = 5,
    /// A basin freezing source.
    Frozen = 6,
}

impl Heat {
    pub const fn from_raw(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Smouldering),
            2 => Some(Self::Fading),
            3 => Some(Self::Kindled),
            4 => Some(Self::Seething),
            5 => Some(Self::Cooled),
            6 => Some(Self::Frozen),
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

/// Append-only extension to the original v1 table. Boiler heat is independent
/// of basin heat: -1 is cold, 0 is passive, and positive values are active.
#[repr(C)]
pub struct BoilerTable {
    pub base: Table,
    pub declare_boiler_state: unsafe extern "C" fn(abi::Str, i32) -> bool,
    pub boiler_heat_for_state: unsafe extern "C" fn(u32) -> i32,
}

#[derive(Clone, Copy)]
pub struct BoilerHeatSources(&'static BoilerTable);

pub fn require_boiler_heat() -> Result<BoilerHeatSources, InterfaceUnavailable> {
    // SAFETY: the extended table has the original v1 prefix; require checks
    // the advertised size before forming a reference to the extension.
    unsafe { services::require(NAME, VERSION) }.map(BoilerHeatSources)
}

impl BoilerHeatSources {
    /// Override the default native burner mapping for an exact state.
    /// Call during registration; use -1 for cold, 0 for passive, or 1..=18.
    pub fn declare_state(self, selector: &str, heat: i32) -> bool {
        // SAFETY: the selector is borrowed for the synchronous call.
        unsafe { (self.0.declare_boiler_state)(abi::Str::from(selector), heat) }
    }

    /// Query numeric boiler heat for native and add-on heaters. None means
    /// the state is not a recognized boiler heat source.
    pub fn heat_for_state(self, state: u32) -> Option<i32> {
        // SAFETY: the immutable table is live for the process.
        let heat = unsafe { (self.0.boiler_heat_for_state)(state) };
        (-1..=18).contains(&heat).then_some(heat)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boiler_extension_preserves_v1_prefix() {
        assert_eq!(std::mem::offset_of!(BoilerTable, base), 0);
        assert_eq!(
            std::mem::offset_of!(BoilerTable, declare_boiler_state),
            std::mem::size_of::<Table>()
        );
    }
}
