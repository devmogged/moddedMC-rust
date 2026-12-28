//! One genuine water-cauldron interaction, shared by the two paint owners.
//! The port supplies only the next physical stack; the existing native
//! player/cell journal compares the real hand and the real water level.
use moddedmc_api::{
    block_output::CellEdit, content, interaction::PreUseRay, multi_entity_cas,
    player_transactions::SlotEdit,
};

pub(crate) enum Wash {
    Pass,
    Refuse,
    Lower(Vec<u8>),
}

pub(crate) fn use_water(ray: &PreUseRay<'_>, quote: impl FnOnce(&[u8]) -> Wash) -> bool {
    if ray.sneaking || ray.stack_nbt.is_empty() || ray.player.as_player().is_none() {
        return false;
    }
    let Some((position, _)) = ray.block else {
        return false;
    };
    let Ok(api) = content::require() else {
        return false;
    };
    let mut state = [0];
    if !ray.world.read(&[position], &mut state) {
        return false;
    }
    let lower = [
        ("minecraft:water_cauldron[level=1]", "minecraft:cauldron"),
        (
            "minecraft:water_cauldron[level=2]",
            "minecraft:water_cauldron[level=1]",
        ),
        (
            "minecraft:water_cauldron[level=3]",
            "minecraft:water_cauldron[level=2]",
        ),
    ]
    .into_iter()
    .find_map(|(before, after)| {
        if api.state(before) == Some(state[0]) {
            api.state(after)
        } else {
            None
        }
    });
    let Some(after) = lower else { return false };
    let next = match quote(ray.stack_nbt) {
        Wash::Pass => return false,
        Wash::Refuse => return true,
        Wash::Lower(next) => next,
    };
    // A recognized wash never falls back to placement or a second item use
    // after a declined native compare. No independent hand/water edit.
    if !ray.may_build
        || next.is_empty()
        || next.len() > moddedmc_api::stacks::MAX_STACK_BYTES
        || ray.world.block_entity(position).is_some()
    {
        return true;
    }
    let slot = if ray.main_hand {
        match ray.player.player_selected_slot() {
            Some(slot @ 0..=8) => slot,
            _ => return true,
        }
    } else {
        40
    };
    // The native cauldron lower operation also emits BlockChange. The
    // generic cell journal publishes block/neighbour state, not that event.
    // Require the existing event path before paying, and emit only after the
    // exact player/water image settled successfully.
    if moddedmc_api::effects::require()
        .and_then(|effects| effects.require_game_events())
        .is_err()
    {
        return true;
    }
    if let Ok(settle) = multi_entity_cas::require_player_cells()
        && settle.compare(
            ray.world,
            ray.player,
            &[SlotEdit {
                slot,
                expected: ray.stack_nbt,
                replacement: &next,
            }],
            &[CellEdit {
                position,
                state: state[0],
                replacement_state: after,
                incarnation: 0,
                expected: None,
                replacement: None,
            }],
            &[],
        )
    {
        let _ = ray.world.emit_game_event(
            "minecraft:block_change",
            [
                f64::from(position.x) + 0.5,
                f64::from(position.y) + 0.5,
                f64::from(position.z) + 0.5,
            ],
            None,
        );
    }
    true
}
