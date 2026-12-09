//! Probe the actual selected recipe identity without choosing or crafting.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, recipe_selection,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        recipe_selection::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        registry.add_command("abi_selected_recipe", "Read the current recipe identity", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let Some(player) = command.player else {
            return 0;
        };
        let selected = recipe_selection::require()
            .ok()
            .and_then(|query| query.selected_recipe(&player));
        command.reply(&format!(
            "abi selected recipe: {}",
            selected.as_deref().unwrap_or("none")
        ));
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_recipe_selection");
