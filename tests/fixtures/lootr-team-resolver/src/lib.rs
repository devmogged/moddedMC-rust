//! Exercise the public team resolver ABI from a separately loaded native DLL.
use moddedmc_api::{Mod, RegistrationError, Registry, entities::Entity, services::lootr_team};

struct TeamFixture;

fn shared_owner(player: Entity<'_>) -> Option<[u8; 16]> {
    player.as_player().map(|_| [0x42; 16])
}

impl Mod for TeamFixture {
    fn register(&self, _: &mut Registry<'_>) -> Result<(), RegistrationError> {
        if !lootr_team::register("lootr_team_fixture:shared", 100, shared_owner) {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("lootr team fixture registered shared resolver");
        Ok(())
    }
}

moddedmc_api::export_mod!(TeamFixture, id = "lootr_team_fixture");
