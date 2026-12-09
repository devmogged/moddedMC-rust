use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    entities::{self, EntitiesExtension},
    items::{self, Item},
};

const PAPER: &str = "abi_carried_item_ticks:probe";
const HELMET: &str = "abi_carried_item_ticks:helmet";
#[derive(Clone, Copy)]
struct Observation {
    age: i32,
    slot: u32,
    count: u32,
}

static OBSERVATIONS: Mutex<Option<Vec<Observation>>> = Mutex::new(None);

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        carried_item_ticks::require()?;
        entities::require()?.require_extension(EntitiesExtension::PlayerInventory)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let missing = |_| RegistrationError::InvalidDefinition;
        let items = items::require().map_err(missing)?;
        let ticks = carried_item_ticks::require().map_err(missing)?;
        for (id, carrier, model) in [
            (PAPER, "minecraft:paper", "minecraft:item/paper"),
            (
                HELMET,
                "minecraft:leather_helmet",
                "minecraft:item/leather_helmet",
            ),
        ] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name: "Inventory Tick Probe",
                    carrier,
                    model,
                },
            )?;
            ticks.register::<Self>(reg, id)?;
        }
        reg.add_command("carried_ticks_arm", "Begin observing inventory ticks", 0)?;
        reg.add_command("carried_ticks_check", "Check occupied inventory ticks", 1)?;
        reg.add_command("carried_ticks_empty", "Check empty registered inventory", 2)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let mut seen = OBSERVATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let passed = if tag == 0 {
            *seen = Some(Vec::new());
            true
        } else if let Some(seen) = seen.take() {
            if tag == 2 {
                seen.is_empty()
            } else {
                let frames: Vec<_> = seen.chunk_by(|a, b| a.age == b.age).collect();
                frames.len() >= 4
                    && frames[1..frames.len() - 1].iter().all(|frame| {
                        frame.iter().map(|entry| (entry.slot, entry.count)).eq([
                            (0, 7),
                            (39, 1),
                            (40, 3),
                        ])
                    })
            }
        } else {
            false
        };
        command.reply(&format!("Carried item ticks check {tag} passed={passed}"));
        i32::from(passed)
    }
}

impl CarriedItem for Fixture {
    fn inventory_tick(event: InventoryTick<'_>) {
        // This re-enters the inventory reader and would hang if the engine held its lock.
        let valid = event.player.player_inventory_item(event.slot).as_deref() == Some(event.item);
        let Some(age) = event.player.age() else {
            return;
        };
        let mut seen = OBSERVATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(seen) = seen.as_mut()
            && seen.len() < 64
        {
            seen.push(Observation {
                age,
                slot: event.slot,
                count: if valid { event.count } else { 0 },
            });
        }
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_carried_item_ticks");
