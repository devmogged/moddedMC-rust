//! Declarative state replacements for newly generated structures.
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct Replacements(&'static abi::WorldgenStructureReplacementsV1);

pub fn require() -> Result<Replacements, InterfaceUnavailable> {
    // SAFETY: this is the published structure replacements v1 interface.
    unsafe { require_interface(abi::WORLDGEN_STRUCTURE_REPLACEMENTS, 1) }.map(Replacements)
}

impl Replacements {
    /// Register a structure, source block, optional property filter and target
    /// block. Call require in Mod::start, then register before worlds open.
    /// Empty source_properties matches every state. Matching property values
    /// are transferred from each source state to the target default state.
    /// No live or previously generated block is changed by this registration.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        structure: &str,
        source: &str,
        source_properties: &str,
        target: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration handle and strings are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                reg.reg,
                s(structure),
                s(source),
                s(source_properties),
                s(target),
            )
        })
    }
}
