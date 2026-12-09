use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    player_death::{
        self, Death, DeathWithKeptInventory, PlayerDeathsWithContext, PlayerDeathsWithKeptInventory,
    },
    saved_data::{self, Key, SavedData},
};

static DEATHS: OnceLock<PlayerDeathsWithContext> = OnceLock::new();
static KEPT: OnceLock<PlayerDeathsWithKeptInventory> = OnceLock::new();
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();

fn observe(mut death: Death<'_>) {
    let cause = death.causing_player.map_or_else(
        || "none".into(),
        |uuid| format!("{:032x}", u128::from_be_bytes(uuid)),
    );
    moddedmc_api::info(&format!(
        "abi_death_context victim={} cause={cause} damage={} stacks={}",
        death.player.name(),
        death.damage_type.unwrap_or("missing"),
        death.drops().len()
    ));
    if death.drops().len() == 0 {
        let committed = death.claim(*KEY.get().unwrap(), b"empty");
        moddedmc_api::info(&format!("abi_death_context empty claim={committed}"));
    }
}

fn observe_kept(death: DeathWithKeptInventory<'_>) {
    let cause = death.causing_player.map_or_else(
        || "none".into(),
        |uuid| format!("{:032x}", u128::from_be_bytes(uuid)),
    );
    moddedmc_api::info(&format!(
        "abi_death_kept victim={} cause={cause} damage={}",
        death.player.name(),
        death.damage_type
    ));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = DEATHS.set(player_death::require_context()?);
        let _ = KEPT.set(player_death::require_kept_inventory()?);
        let _ = SAVED.set(saved_data::require()?);
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let _ = KEY.set(SAVED.get().unwrap().register(reg, "empty")?);
        DEATHS.get().unwrap().on_drops(reg, observe)?;
        KEPT.get().unwrap().observe(reg, observe_kept)?;
        moddedmc_api::info("abi_death_context ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_death_context");
