//! Create: Central Kitchen 2.6.2b (NeoForge Minecraft 1.21.1).
mod cutting_conversions;
pub mod recipe_unpacking;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::World,
    services::{
        create_arm::{self, ArmDeposits, Deposit},
        create_heat::{self, BoilerHeatSources},
        farmersdelight_board::{self, Boards},
        farmersdelight_heat::{self, Heat},
    },
};

const BOARD: &str = "farmersdelight:cutting_board";
static HOST: OnceLock<(ArmDeposits, Boards)> = OnceLock::new();
static HEAT: OnceLock<(BoilerHeatSources, Heat)> = OnceLock::new();

struct CentralKitchen;

impl Mod for CentralKitchen {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        cutting_conversions::start()?;
        let _ = HOST.set((create_arm::require()?, farmersdelight_board::require()?));
        let _ = HEAT.set((
            create_heat::require_boiler_heat()?,
            farmersdelight_heat::require()?,
        ));
        Ok(())
    }

    fn register(&self, _: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let (_, heat) = HEAT.get().ok_or(RegistrationError::InvalidDefinition)?;
        if !heat.register_source(burner_heat) {
            return Err(RegistrationError::InvalidDefinition);
        }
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
        cutting_conversions::register()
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

extern "C" fn burner_heat(state: u32) -> i8 {
    HEAT.get()
        .and_then(|(create, _)| create.heat_for_state(state))
        .map_or(-1, |heat| {
            heat.saturating_add(1).clamp(0, i32::from(i8::MAX)) as i8
        })
}

moddedmc_api::export_mod!(CentralKitchen);
