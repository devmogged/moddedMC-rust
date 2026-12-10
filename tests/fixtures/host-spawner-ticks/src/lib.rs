use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, content::World, spawner_ticks,
    worldgen_block_entities,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        spawner_ticks::require()?;
        worldgen_block_entities::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        spawner_ticks::require().unwrap().subscribe(reg, tick)
    }
}

fn tick(world: World<'_>, pos: Pos) {
    let api = worldgen_block_entities::require().unwrap();
    if api.spawner_target(world, pos).as_deref() == Some("minecraft:pig")
        && api.replace_spawner_target(world, pos, "minecraft:pig", "minecraft:cow")
    {
        moddedmc_api::info("spawner tick fixture replaced pig with cow");
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_spawner_ticks");
