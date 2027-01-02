//! Fixture only: invoke the new operation during a real connected player's use.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, entities, equipment, stacks,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::content::require()?;
        entities::require()?.require_extension(entities::EntitiesExtension::Player)?;
        stacks::require()?.require_extension(stacks::StacksExtension::Component)?;
        let eq = equipment::require()?;
        eq.require_living_hands()?;
        eq.require_living_use_details()?;
        eq.require_player_stack_cooldown()?;
        equipment::require_player_use_cancel()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for (tag, name) in [
            "idle",
            "wrong_hand",
            "stale",
            "cancel20",
            "cancel0",
            "nonfood",
        ]
        .iter()
        .enumerate()
        {
            reg.add_command(
                &format!("probe_use_{name}"),
                "Test matching active item use",
                tag as u64,
            )?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .and_then(|p| {
                p.with_entity_context(|_, player| {
                    let eq = equipment::require().unwrap();
                    let cancel = equipment::require_player_use_cancel().unwrap();
                    let active = || eq.living_use_state(player).and_then(|s| s.main_hand);
                    let Some(hand) = active() else {
                        return tag == 0
                            && eq.living_held_stack(player, true).is_some_and(|stack| {
                                !cancel.cancel_matching(player, true, &stack, 20)
                            });
                    };
                    let Some(held) = eq.living_held_stack(player, hand) else {
                        return false;
                    };
                    // The fixture sets the selected hotbar slot to zero. Offhand occupies index 40.
                    let slot = if hand { 0 } else { 40 };
                    let ready = || eq.player_stack_cooldown(player, slot, None);
                    let is_food = stacks::require()
                        .unwrap()
                        .component(&held, "minecraft:food")
                        .is_some();
                    if !ready() {
                        return false;
                    }
                    match tag {
                        1 => {
                            !cancel.cancel_matching(player, !hand, &held, 20)
                                && active() == Some(hand)
                                && ready()
                        }
                        2 => eq
                            .living_held_stack(player, !hand)
                            .is_some_and(|different| {
                                different != held
                                    && !cancel.cancel_matching(player, hand, &different, 20)
                                    && active() == Some(hand)
                                    && ready()
                            }),
                        3 | 4 if is_food => {
                            let ticks = if tag == 3 { 20 } else { 0 };
                            cancel.cancel_matching(player, hand, &held, ticks)
                                && active().is_none()
                                && ready() == (ticks == 0)
                                && !cancel.cancel_matching(player, hand, &held, ticks)
                        }
                        // A food-only caller does not invoke the generic operation on a drinking player.
                        5 => !is_food && active() == Some(hand) && ready(),
                        _ => false,
                    }
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("player use cancel probe {tag}: {passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture);
