//! Synthetic presence-only fixture for the Quark bookshelf overlap gate.
//! This is not a Woodworks implementation; never ship it in a modpack.
use moddedmc_api::{Mod, RegistrationError, Registry};

struct Fixture;

impl Mod for Fixture {
    fn register(&self, _registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "woodworks");
