//! Create: Central Kitchen 2.6.2b (NeoForge Minecraft 1.21.1).
mod cutting_conversions;
mod pot_unpacking;
mod recipe_unpacking;
mod release_display_parts;
mod release_settings;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::World,
    services::{
        create_arm::{self, ArmDeposits, ArmTransfers, Deposit},
        create_burner_hats::{self, BurnerHats},
        create_heat::{self, BoilerHeatSources},
        farmersdelight_board::{self, Boards},
        farmersdelight_cookware::{self, Cookware, Portions},
        farmersdelight_heat::{self, Heat},
    },
};

const BOARD: &str = "farmersdelight:cutting_board";
const POT: &str = "farmersdelight:cooking_pot";
const SKILLET: &str = "farmersdelight:skillet";
const STOVE: &str = "farmersdelight:stove";
struct Host {
    arm: ArmDeposits,
    transfers: ArmTransfers,
    hats: BurnerHats,
    boards: Boards,
    cookware: Cookware,
    portions: Portions,
}
static HOST: OnceLock<Host> = OnceLock::new();
static HEAT: OnceLock<(BoilerHeatSources, Heat)> = OnceLock::new();

struct CentralKitchen;

impl Mod for CentralKitchen {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        cutting_conversions::start()?;
        pot_unpacking::start()?;
        let _ = HOST.set(Host {
            arm: create_arm::require()?,
            transfers: create_arm::require_transfers()?,
            hats: create_burner_hats::require()?,
            boards: farmersdelight_board::require()?,
            cookware: farmersdelight_cookware::require()?,
            portions: farmersdelight_cookware::require_portions()?,
        });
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
        let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (block, conductor) in [
            (POT, Some("farmersdelight:heat_conductors")),
            (SKILLET, None),
        ] {
            if !host.hats.declare(
                block,
                conductor,
                release_display_parts::chef_hats::CHEF_HAT,
                release_display_parts::chef_hats::CHEF_HAT_SMALL,
            ) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        for facing in ["north", "east", "south", "west"] {
            for lit in [false, true] {
                if !host
                    .arm
                    .declare_state(&format!("{STOVE}[facing={facing},lit={lit}]"), deposit)
                {
                    return Err(RegistrationError::InvalidDefinition);
                }
            }
            for waterlogged in [false, true] {
                if !host.arm.declare_state(
                    &format!("{BOARD}[facing={facing},waterlogged={waterlogged}]"),
                    deposit,
                ) {
                    return Err(RegistrationError::InvalidDefinition);
                }
                for tray in [false, true] {
                    if !host.arm.declare_state(
                        &format!(
                            "{SKILLET}[facing={facing},support={tray},waterlogged={waterlogged}]"
                        ),
                        deposit,
                    ) {
                        return Err(RegistrationError::InvalidDefinition);
                    }
                }
                for support in ["none", "tray", "handle"] {
                    if !host.transfers.declare_state(
                        &format!(
                            "{POT}[facing={facing},support={support},waterlogged={waterlogged}]"
                        ),
                        deposit,
                        extract,
                    ) {
                        return Err(RegistrationError::InvalidDefinition);
                    }
                }
            }
        }
        for (block, property, max) in [
            ("apple_pie", "bites", 3),
            ("sweet_berry_cheesecake", "bites", 3),
            ("chocolate_pie", "bites", 3),
            ("pumpkin_pie", "bites", 3),
            ("roast_chicken_block", "servings", 4),
            ("stuffed_pumpkin_block", "servings", 4),
            ("honey_glazed_ham_block", "servings", 4),
            ("shepherds_pie_block", "servings", 4),
            ("gleaming_salad_block", "servings", 4),
            ("rice_roll_medley_block", "servings", 8),
        ] {
            for facing in ["north", "east", "south", "west"] {
                for stage in 0..=max {
                    if !host.transfers.declare_state(
                        &format!("farmersdelight:{block}[facing={facing},{property}={stage}]"),
                        deposit,
                        extract,
                    ) {
                        return Err(RegistrationError::InvalidDefinition);
                    }
                }
            }
        }
        if !pot_unpacking::register() {
            return Err(RegistrationError::InvalidDefinition);
        }
        cutting_conversions::register()?;
        moddedmc_api::services::create_transport::enable_upright_remainders()
            .map_err(|_| RegistrationError::InvalidDefinition)
    }
}

fn deposit(world: World<'_>, position: Pos, stack: &[u8], simulate: bool) -> Option<Deposit> {
    let host = HOST.get()?;
    let board = host.boards.offer(world, position, stack, simulate);
    let consumed = if board != 0 {
        board
    } else {
        host.cookware.insert(world, position, stack, simulate)
    };
    if consumed != 0 {
        return Some(Deposit {
            consumed,
            replacement: None,
        });
    }
    Some(Deposit {
        consumed: 1,
        replacement: Some(host.portions.replace(world, position, stack, simulate)?),
    })
}

fn extract(
    world: World<'_>,
    position: Pos,
    count: u32,
    expected: Option<&[u8]>,
) -> Option<Vec<u8>> {
    HOST.get()?
        .cookware
        .extract(world, position, count, expected)
}

extern "C" fn burner_heat(state: u32) -> i8 {
    HEAT.get()
        .and_then(|(create, _)| create.heat_for_state(state))
        .map_or(-1, |heat| {
            heat.saturating_add(1).clamp(0, i32::from(i8::MAX)) as i8
        })
}

moddedmc_api::export_mod!(CentralKitchen);
