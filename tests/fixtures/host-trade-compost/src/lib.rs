use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item},
    wandering_trades::{self, Pool, Trade},
};

const BLOSSOM: &str = "abi_trade_compost:blossom";
const PEEL: &str = "abi_trade_compost:peel";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        items::require_compostability()?;
        wandering_trades::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().unwrap();
        let compost = items::require_compostability().unwrap();
        let trades = wandering_trades::require().unwrap();
        for (id, name, chance) in [(BLOSSOM, "Blossom", 0.65), (PEEL, "Peel", 1.0)] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name: name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
            compost.register(reg, id, chance)?;
        }
        assert_eq!(
            compost.register(reg, BLOSSOM, 0.65),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(
            compost.register(reg, "minecraft:paper", 1.0),
            Err(RegistrationError::InvalidDefinition)
        );
        for (pool, result, cost_count, result_count, max_uses) in [
            (Pool::Common, BLOSSOM, 3, 2, 2),
            (Pool::Uncommon, PEEL, 1, 2, 1),
        ] {
            trades.register(
                reg,
                &Trade {
                    pool,
                    cost: "minecraft:emerald",
                    cost_count,
                    result,
                    result_count,
                    max_uses,
                    xp: 1,
                    price_multiplier: 0.05,
                },
            )?;
        }
        moddedmc_api::info("abi trade compost ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_trade_compost");
