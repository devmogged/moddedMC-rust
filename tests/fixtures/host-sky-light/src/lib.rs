use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content::{self, WorldExtension},
};

const OPEN: Pos = Pos {
    x: 3000,
    y: 300,
    z: 3000,
};
const ENCLOSED: Pos = Pos {
    x: 3007,
    y: 300,
    z: 3000,
};
const OUTSIDE: Pos = Pos {
    x: 3000,
    y: 1000,
    z: 3000,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        commands::require()?;
        content::require()?.require_extension(WorldExtension::SkyLight)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_sky_day", "Verify separate sky and block light", 0)?;
        reg.add_command("abi_sky_night", "Verify sky darkening at night", 1)?;
        let nodes = [
            ("x", -30_000_000, 30_000_000),
            ("y", -2048, 2047),
            ("z", -30_000_000, 30_000_000),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, min, max))| Node {
            parent: i.checked_sub(1).map(|n| n as u32),
            name,
            argument: Argument::Integer { min, max },
            tag: (i == 2).then_some(2),
        })
        .collect::<Vec<_>>();
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "abi_light_sample",
                "Sample sky and raw brightness at a loaded position",
                2,
                &nodes,
            )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 2 {
            let Some(world) = content::require()
                .ok()
                .and_then(|api| api.command_world(&command))
            else {
                return 0;
            };
            let Ok(commands) = commands::require() else {
                return 0;
            };
            let (Some(x), Some(y), Some(z)) = (
                commands.integer(&command, "x"),
                commands.integer(&command, "y"),
                commands.integer(&command, "z"),
            ) else {
                return 0;
            };
            let pos = Pos { x, y, z };
            let sky = world.sky_light(pos);
            let raw = world.raw_brightness(pos, 0);
            moddedmc_api::info(&format!(
                "abi light sample {x} {y} {z} sky={sky:?} raw={raw:?}"
            ));
            return i32::from(raw.is_some());
        }
        let result = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .is_some_and(|world| {
                let open = world.sky_light(OPEN);
                let enclosed = world.sky_light(ENCLOSED);
                let brightness = world.raw_brightness(ENCLOSED, 0);
                let dark = world.sky_darken();
                let outside = world.sky_light(OUTSIDE);
                moddedmc_api::info(&format!(
                    "abi sky sample open={open:?} enclosed={enclosed:?} brightness={brightness:?} dark={dark:?} outside={outside:?}"
                ));
                open == Some(15)
                    && enclosed == Some(0)
                    && brightness == Some(14)
                    && outside.is_none()
                    && if tag == 0 {
                        dark == Some(0)
                    } else {
                        dark.is_some_and(|dark| dark > 7)
                    }
            });
        moddedmc_api::info(&format!("abi sky tag={tag} passed={result}"));
        i32::from(result)
    }
}

moddedmc_api::export_mod!(Fixture);
