use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::Pos,
    content::{self, Block, State, WorldExtension},
    entities::{self, EntitiesExtension},
};

const ID: &str = "abi_fall:corium";
const HOT: &str = "abi_fall:corium[phase=hot]";
const COLD: &str = "abi_fall:corium[phase=cold]";
const SOURCE: Pos = Pos {
    x: 3200,
    y: 300,
    z: 3200,
};
const LAND: Pos = Pos {
    x: 3200,
    y: 221,
    z: 3200,
};
const SUPPORTED: Pos = Pos {
    x: 3201,
    y: 221,
    z: 3200,
};

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        content::require()?.require_extension(WorldExtension::FallingBlock)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: ID,
                display_name: "Corium",
                entity: "",
                item_model: "minecraft:item/dirt",
                states: &[
                    State {
                        properties: "phase=cold",
                        physical: "minecraft:dirt",
                        model: "minecraft:block/dirt",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    },
                    State {
                        properties: "phase=hot",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    },
                ],
            },
            None,
        )?;
        reg.add_command("abi_fall_start", "Transition unsupported block", 0)?;
        reg.add_command("abi_fall_check", "Check saved falling state", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .and_then(|player| {
                player.with_entity_context(|world, _| {
                    let api = content::require().unwrap();
                    let hot = api.state(HOT).unwrap();
                    let cold = api.state(COLD).unwrap();
                    let air = api.state("minecraft:air").unwrap();
                    let read = |pos| {
                        let mut state = [u32::MAX];
                        world.read(&[pos], &mut state).then_some(state[0])
                    };
                    moddedmc_api::info(&format!(
                        "fall fixture hot={hot} cold={cold} air={air} source={:?} support={:?} below={:?} land={:?}",
                        read(SOURCE), read(SUPPORTED), read(Pos { y: 299, ..SOURCE }), read(LAND),
                    ));
                    match tag {
                        0 => {
                            let before = read(SOURCE) == Some(hot)
                                && read(SUPPORTED) == Some(cold)
                                && world.fall_block(SOURCE, cold).is_none()
                                && world.fall_block(SUPPORTED, cold).is_none()
                                && world
                                    .fall_block(
                                        Pos {
                                            x: 1000000,
                                            y: 300,
                                            z: 1000000,
                                        },
                                        hot,
                                    )
                                    .is_none()
                                && world.fall_block(Pos { y: 400, ..SOURCE }, hot).is_none();
                            let fallen = if before { world.fall_block(SOURCE, hot) } else { None };
                            moddedmc_api::info(&format!("fall fixture preconditions={before} entity={fallen:?} source_after={:?}", read(SOURCE)));
                            before && fallen.is_some()
                                && read(SOURCE) == Some(air)
                                && world.fall_block(SOURCE, hot).is_none()
                                && world.fall_block(SOURCE, air).is_none()
                        }
                        1 => {
                            read(LAND) == Some(hot)
                                && read(SOURCE) == Some(air)
                                && read(SUPPORTED) == Some(cold)
                                && world.fall_block(LAND, hot).is_none()
                        }
                        _ => false,
                    }
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi falling tag={tag} passed={passed}"));
        i32::from(passed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_fall");
