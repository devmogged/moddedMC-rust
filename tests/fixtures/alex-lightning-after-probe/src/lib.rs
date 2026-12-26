//! Test-only subscriber loaded after the initial cow observer.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content::World,
    entities::Entity, lightning,
};
use std::sync::atomic::{AtomicU32, Ordering};

static DELIVERED: AtomicU32 = AtomicU32::new(0);

fn on_hit(_: World<'_>, _: Entity<'_>, _: Entity<'_>) -> bool {
    DELIVERED.fetch_add(1, Ordering::SeqCst);
    false
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        lightning::require_vanilla_victims().map(|_| ())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        lightning::require_vanilla_victims()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_hit(reg, "minecraft:cow", on_hit)?;
        reg.add_command(
            "bolt_follower_counts",
            "Cows delivered to the second subscriber",
            0,
        )
    }
    fn command(&self, _: u64, cmd: Command<'_>) -> i32 {
        cmd.reply(&format!(
            "bolt follower deliveries={}",
            DELIVERED.load(Ordering::SeqCst)
        ));
        1
    }
}
moddedmc_api::export_mod!(Fixture, id = "alex_lightning_after_probe");
