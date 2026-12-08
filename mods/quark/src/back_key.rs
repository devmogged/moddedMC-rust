use moddedmc_api::{RegistrationError, Registry, content::World, entities::Entity, player_actions};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "quark:back",
            "quark.keybind.back",
            "key.mouse.5",
            player_actions::ACTION_PRESSED,
            ignore,
        )
}

/// The one action callback for this mod. `player_actions` accepts a single callback per mod, and
/// two empty closures only share an address when the linker folds them (MSVC does, Linux doesn't).
pub(crate) fn ignore(_: World<'_>, _: Entity<'_>, _: &str, _: u8) {}
