//! Rules for native blocks whose behavior depends on the blocks around them.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct NativeBlockRules(&'static abi::NativeBlockRulesV1);

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum SupportCheck {
    ConcreteHardening = 0,
    FloorCoralMoisture = 1,
    FloorCoralSurvival = 2,
}

pub fn require() -> Result<NativeBlockRules, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::NATIVE_BLOCK_RULES, 1) }.map(NativeBlockRules)
}

/// Require support for floor coral fan survival rules.
pub fn require_survival() -> Result<NativeBlockRules, InterfaceUnavailable> {
    // SAFETY: version two preserves the published table layout.
    unsafe { require_interface(abi::NATIVE_BLOCK_RULES, 2) }.map(NativeBlockRules)
}

impl NativeBlockRules {
    /// Override the environmental result when this exact block supports the subject.
    pub fn support(
        self,
        registry: &mut Registry<'_>,
        check: SupportCheck,
        supporting_block: &str,
        result: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and ID are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.support)(registry.reg, check as u8, s(supporting_block), result)
        })
    }

    /// Set the native sponge's maximum search distance and absorbed cell count.
    pub fn sponge_limits(
        self,
        registry: &mut Registry<'_>,
        distance: u8,
        blocks: u16,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar is borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.sponge_limits)(registry.reg, distance, blocks)
        })
    }
}
