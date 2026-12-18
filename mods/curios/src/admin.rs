//! Permanent slot capacity commands from Curios 17.0.2 CuriosCommand.

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    block_output::ArchiveEdit,
    commands::{self, Argument, Branch, Node},
    content::World,
};

use super::{ARCHIVE_LOCK, Archive, RUNTIME, Runtime, UUID_BYTES, attributes, hex, player_slots};

const SET: u64 = 1;
const ADD: u64 = 2;
const REMOVE: u64 = 3;
// Keep all exposed cells storable by the existing archive/menu contract.
const MAX_CELLS: u32 =
    (moddedmc_api::abi::MAX_SAVED_DATA_BYTES / std::mem::size_of::<i32>()) as u32;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let commands = commands::require()?;
    commands.require_tree()?;
    commands.require_selectors()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let commands = commands::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let mut nodes = Vec::new();
    for (name, tag) in [("set", SET), ("add", ADD), ("remove", REMOVE)] {
        let first = nodes.len() as u32;
        nodes.extend([
            Node {
                parent: None,
                name,
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(first),
                name: "slot",
                argument: Argument::Word,
                tag: None,
            },
            Node {
                parent: Some(first + 1),
                name: "player",
                argument: Argument::Player,
                tag: Some(tag),
            },
            Node {
                parent: Some(first + 2),
                name: "amount",
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: Some(tag),
            },
        ]);
    }
    let branches: Vec<_> = nodes
        .into_iter()
        .map(|node| Branch { node, op_level: 0 })
        .collect();
    commands.add_tree(
        registry,
        "curios",
        "Manage Curios slot capacity",
        2,
        None,
        &branches,
    )
}

fn delta(tag: u64, old: i64, current: u32, amount: i32) -> Option<i64> {
    let change = match tag {
        SET => i64::from(amount) - i64::from(current),
        ADD => i64::from(amount),
        REMOVE => -i64::from(amount),
        _ => return None,
    };
    let next = old.checked_add(change)?;
    // Bounds constrain administrative input, not the original slot definition.
    // Keep the persisted modifier exactly representable for released f64 math.
    (next.unsigned_abs() <= u64::from(MAX_CELLS)).then_some(next)
}

fn change(
    runtime: Runtime,
    world: World<'_>,
    player: [u8; UUID_BYTES],
    slot: &str,
    tag: u64,
    amount: i32,
) -> Option<u32> {
    let base = player_slots(runtime);
    let _guard = ARCHIVE_LOCK.lock().ok()?;
    let before = runtime.saved.read(&world, runtime.key);
    let mut archive = match before.as_deref() {
        Some(bytes) => fastnbt::from_bytes::<Archive>(bytes).ok()?,
        None => Archive::default(),
    };
    let old_slots = attributes::worn(&archive, &player, &base).slots;
    let index = old_slots
        .iter()
        .position(|definition| definition.id == slot)?;
    let key = hex(&player);
    let entry = archive.command_slots.entry(key.clone()).or_default();
    let old = entry.get(slot).copied().unwrap_or(0);
    let next = delta(tag, old, old_slots[index].size, amount)?;
    if next == old {
        return Some(old_slots[index].size);
    }
    if next == 0 {
        entry.remove(slot);
    } else {
        entry.insert(slot.to_owned(), next);
    }
    if entry.is_empty() {
        archive.command_slots.remove(&key);
    }
    let new_size = attributes::worn(&archive, &player, &base)
        .slots
        .get(index)?
        .size;
    if new_size > MAX_CELLS {
        return None;
    }
    archive.resize(&player, &base, &old_slots);
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    runtime
        .checked
        .write(
            world,
            ArchiveEdit {
                key: runtime.key,
                expected: before.as_deref(),
                replacement: &replacement,
            },
        )
        .then_some(new_size)
}

pub(super) fn command(tag: u64, command: &Command<'_>) -> i32 {
    let (Ok(commands), Some(&runtime)) = (commands::require(), RUNTIME.get()) else {
        return 0;
    };
    let Some(slot) = commands.string(command, "slot") else {
        return 0;
    };
    let amount = commands.integer(command, "amount").unwrap_or(1);
    let mut changed = false;
    let _ = commands.select(
        command,
        "player",
        Argument::Player,
        |world, entity, name| {
            if let Some(uuid) = runtime.mobs.uuid(entity)
                && let Some(size) = change(runtime, world, uuid, &slot, tag, amount)
            {
                commands.feedback(
                    command,
                    &format!("Curios slots for {name}: {slot} = {size}"),
                );
                changed = true;
            }
        },
    );
    if !changed {
        commands.failure(command, "Curios slot capacity change refused");
    }
    i32::from(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permanent_delta_tracks_visible_size_without_resetting_previous_grants() {
        assert_eq!(delta(SET, 2, 6, 3), Some(-1));
        assert_eq!(delta(ADD, -1, 3, 2), Some(1));
        assert_eq!(delta(REMOVE, 1, 5, 1), Some(0));
        assert_eq!(delta(REMOVE, 0, 1, i32::MIN), None);
    }
}
