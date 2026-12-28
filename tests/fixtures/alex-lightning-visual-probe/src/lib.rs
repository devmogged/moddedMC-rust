//! Isolated acceptance command: publishes a real cosmetic bolt, never a victim result.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content, effects,
};

static SPAWN_TICK: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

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
                &[
                    Node {
                        parent: None,
                        name: "spawn",
                        argument: Argument::Literal,
                        tag: Some(1),
                    },
                    Node {
                        parent: None,
                        name: "elapsed",
                        argument: Argument::Literal,
                        tag: Some(2),
                    },
                ],
            )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(world) = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
        else {
            return 0;
        };
        let Some(tick) = world.game_time() else {
            return 0;
        };
        if tag == 2 {
            let Some(start) = SPAWN_TICK.get() else {
                return 0;
            };
            command.reply(&format!("decorative elapsed={}", tick - *start));
            return 1;
        }
        if tag != 1 || SPAWN_TICK.get().is_some() {
            return 0;
        }
        let ok = effects::require()
            .is_ok_and(|fx| fx.spawn_visual_lightning(world, [1032.5, 250.0, 1028.5]))
            && SPAWN_TICK.set(tick).is_ok();
        command.reply(&format!("decorative lightning accepted={ok}"));
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Fixture, id = "alex_lightning_visual_probe");
