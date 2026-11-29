//! Exercise the player stack replacement with a level debit through the SDK.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry, interaction,
};

const ITEM: &str = "minecraft:compass";
const TARGET: Pos = Pos { x: 0, y: 64, z: 0 };

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        interaction::require_player_stack_data()?;
        interaction::require_player_stack_data_debit().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_debit_survival", "Pay levels for a stack change", 0)?;
        reg.add_command("abi_debit_creative", "Creative players pay nothing", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let result = command
            .player
            .as_ref()
            .is_some_and(|player| run(tag, player));
        moddedmc_api::info(&format!("abi debit tag={tag} passed={result}"));
        i32::from(result)
    }
}

fn run(tag: u64, player: &Player<'_>) -> bool {
    let (Ok(data), Ok(debit)) = (
        interaction::require_player_stack_data(),
        interaction::require_player_stack_data_debit(),
    ) else {
        return false;
    };
    let target = Some(("minecraft:overworld", TARGET));
    if tag == 0 {
        // Five levels: too expensive and stale preimages change nothing, then a paid change.
        !debit.replace_lodestone_debit(player, ITEM, &[1, 2, 3], &[4, 5], target, 10)
            && data.contains(player, ITEM, &[1, 2, 3])
            && !debit.replace_lodestone_debit(player, ITEM, &[9], &[4, 5], target, 3)
            && debit.replace_lodestone_debit(player, ITEM, &[1, 2, 3], &[4, 5], target, 3)
            && data.contains(player, ITEM, &[4, 5])
            && !data.contains(player, ITEM, &[1, 2, 3])
    } else {
        debit.replace_lodestone_debit(player, ITEM, &[4, 5], &[6], None, 50)
            && data.contains(player, ITEM, &[6])
    }
}

moddedmc_api::export_mod!(Fixture);
