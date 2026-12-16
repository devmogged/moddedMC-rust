//! Independent consumer of the public stationary FE and kinetic services.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content,
    services::{create_kinetics, stationary_energy},
};

mod receiver;

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        commands::require()?;
        content::require()?.require_extension(content::WorldExtension::ContentEntityTransaction)?;
        stationary_energy::require_extraction()?;
        create_kinetics::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        receiver::register(reg)?;
        let bounds = [
            ("x", -30_000_000, 30_000_000),
            ("y", -2048, 2047),
            ("z", -30_000_000, 30_000_000),
            ("amount", 1, 100_000),
            ("simulate", 0, 1),
        ];
        let nodes: Vec<_> = bounds
            .iter()
            .enumerate()
            .map(|(i, &(name, min, max))| Node {
                parent: i.checked_sub(1).map(|n| n as u32),
                name,
                argument: Argument::Integer { min, max },
                tag: (i == 4).then_some(0),
            })
            .collect();
        let commands = commands::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        commands.add(
            reg,
            "motorenergyfixture",
            "Test stationary FE reception",
            2,
            &nodes,
        )?;
        let movement: Vec<_> = ["x", "y", "z", "tx", "ty", "tz", "amount"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Node {
                parent: i.checked_sub(1).map(|p| p as u32),
                name,
                argument: {
                    let (_, min, max) = bounds[if i == 6 { 3 } else { i % 3 }];
                    Argument::Integer { min, max }
                },
                tag: (i == 6).then_some(2),
            })
            .collect();
        commands.add(
            reg,
            "energymovefixture",
            "Move FE between stationary ports",
            2,
            &movement,
        )?;
        let mut query = nodes;
        query.truncate(3);
        query[2].tag = Some(1);
        commands.add(
            reg,
            "motorkineticfixture",
            "Read live shaft speed",
            2,
            &query,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let commands = commands::require().unwrap();
        let get = |name| commands.integer(&command, name).unwrap();
        let pos = Pos {
            x: get("x"),
            y: get("y"),
            z: get("z"),
        };
        let Some(world) = content::require().unwrap().command_world(&command) else {
            return 0;
        };
        if tag == 1 {
            let Some(reading) = create_kinetics::require().unwrap().read(world, pos) else {
                return 0;
            };
            command.reply(&format!(
                "motorfixture shaft x={} rpm={}",
                pos.x, reading.rpm
            ));
            return 1;
        }
        let service = stationary_energy::require().unwrap();
        if tag == 2 {
            let to = Pos {
                x: get("tx"),
                y: get("ty"),
                z: get("tz"),
            };
            let requested = i64::from(get("amount"));
            let moved = service.move_to(world, pos, 5, to, 4, requested);
            command.reply(&format!("fixture requested={requested} moved={moved}"));
            return i32::from(moved == requested);
        }
        let simulate = get("simulate") != 0;
        let amount = i64::from(get("amount"));
        let moved = service.transfer(world, pos, 4, amount, true, simulate);
        command.reply(&format!(
            "motorfixture x={} simulate={simulate} moved={moved}",
            pos.x
        ));
        i32::from(moved == amount)
    }
}

moddedmc_api::export_mod!(Fixture, id = "createaddition_motor_energy_fixture");
