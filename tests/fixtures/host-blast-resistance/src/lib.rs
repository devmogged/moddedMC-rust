use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, block_physics,
    commands::{self, Argument, Node},
    content::{self, Block, State, WorldExtension},
};

const ID: &str = "abi_resistance:shield";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::BlastResistance)?;
        block_physics::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_block(
                reg,
                &Block {
                    id: ID,
                    display_name: "Shield",
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states: &[State {
                        properties: "",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    }],
                },
                None,
            )?;
        block_physics::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set(reg, ID, 70., 50., true, "minecraft:stone")?;
        reg.add_command("abi_resistance", "Read block explosion resistance", 0)?;
        let axis = |name, parent, tag| Node {
            name,
            parent,
            argument: Argument::Integer {
                min: -30_000_000,
                max: 30_000_000,
            },
            tag,
        };
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "abi_resistance_at",
                "Read resistance at x y z in this world",
                2,
                &[
                    axis("x", None, None),
                    axis("y", Some(0), None),
                    axis("z", Some(1), Some(1)),
                ],
            )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 1 {
            let Ok(args) = commands::require() else {
                return 0;
            };
            let (Some(x), Some(y), Some(z)) = (
                args.integer(&command, "x"),
                args.integer(&command, "y"),
                args.integer(&command, "z"),
            ) else {
                return 0;
            };
            let result = content::require()
                .ok()
                .and_then(|api| api.command_world(&command))
                .and_then(|world| world.blast_resistance(Pos { x, y, z }));
            if let Some(value) = result {
                command.reply(&format!("abi resistance at {x} {y} {z} = {value}"));
                return 1;
            }
            return 0;
        }
        let passed = content::require().ok().and_then(|api| api.command_world(&command))
            .is_some_and(|world| {
                let pos = |x, y| Pos { x, y, z: 3000 };
                let stone = world.blast_resistance(pos(3000, 300));
                let obsidian = world.blast_resistance(pos(3001, 300));
                let custom = world.blast_resistance(pos(3002, 300));
                let air = world.blast_resistance(pos(3003, 300));
                let waterlogged = world.blast_resistance(pos(3004, 300));
                let dry = world.blast_resistance(pos(3005, 300));
                let outside = world.blast_resistance(pos(3000, 1000));
                let unloaded = world.blast_resistance(pos(300000, 300));
                moddedmc_api::info(&format!("abi resistance stone={stone:?} obsidian={obsidian:?} custom={custom:?} air={air:?} waterlogged={waterlogged:?} dry={dry:?} outside={outside:?} unloaded={unloaded:?}"));
                stone == Some(6.) && obsidian == Some(1200.) && custom == Some(50.)
                    && air == Some(0.) && waterlogged == dry && dry.is_some_and(|v| v < 100.)
                    && outside.is_none() && unloaded.is_none()
            });
        moddedmc_api::info(&format!("abi resistance passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_resistance");
