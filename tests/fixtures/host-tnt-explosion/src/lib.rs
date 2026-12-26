mod territory;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, WorldExtension},
};

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::TntExplosion)
    }
    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        registry.add_command("abi_tnt_test", "Check TNT fire and destruction", 0)?;
        registry.add_command("abi_tnt_persisted", "Check saved explosion damage", 1)?;
        territory::register(registry)
    }
    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if (10..=12).contains(&tag) {
            return territory::run(tag, &command);
        }
        let passed = content::require()
            .ok()
            .and_then(|api| {
                let world = api.command_world(&command)?;
                let air = api.state("minecraft:air")?;
                let fire = api.state("minecraft:fire")?;
                let obsidian = api.state("minecraft:obsidian")?;
                let glass = api.state("minecraft:glass")?;
                let center = |x| Pos { x, y: 300, z: 3000 };
                let read = |pos| {
                    let mut state = [0];
                    world.read(&[pos], &mut state).then_some(state[0])
                };
                let check = |x, ignite| {
                    if read(center(x)) != Some(glass) {
                        return false;
                    }
                    if world.tnt_explosion([f64::from(x) + 0.5, 300.5, 3000.5], 4.0, ignite)
                        != Some(true)
                    {
                        return false;
                    }
                    let cells: Vec<_> = (-5..=5)
                        .flat_map(|dx| {
                            (-5..=5).map(move |dz| Pos {
                                x: x + dx,
                                y: 300,
                                z: 3000 + dz,
                            })
                        })
                        .collect();
                    let mut states = vec![0; cells.len()];
                    if !world.read(&cells, &mut states) {
                        return false;
                    }
                    let fires = states.iter().filter(|&&s| s == fire).count();
                    moddedmc_api::info(&format!("abi tnt fire={ignite} ignitions={fires}"));
                    matches!(read(center(x)), Some(s) if s == air || s == fire)
                        && read(Pos {
                            y: 299,
                            ..center(x)
                        }) == Some(obsidian)
                        && if ignite { fires > 0 } else { fires == 0 }
                };
                Some(if tag == 0 {
                    // Bad arguments must not enter the vanilla explosion loop.
                    world.tnt_explosion([f64::NAN, 300.5, 3000.5], 4.0, true) == Some(false)
                        && world.tnt_explosion([3000.5, 300.5, 3000.5], 0.0, true) == Some(false)
                        && check(3000, false)
                        && check(3040, true)
                } else {
                    read(center(3000)) == Some(air)
                        && read(center(3040)).is_some_and(|s| s != glass)
                        && read(Pos {
                            y: 299,
                            ..center(3000)
                        }) == Some(obsidian)
                        && read(Pos {
                            y: 299,
                            ..center(3040)
                        }) == Some(obsidian)
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi tnt tag={tag} passed={passed}"));
        i32::from(passed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_tnt");
