//! Native brewing stand recipes and effects for named potion contents.
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

pub struct Brewing(&'static abi::BrewingV1);

pub fn require() -> Result<Brewing, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::BREWING, 1) }.map(Brewing)
}

impl Brewing {
    /// Register a recipe matched by the whole input stack's item and components, ignoring count.
    /// The ingredient matches by item ID. Input and output are saved one-item stack compounds.
    pub fn add_recipe(
        &self,
        reg: &mut Registry<'_>,
        input: &[u8],
        ingredient: &str,
        output: &[u8],
    ) -> Result<(), RegistrationError> {
        // SAFETY: all buffers are borrowed during registration.
        RegistrationError::from_code(unsafe {
            (self.0.add_recipe)(
                reg.reg,
                abi::Str::new(input),
                s(ingredient),
                abi::Str::new(output),
            )
        })
    }

    /// Bind a native effect to a mod-owned PotionContents custom name.
    pub fn add_named_effect(
        &self,
        reg: &mut Registry<'_>,
        name: &str,
        effect: &str,
        duration: i32,
        amplifier: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: both identifiers are borrowed during registration.
        RegistrationError::from_code(unsafe {
            (self.0.add_named_effect)(reg.reg, s(name), s(effect), duration, amplifier)
        })
    }
}
