use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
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
        content::require()?.require_extension(WorldExtension::SkyLight)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_sky_day", "Verify separate sky and block light", 0)?;
        reg.add_command("abi_sky_night", "Verify sky darkening at night", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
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
