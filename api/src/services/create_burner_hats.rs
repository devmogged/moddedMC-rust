//! Display models for living Blaze Burners beneath add-on blocks.

use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:burner_hats";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct BurnerHats(&'static Table);

pub fn require() -> Result<BurnerHats, InterfaceUnavailable> {
    // SAFETY: Create publishes the immutable process-lifetime table.
    unsafe { services::require(NAME, VERSION) }.map(BurnerHats)
}

impl BurnerHats {
    /// Declare a block that dresses the burner below it. When supplied,
    /// the block also dresses a burner two blocks below through a tagged conductor.
    pub fn declare(self, block: &str, conductor: Option<&str>, regular: &str, small: &str) -> bool {
        // SAFETY: Create copies every name before returning.
        unsafe {
            (self.0.declare)(
                abi::Str::from(block),
                abi::Str::from(conductor.unwrap_or_default()),
                abi::Str::from(regular),
                abi::Str::from(small),
            )
        }
    }
}
