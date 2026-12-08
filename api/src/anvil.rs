//! Repair material overrides and wear exemptions for the vanilla anvil.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

pub struct AnvilRules(&'static abi::AnvilRulesV1);

pub fn require() -> Result<AnvilRules, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::ANVIL_RULES, 1) }.map(AnvilRules)
}

impl AnvilRules {
    /// Add a replacement repair ingredient. The first recognized ingredient replaces vanilla's
    /// material choices. None disables material repairs and takes precedence over ingredients.
    pub fn repair_material(
        &self,
        reg: &mut Registry<'_>,
        item: &str,
        material: Option<&str>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and IDs are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.repair_material)(reg.reg, s(item), s(material.unwrap_or_default()))
        })
    }

    /// Suppress anvil block wear when the right input belongs to this item tag.
    /// None applies to empty right inputs.
    pub fn prevent_wear(
        &self,
        reg: &mut Registry<'_>,
        right_item_tag: Option<&str>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.prevent_wear)(reg.reg, s(right_item_tag.unwrap_or_default()))
        })
    }
}
