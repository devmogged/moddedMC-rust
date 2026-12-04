//! Independent caller of the host's liquid burner fluid and block-item APIs.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content, fluid_world,
    services::fluid_handlers,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        commands::require()?;
        content::require()?.require_extension(content::WorldExtension::Survival)?;
        fluid_handlers::require()?;
        fluid_world::require_registration()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let nodes = [
            ("x", -30000000, 30000000),
            ("y", -2048, 2047),
            ("z", -30000000, 30000000),
            ("face", 0, 6),
            ("op", 0, 7),
            ("amount", 0, 100000),
        ];
        let nodes: Vec<_> = nodes
            .iter()
            .enumerate()
            .map(|(i, &(name, min, max))| Node {
                parent: i.checked_sub(1).map(|n| n as u32),
                name,
                argument: Argument::Integer { min, max },
                tag: (i == 5).then_some(0),
            })
            .collect();
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "burnerfluidfixture",
                "Test the shared fluid handler",
                2,
                &nodes,
            )
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let commands = commands::require().unwrap();
        let get = |name| commands.integer(&command, name).unwrap();
        let pos = Pos {
            x: get("x"),
            y: get("y"),
            z: get("z"),
        };
        let face = get("face") as u8;
        let op = get("op");
        let amount = get("amount") as u32;
        let Some(world) = content::require().unwrap().command_world(&command) else {
            return 0;
        };
        let handlers = fluid_handlers::require().unwrap();
        if op == 7 {
            let registry = fluid_world::require_registration().unwrap();
            for (source, flowing, bucket) in [
                (
                    "createaddition:seed_oil",
                    "createaddition:flowing_seed_oil",
                    "createaddition:seed_oil_bucket",
                ),
                (
                    "createaddition:bioethanol",
                    "createaddition:flowing_bioethanol",
                    "createaddition:bioethanol_bucket",
                ),
            ] {
                let expected = fluid_world::FluidIdentity {
                    source: source.into(),
                    flowing: flowing.into(),
                    bucket: bucket.into(),
                };
                let valid = registry.by_fluid(source).as_ref() == Some(&expected)
                    && registry.by_fluid(flowing).as_ref() == Some(&expected)
                    && registry.by_bucket(bucket).as_ref() == Some(&expected);
                command.reply(&format!("fixture fluid {source} identity={valid}"));
            }
        } else if op == 6 {
            let mut state = [content::UNLOADED_STATE];
            let item = world
                .read(&[pos], &mut state)
                .then(|| content::require().unwrap().block_item(state[0]))
                .flatten();
            command.reply(&format!(
                "fixture block item={}",
                item.as_deref().unwrap_or("unknown")
            ));
        } else if op == 0 {
            let tanks = handlers.tanks(world, pos, face);
            let description = match tanks.as_deref() {
                Some([tank]) => format!(
                    "{} {}/{}",
                    if tank.fluid.is_empty() {
                        "empty"
                    } else {
                        &tank.fluid
                    },
                    tank.amount,
                    tank.capacity
                ),
                Some(_) => "unexpected tank count".into(),
                None => "no handler".into(),
            };
            command.reply(&format!("fixture face={face} {description}"));
        } else {
            let moved = match op {
                1 | 2 => handlers.insert(world, pos, face, "minecraft:water", amount, op == 1),
                3 | 4 => handlers.extract(world, pos, face, "minecraft:water", amount, op == 3),
                5 => handlers.insert(world, pos, face, "minecraft:lava", amount, false),
                _ => 0,
            };
            command.reply(&format!("fixture face={face} op={op} moved={moved}"));
        }
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "createaddition_fluid_fixture");
