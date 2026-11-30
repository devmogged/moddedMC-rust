use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, RegistrationError, Registry, interaction,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        interaction::require_player_experience().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_xp_points", "Exercise exact XP point exchange", 0)?;
        reg.add_command("abi_xp_verify", "Verify XP after restart", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let result = command
            .player
            .as_ref()
            .is_some_and(|player| run(tag, player));
        moddedmc_api::info(&format!("abi xp points tag={tag} passed={result}"));
        i32::from(result)
    }
}

fn run(tag: u64, player: &Player<'_>) -> bool {
    let Ok(xp) = interaction::require_player_experience() else {
        return false;
    };
    if tag == 1 {
        return xp.balance(player) == Some(356) && xp.compare(player, 356, 0);
    }
    xp.balance(player) == Some(350)
        && !xp.compare(player, 349, 1)
        && !xp.compare(player, 350, -351)
        && !xp.compare(player, 350, i32::MAX)
        && xp.balance(player) == Some(350)
        && xp.compare(player, 350, 10)
        && xp.balance(player) == Some(360)
        && !xp.compare(player, 350, -10)
        && xp.compare(player, 360, -11)
        && xp.balance(player) == Some(349)
        && xp.compare(player, 349, 7)
        && xp.balance(player) == Some(356)
}

moddedmc_api::export_mod!(Fixture);
