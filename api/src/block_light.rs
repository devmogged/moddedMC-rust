//! Native per-state light emission.
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct BlockLight(&'static abi::BlockLightV1);

pub fn require() -> Result<BlockLight, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::BLOCK_LIGHT, 1) }.map(BlockLight)
}

impl BlockLight {
    pub fn set_emission(
        self,
        registry: &mut Registry<'_>,
        selector: &str,
        level: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registry and selector are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set_emission)(registry.reg, s(selector), level)
        })
    }
}
