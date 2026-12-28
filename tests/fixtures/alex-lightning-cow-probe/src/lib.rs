//! Test-only subscriber. It never replaces the ordinary lightning response.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content::World,
    entities::Entity, lightning,
};
use std::sync::atomic::{AtomicU32, Ordering};

static ORDINARY: AtomicU32 = AtomicU32::new(0);
static REMOVED: AtomicU32 = AtomicU32::new(0);

fn on_hit(_: World<'_>, victim: Entity<'_>, bolt: Entity<'_>) -> bool {
    if victim.registry_id() != "minecraft:cow" || bolt.registry_id() != "minecraft:lightning_bolt" {
        return false;
    }
    match victim.display_name().as_deref() {
        Some("Count Once") => {
            ORDINARY.fetch_add(1, Ordering::SeqCst);
        }
        Some("Retire On Strike") if victim.discard() => {
            REMOVED.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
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
            "bolt_probe_counts",
            "Counts for ordinary and retiring struck cows",
            0,
        )
    }
    fn command(&self, _: u64, cmd: Command<'_>) -> i32 {
        cmd.reply(&format!(
            "bolt cow callbacks ordinary={} removed={}",
            ORDINARY.load(Ordering::SeqCst),
            REMOVED.load(Ordering::SeqCst)
        ));
        1
    }
}
moddedmc_api::export_mod!(Fixture, id = "alex_lightning_cow_probe");
