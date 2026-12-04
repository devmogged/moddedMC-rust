use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::World,
    items::{self, Item},
    projectile_world::{self, DispenseBehaviour},
    stacks,
};

const ITEM: &str = "abi_projectile_world:charge";
const PLAIN: &str = "abi_projectile_world:plain";

struct Fixture;

impl DispenseBehaviour for Fixture {
    fn dispense(world: World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8 {
        let (Ok(projectiles), Ok(stacks)) = (projectile_world::require(), stacks::require()) else {
            return 0;
        };
        let Some(info) = stacks.info(stack) else {
            return 0;
        };
        if facing != 5 || info.count < 2 {
            moddedmc_api::info("abi projectile dispenser refused");
            return 0;
        }
        let target = Pos {
            x: position.x + 3,
            ..position
        };
        if !projectiles.prime_tnt(world, target, 200, None) {
            moddedmc_api::info("abi projectile dispenser refused");
            return 0;
        }
        moddedmc_api::info("abi projectile dispenser consumed two");
        2
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        projectile_world::require()?;
        items::require()?;
        stacks::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for id in [ITEM, PLAIN] {
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name: "Dispenser test charge",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        let projectiles =
            projectile_world::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        projectiles.register_dispense::<Self>(registry, ITEM)?;
        if projectiles
            .register_dispense::<Self>(registry, ITEM)
            .is_ok()
            || projectiles
                .register_dispense::<Self>(registry, "abi_projectile_world:missing")
                .is_ok()
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("abi projectile dispenser ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_projectile_world");
