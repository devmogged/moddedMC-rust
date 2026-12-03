//! Recipe-only port of Create: Ultimate Factory 2.2.4.

use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry};

struct UltimateFactory;

impl Mod for UltimateFactory {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        Ok(())
    }

    fn register(&self, _registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        Ok(())
    }
}

moddedmc_api::export_mod!(UltimateFactory);
