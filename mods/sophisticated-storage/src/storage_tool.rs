use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_SNEAKING,
    content::World,
    entities::Entity,
    interaction::BlockItemPlaced,
    player_actions::{self, ACTION_PRESSED},
    player_transactions::{self, SlotEdit},
};

use crate::inventory::{Compound, decode_stack};

pub(crate) const ID: &str = "sophisticatedstorage:storage_tool";
const NEXT: &str = "sophisticatedstorage:storage_tool_next_mode";
const PREVIOUS: &str = "sophisticatedstorage:storage_tool_previous_mode";
const MODE_TAG: &str = "toolMode";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Link,
    Lock,
    CountDisplay,
    LockDisplay,
    TierDisplay,
    UpgradesDisplay,
    FillLevelDisplay,
}

const MODES: &[(Mode, &str, &str)] = &[
    (Mode::Link, "LINK", "Storage Tool: Linking"),
    (Mode::Lock, "LOCK", "Storage Tool: Toggle Lock"),
    (
        Mode::CountDisplay,
        "COUNT_DISPLAY",
        "Storage Tool: Toggle Count Display",
    ),
    (
        Mode::LockDisplay,
        "LOCK_DISPLAY",
        "Storage Tool: Toggle Lock Display",
    ),
    (
        Mode::TierDisplay,
        "TIER_DISPLAY",
        "Storage Tool: Toggle Tier Display",
    ),
    (
        Mode::UpgradesDisplay,
        "UPGRADES_DISPLAY",
        "Storage Tool: Toggle Upgrades Display",
    ),
    (
        Mode::FillLevelDisplay,
        "FILL_LEVEL_DISPLAY",
        "Storage Tool: Toggle Fill Level Display",
    ),
];

fn selected_mode(data: &Compound) -> usize {
    if let Some(Value::String(saved)) = data.get(MODE_TAG) {
        MODES.iter().position(|(_, id, _)| saved == id).unwrap_or(0)
    } else {
        0
    }
}

pub(crate) fn mode(data: &Compound) -> Mode {
    MODES[selected_mode(data)].0
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    apply_on_placement(event.world, event.player, event.position, event.main_hand);
}

pub(crate) fn apply_on_placement(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    main_hand: bool,
) {
    if !main_hand {
        return;
    }
    let place = || {
        const OFF_HAND: u32 = 40;
        let offhand = player.player_inventory_stack(OFF_HAND)?;
        let mut stack = decode_stack(&offhand)?;
        if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID) {
            return None;
        }
        let data = crate::links::tool_data(&mut stack)?;
        let snapshot = world.entity_snapshot(position)?;
        if crate::blocks::storage(snapshot.state).is_none()
            && !crate::tanks::is_state(snapshot.state)
        {
            return None;
        }
        match mode(data) {
            Mode::Lock => crate::locking::apply(world, position, &snapshot, Mode::Lock),
            Mode::Link => crate::links::link_placed(world, position, data),
            _ => None,
        }
    };
    let _ = place();
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    player_actions::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (action, suffix, label) in [
        (NEXT, "+", "Next Storage Tool Mode"),
        (PREVIOUS, "-", "Previous Storage Tool Mode"),
    ] {
        actions.add(
            registry,
            action,
            label,
            &format!("moddedmc:shift_scroll/{ID}/{suffix}"),
            ACTION_PRESSED,
            scroll,
        )?;
    }
    Ok(())
}

pub(crate) fn scroll(world: World<'_>, entity: Entity<'_>, action: &str, phase: u8) {
    if phase != ACTION_PRESSED || entity.flags() & ENTITY_SNEAKING == 0 {
        return;
    }
    if !matches!(action, NEXT | PREVIOUS) {
        crate::tanks::held::cycle(world, entity, action);
        return;
    }
    let change = || {
        let player = entity.as_player()?;
        let slot = entity.player_selected_slot()?;
        let expected = entity.player_inventory_stack(slot)?;
        let mut stack = decode_stack(&expected)?;
        if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID) {
            return None;
        }
        let data = crate::links::tool_data(&mut stack)?;
        let step = if action == NEXT { 1 } else { MODES.len() - 1 };
        let (_, next, label) = MODES[(selected_mode(data) + step) % MODES.len()];
        data.insert(MODE_TAG.into(), Value::String(next.into()));
        let replacement = fastnbt::to_bytes(&stack).ok()?;
        let changed = player_transactions::require().ok()?.compare(
            world,
            entity,
            &[SlotEdit {
                slot,
                expected: &expected,
                replacement: &replacement,
            }],
            None,
        );
        if changed {
            player.action_bar(label);
        }
        Some(())
    };
    let _ = change();
}
