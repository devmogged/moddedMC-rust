//! Recipe-only port of Create: Copper and Zinc 2.0.0 (NeoForge 1.21.1).

use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry};

struct CopperAndZinc;

impl Mod for CopperAndZinc {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        Ok(())
    }

    fn register(&self, _registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        Ok(())
    }
}

moddedmc_api::export_mod!(CopperAndZinc);
