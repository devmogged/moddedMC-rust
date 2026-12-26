//! Isolated acceptance command: publishes a real cosmetic bolt, never a victim result.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content, effects,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        commands::require()?;
        effects::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "decorativeboltprobe",
                "Spawn one visual-only bolt at the fixed test location",
                4,
                &[Node {
                    parent: None,
                    name: "spawn",
                    argument: Argument::Literal,
                    tag: Some(1),
                }],
            )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != 1 {
            return 0;
        }
        let ok = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .zip(effects::require().ok())
            .is_some_and(|(world, fx)| fx.spawn_visual_lightning(world, [1032.5, 250.0, 1028.5]));
        command.reply(&format!("decorative lightning accepted={ok}"));
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Fixture, id = "alex_lightning_visual_probe");
