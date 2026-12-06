//! Create: Central Kitchen 2.6.2b (NeoForge Minecraft 1.21.1).
pub mod recipe_unpacking;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::World,
    services::{
        create_arm::{self, ArmDeposits, Deposit},
        farmersdelight_board::{self, Boards},
    },
};

const BOARD: &str = "farmersdelight:cutting_board";
static HOST: OnceLock<(ArmDeposits, Boards)> = OnceLock::new();

struct CentralKitchen;

impl Mod for CentralKitchen {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = HOST.set((create_arm::require()?, farmersdelight_board::require()?));
        Ok(())
    }

    fn register(&self, _: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let (arm, _) = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        for facing in ["north", "east", "south", "west"] {
            for waterlogged in [false, true] {
                if !arm.declare_state(
                    &format!("{BOARD}[facing={facing},waterlogged={waterlogged}]"),
                    deposit,
                ) {
                    return Err(RegistrationError::InvalidDefinition);
                }
            }
        }
        Ok(())
    }
}

fn deposit(world: World<'_>, position: Pos, stack: &[u8], simulate: bool) -> Option<Deposit> {
    let (_, boards) = HOST.get()?;
    let consumed = boards.offer(world, position, stack, simulate);
    (consumed != 0).then_some(Deposit {
        consumed,
        replacement: None,
    })
}

moddedmc_api::export_mod!(CentralKitchen);
