use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, CellEdit, NonPlayerBreak, PlayerBreak},
    content::{EntitySnapshot, World},
};

use super::{ID, Saved, load};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let output = block_output::require()?;
    output.require_multi_cell_break()?;
    output.require_non_player_break()?;
    moddedmc_api::player_transactions::require()?;
    moddedmc_api::fluid_world::require()?;
    moddedmc_api::multi_entity_cas::require_admitted_placement()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let output = block_output::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    output.on_player_break(registry, |event| {
        crate::cart_assembler_rail::player_break(&event)
            .or_else(|| crate::schematic::cannon::player_break(&event))
            .or_else(|| crate::schematic::table::player_break(&event))
            .unwrap_or_else(|| player_break(event))
    })?;
    output.on_non_player_break(registry, |event| {
        crate::cart_assembler_rail::non_player_break(&event)
            .or_else(|| crate::schematic::cannon::non_player_break(&event))
            .or_else(|| crate::schematic::table::non_player_break(&event))
            .unwrap_or_else(|| non_player_break(event))
    })
}

fn player_break(event: PlayerBreak<'_>) -> BreakDecision {
    let Some(facing) = facing(event.state) else {
        return BreakDecision::Pass;
    };
    let Some((snapshot, data)) = captured(event.world, event.position, event.state, facing) else {
        return BreakDecision::Denied;
    };
    let Some(held) = held_for_break(&data) else {
        return BreakDecision::Denied;
    };
    if data.held_item.is_none() {
        return BreakDecision::Pass;
    }
    if !event.allowed {
        return BreakDecision::Denied;
    }
    let Some(game_mode) = moddedmc_api::mobs::require()
        .ok()
        .and_then(|mobs| mobs.game_mode(event.player))
    else {
        return BreakDecision::Denied;
    };
    let mut drops = held;
    if event.drop_block && game_mode != 1 {
        let Ok(block) = fastnbt::to_bytes(&fastnbt::nbt!({"id": ID, "count": 1i32})) else {
            return BreakDecision::Denied;
        };
        drops.push(block);
    }
    commit(event.world, event.position, &snapshot, &drops)
}

fn non_player_break(event: NonPlayerBreak<'_>) -> BreakDecision {
    let Some(facing) = facing(event.state) else {
        return BreakDecision::Pass;
    };
    let Some((snapshot, data)) = captured(event.world, event.position, event.state, facing) else {
        return BreakDecision::Denied;
    };
    let Some(mut drops) = held_for_break(&data) else {
        return BreakDecision::Denied;
    };
    if data.held_item.is_none() {
        return BreakDecision::Pass;
    }
    if event.drop_items {
        let Some(mut native) = event.drops_at(event.position, event.state) else {
            return BreakDecision::Denied;
        };
        drops.append(&mut native);
    } else {
        drops.clear();
    }
    commit(event.world, event.position, &snapshot, &drops)
}

fn facing(state: u32) -> Option<u8> {
    match crate::states()?.kind(state)? {
        crate::kinetics::Kind::WeightedEjector(facing) => Some(facing),
        _ => None,
    }
}

fn captured(world: World<'_>, pos: Pos, state: u32, facing: u8) -> Option<(EntitySnapshot, Saved)> {
    let before = world.entity_snapshot(pos)?;
    if before.state != state {
        return None;
    }
    let (_, data) = load(&before, facing)?;
    Some((before, data))
}

fn held_for_break(data: &Saved) -> Option<Vec<Vec<u8>>> {
    // Create spawns each launched stack at its own curve point and velocity.
    // This single-cell break API emits at the broken block. Don't fake those
    // airborne outputs or split the block removal from its custody.
    if !data.launched_items.is_empty() {
        return None;
    }
    Some(match &data.held_item {
        Some(held) => vec![held.bytes()?],
        None => vec![],
    })
}

fn commit(
    world: World<'_>,
    pos: Pos,
    expected: &EntitySnapshot,
    drops: &[Vec<u8>],
) -> BreakDecision {
    let Some(content) = crate::CONTENT.get() else {
        return BreakDecision::Denied;
    };
    let Some(description) = content.describe_state(expected.state) else {
        return BreakDecision::Denied;
    };
    let replacement = if description.contains("waterlogged=true") {
        "minecraft:water"
    } else {
        "minecraft:air"
    };
    let Some(replacement_state) = content.state(replacement) else {
        return BreakDecision::Denied;
    };
    let outputs = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    if block_output::require().is_ok_and(|tx| {
        tx.break_drops(
            world,
            CellEdit {
                position: pos,
                state: expected.state,
                incarnation: expected.incarnation,
                expected: Some(&expected.nbt),
                replacement_state,
                replacement: None,
            },
            &outputs,
        )
    }) {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}
