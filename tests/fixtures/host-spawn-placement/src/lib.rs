use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    content::loaded_worlds,
    entities::{self, EntitiesExtension},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::OnGroundSpawnPosition)?;
        loaded_worlds::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        registry.add_command(
            "spawn_placement_probe",
            "Exercise vanilla ground placement",
            0,
        )?;
        registry.add_command(
            "spawn_placement_unloaded_probe",
            "Exercise ground placement in an unloaded chunk",
            1,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Ok(entities), Ok(worlds)) = (entities::require(), loaded_worlds::require()) else {
            return 0;
        };
        let passed = worlds.with_world("minecraft:overworld", |world| {
            if tag == 1 {
                let far = Pos { x: 1_000_000, y: 150, z: 1_000_000 };
                let mut before = [0];
                let mut after = [0];
                let read_before = world.read(&[far], &mut before);
                let actual = entities.on_ground_spawn_position(world, "minecraft:zombie", far);
                let read_after = world.read(&[far], &mut after);
                let unchanged = read_before && read_after && before == [abi::UNLOADED_STATE] && after == before;
                moddedmc_api::info(&format!("spawn placement unloaded: unchanged={unchanged} actual={actual}"));
                return unchanged && !actual;
            }
            let mut passed = true;
            for (name, kind, x, z, expected) in [
                ("stone floor", "minecraft:zombie", 0, 0, true),
                ("glass floor", "minecraft:zombie", 1, 0, false),
                ("magma zombie", "minecraft:zombie", 2, 0, false),
                ("magma blaze", "minecraft:blaze", 2, 0, true),
                ("water", "minecraft:zombie", 3, 6, false),
                ("solid head", "minecraft:zombie", 4, 0, false),
                ("waterlogged slab", "minecraft:zombie", 5, 6, false),
                ("rail", "minecraft:zombie", 6, 0, false),
                ("unpowered lever", "minecraft:zombie", 7, 0, false),
                ("unlit campfire", "minecraft:zombie", 8, 0, true),
                ("lit campfire", "minecraft:zombie", 9, 0, false),
                ("inside border", "minecraft:zombie", 10, 0, true),
                ("outside border", "minecraft:zombie", 11, 0, false),
                ("unknown type", "fixture:missing", 0, 0, false),
            ] {
                let pos = Pos { x, y: 150, z };
                let mut states = [abi::UNLOADED_STATE; 3];
                let loaded = world.read(&[Pos { y: 149, ..pos }, pos, Pos { y: 151, ..pos }], &mut states)
                    && states.iter().all(|&state| state != abi::UNLOADED_STATE);
                let actual = entities.on_ground_spawn_position(world, kind, pos);
                moddedmc_api::info(&format!("spawn placement {name}: loaded={loaded} actual={actual} expected={expected}"));
                passed &= loaded && actual == expected;
            }
            let invalid = Pos { x: 0, y: i32::MAX, z: 0 };
            passed && !entities.on_ground_spawn_position(world, "minecraft:zombie", invalid)
        }).unwrap_or(false);
        if tag == 1 {
            moddedmc_api::info(&format!("spawn placement unloaded probe passed={passed}"));
        } else {
            moddedmc_api::info(&format!("spawn placement probe passed={passed}"));
        }
        command.reply(if passed {
            "Spawn placement PASS"
        } else {
            "Spawn placement FAIL"
        });
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "spawn_placement_probe");
