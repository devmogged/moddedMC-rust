//! Test-only full-stack particle fixture.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content, effects,
    entities::{self, EntitiesExtension},
    items,
};

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        items::require()?;
        effects::require()?.require_item_stack_particles()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        items::require().unwrap().add_item(
            reg,
            &items::Item {
                id: "abi_item_particles:emerald_probe",
                display_name: "Emerald Particle Probe",
                carrier: "minecraft:paper",
                model: "abi_item_particles:item/emerald_probe",
            },
        )?;
        reg.add_command("abi_item_particles_burst", "Emit exact slot-zero stack", 0)?;
        reg.add_command(
            "abi_item_particles_private",
            "Emit a private stack particle",
            1,
        )?;
        reg.add_command(
            "abi_item_particles_reject",
            "Reject invalid particle requests",
            2,
        )?;
        reg.add_command(
            "abi_item_particles_directed",
            "Emit a directional stack particle",
            3,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let ok = command
            .player
            .and_then(|player| {
                player.with_entity_context(|world, entity| {
                    let effects = effects::require().unwrap();
                    let Some(stack) = entity.player_inventory_stack(0) else {
                        return false;
                    };
                    let p = player.position();
                    let at = [p.x, p.y + 1.5, p.z + 2.0];
                    let emit = |stack: &[u8], viewer| {
                        effects.item_stack_particles(
                            world,
                            stack,
                            at,
                            [0.45, 0.35, 0.15],
                            0.015,
                            64,
                            viewer,
                        )
                    };
                    match tag {
                        0 => emit(&stack, None),
                        1 => emit(&stack, Some(entity.id())),
                        2 => {
                            !emit(&[], None)
                                && !emit(b"invalid", None)
                                && !emit(&stack, Some(-2))
                                && !emit(&stack, Some(i32::MAX))
                                && !effects.item_stack_particles(
                                    world,
                                    &stack,
                                    [f64::NAN, 0.0, 0.0],
                                    [0.0; 3],
                                    0.0,
                                    1,
                                    None,
                                )
                        }
                        3 => effects.item_stack_particles(
                            world,
                            &stack,
                            at,
                            [0.12, 0.04, -0.05],
                            1.0,
                            0,
                            Some(entity.id()),
                        ),
                        _ => false,
                    }
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi item particles tag={tag} passed={ok}"));
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Probe, id = "abi_item_particles");
