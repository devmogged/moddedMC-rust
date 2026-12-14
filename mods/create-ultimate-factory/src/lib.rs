//! Recipe-only port of Create: Ultimate Factory 2.2.4.

use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry};

mod release_conditions;

struct UltimateFactory;

impl Mod for UltimateFactory {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        release_conditions::start()
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        release_conditions::register(registry)
    }
}

moddedmc_api::export_mod!(UltimateFactory);
