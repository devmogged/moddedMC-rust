//! Exercise a real item-energy provider through a guarded player-stack commit.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    player_transactions::{self, SlotEdit},
    services::item_energy,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
        player_transactions::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_gauge_discharge", "Test item energy discharge", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let moved = command
            .player
            .as_ref()
            .and_then(|p| p.with_entity_context(discharge))
            .flatten();
        moddedmc_api::info(&format!("abi gauge discharge moved={moved:?}"));
        i32::from(moved.is_some())
    }
}

fn discharge(world: World<'_>, player: Entity<'_>) -> Option<i32> {
    let slot = player.player_selected_slot()?;
    let id = player.player_inventory_item(slot)?;
    let before = player.player_inventory_stack(slot)?;
    let provider = item_energy::for_item(&id)?;
    let (moved, replacement) = provider.transfer(&before, 500, false, false)?;
    let after = replacement?;
    if moved <= 0 || player.player_selected_slot()? != slot {
        return None;
    }
    player_transactions::require()
        .ok()?
        .compare(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &after,
            }],
            None,
        )
        .then_some(moved)
}

moddedmc_api::export_mod!(Fixture, id = "abi_item_gauge");
