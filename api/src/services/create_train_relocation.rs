//! Startup policy for Create's train relocation tool.
use crate::{InterfaceUnavailable, services};

pub const NAME: &str = "create:train_relocation";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub configure_railways: extern "C" fn(bool) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(Table, size) == 0);
    assert!(std::mem::offset_of!(Table, configure_railways) == size_of::<usize>());
    assert!(size_of::<Table>() == 2 * size_of::<usize>());
};

#[derive(Clone, Copy)]
pub struct TrainRelocation(&'static Table);

pub fn require() -> Result<TrainRelocation, InterfaceUnavailable> {
    // SAFETY: Create publishes the complete immutable table for this version.
    unsafe { services::require(NAME, VERSION) }.map(TrainRelocation)
}

impl TrainRelocation {
    /// Enable Steam 'n' Rails parking and set its Creative range option once.
    pub fn configure_railways(self, unlimited_creative: bool) -> bool {
        (self.0.configure_railways)(unlimited_creative)
    }
}
