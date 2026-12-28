use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, World},
    lightning::{self, DimensionFlags},
};

const ROD: Pos = Pos {
    x: 3000,
    y: 300,
    z: 3000,
};
const OTHER_ROD: Pos = Pos { x: 3004, ..ROD };
const MARKED: [f64; 3] = [3000.25, 301.0, 3000.75];
const UNMARKED: [f64; 3] = [3004.5, 301.0, 3000.5];
static MARKED_COUNT: AtomicU32 = AtomicU32::new(0);
static UNMARKED_COUNT: AtomicU32 = AtomicU32::new(0);
static ERRORS: AtomicU32 = AtomicU32::new(0);
static OBSERVE_WEATHER: AtomicBool = AtomicBool::new(false);

fn observe(world: World<'_>, position: [f64; 3], marker: Option<u64>) {
    // Optional separate weather-only world: no command or mod creates a bolt after arming.
    if OBSERVE_WEATHER.load(Ordering::Relaxed)
        && world.dimension_id() == Some("minecraft:overworld")
        && world.is_thundering()
        && position.into_iter().all(f64::is_finite)
    {
        moddedmc_api::info(&format!(
            "abi lightning weather first strike marker={marker:?} position={position:?}"
        ));
    }
    let (rod, valid) = if position == MARKED {
        MARKED_COUNT.fetch_add(1, Ordering::Relaxed);
        (ROD, marker == Some(0))
    } else if position == UNMARKED {
        UNMARKED_COUNT.fetch_add(1, Ordering::Relaxed);
        (OTHER_ROD, marker.is_none())
    } else {
        return;
    };
    let mut state = [0];
    let powered = world.read(&[rod], &mut state)
        && content::require().ok().and_then(|api| {
            api.state("minecraft:lightning_rod[facing=up,powered=true,waterlogged=false]")
        }) == Some(state[0]);
    if !valid || !powered || world.dimension_id() != Some("minecraft:overworld") {
        ERRORS.fetch_add(1, Ordering::Relaxed);
    }
    moddedmc_api::info(&format!(
        "abi lightning strike marker={marker:?} powered={powered}"
    ));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        lightning::require().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        lightning::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_first_strike(reg, observe)?;
        reg.add_command(
            "abi_lightning_spawn",
            "Query rods and spawn marked lightning",
            0,
        )?;
        reg.add_command("abi_lightning_count", "Verify first strikes", 1)?;
        reg.add_command("abi_lightning_nether", "Verify Nether dimension flags", 2)?;
        reg.add_command("abi_lightning_watch", "Observe actual weather strikes", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .zip(lightning::require().ok())
            .is_some_and(|(world, api)| match tag {
                0 => {
                    let unloaded = Pos {
                        x: 1_000_000,
                        ..ROD
                    };
                    api.dimension_flags(world)
                        == (DimensionFlags {
                            skylight: true,
                            ceiling: false,
                        })
                        && api.rods(world, ROD, 0) == Some(vec![ROD])
                        && api.rods(world, ROD, 4).is_some_and(|rods| {
                            rods.len() == 2 && rods.contains(&ROD) && rods.contains(&OTHER_ROD)
                        })
                        && api.rods(world, ROD, 129).is_none()
                        && api
                            .rods(world, unloaded, 128)
                            .is_some_and(|rods| rods.is_empty())
                        && !api.spawn(world, [1_000_000.0, 301.0, 3000.5], 1)
                        && !api.spawn(world, [f64::NAN, 301.0, 3000.5], 1)
                        && api.spawn(world, MARKED, 0)
                }
                1 => {
                    MARKED_COUNT.load(Ordering::Relaxed) == 1
                        && UNMARKED_COUNT.load(Ordering::Relaxed) == 1
                        && ERRORS.load(Ordering::Relaxed) == 0
                }
                2 => {
                    api.dimension_flags(world)
                        == (DimensionFlags {
                            skylight: false,
                            ceiling: true,
                        })
                }
                3 => {
                    let ready = world.dimension_id() == Some("minecraft:overworld")
                        && world.is_thundering();
                    OBSERVE_WEATHER.store(ready, Ordering::Relaxed);
                    ready
                }
                _ => false,
            });
        moddedmc_api::info(&format!("abi lightning tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_lightning");
