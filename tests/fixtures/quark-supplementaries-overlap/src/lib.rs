//! Synthetic presence-only fixture for Quark's Supplementaries overlap rule.
//! This is not a Supplementaries implementation and must never ship in a modpack.
use moddedmc_api::{Mod, RegistrationError, Registry};

struct Fixture;

impl Mod for Fixture {
    fn register(&self, _registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "supplementaries");
