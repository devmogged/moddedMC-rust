//! Operator inventory and permanent slot commands from Curios 17.0.2.

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    block_output::{self, ArchiveEdit},
    commands::{self, Argument, Branch, Node},
    content::World,
    entities::Entity,
};

use super::{ARCHIVE_LOCK, Archive, RUNTIME, Runtime, UUID_BYTES, attributes, hex, player_slots};

const SET: u64 = 1;
const ADD: u64 = 2;
const REMOVE: u64 = 3;
const CLEAR: u64 = 4;
const RESET: u64 = 5;
const DROP: u64 = 6;
// Keep all exposed cells storable by the existing archive/menu contract.
const MAX_CELLS: u32 =
    (moddedmc_api::abi::MAX_SAVED_DATA_BYTES / std::mem::size_of::<i32>()) as u32;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let commands = commands::require()?;
    commands.require_tree()?;
    block_output::require_archive_drops()?;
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
    for (name, tag) in [("clear", CLEAR), ("reset", RESET), ("drop", DROP)] {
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
                name: "player",
                argument: Argument::Player,
                tag: Some(tag),
            },
        ]);
        if tag != RESET {
            nodes.push(Node {
                parent: Some(first + 1),
                name: "slot",
                argument: Argument::Word,
                tag: Some(tag),
            });
        }
    }
    let branches: Vec<_> = nodes
        .into_iter()
        .map(|node| Branch { node, op_level: 0 })
        .collect();
    commands.add_tree(
        registry,
        "curios",
        "Manage Curios slots and inventory",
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

fn clear(
    archive: &mut Archive,
    player: [u8; UUID_BYTES],
    base: &[super::slots::SlotType],
    slot: Option<&str>,
    reset: bool,
) -> Option<()> {
    let owner = hex(&player);
    if reset {
        // Default inventories replace both layers and permanent modifiers.
        // Returns are separate custody: they are no longer equipped.
        archive.players.remove(&owner);
        archive.cosmetics.remove(&owner);
        archive.command_slots.remove(&owner);
        return Some(());
    }

    let before = attributes::worn(archive, &player, base).slots;
    if slot.is_some_and(|id| !before.iter().any(|definition| definition.id == id)) {
        return None;
    }
    for definition in &before {
        if slot.is_some_and(|id| definition.id != id) {
            continue;
        }
        for inventories in [&mut archive.players, &mut archive.cosmetics] {
            if let Some(slots) = inventories.get_mut(&owner) {
                if let Some(cells) = slots.get_mut(&definition.id) {
                    for cell in cells.iter_mut().take(definition.size as usize) {
                        *cell = fastnbt::ByteArray::new(Vec::new());
                    }
                    if cells.iter().all(|cell| cell.is_empty()) {
                        slots.remove(&definition.id);
                    }
                }
                if slots.is_empty() {
                    inventories.remove(&owner);
                }
            }
        }
    }
    // A cleared provider can shrink slots not named by the command.
    archive.resize(&player, base, &before);
    Some(())
}

fn clear_inventory(
    runtime: Runtime,
    world: World<'_>,
    player: [u8; UUID_BYTES],
    slot: Option<&str>,
    reset: bool,
) -> Option<()> {
    let base = player_slots(runtime);
    let _guard = ARCHIVE_LOCK.lock().ok()?;
    let before = runtime.saved.read(&world, runtime.key);
    let mut archive = match before.as_deref() {
        Some(bytes) => fastnbt::from_bytes::<Archive>(bytes).ok()?,
        None => Archive::default(),
    };
    clear(&mut archive, player, &base, slot, reset)?;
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
        .then_some(())
}

fn drop_plan(
    archive: &mut Archive,
    player: [u8; UUID_BYTES],
    base: &[super::slots::SlotType],
    slot: Option<&str>,
) -> Option<Vec<Vec<u8>>> {
    let before = attributes::worn(archive, &player, base).slots;
    if slot.is_some_and(|id| !before.iter().any(|definition| definition.id == id)) {
        return None;
    }
    let mut stacks = Vec::new();
    for definition in &before {
        if slot.is_some_and(|id| definition.id != id) {
            continue;
        }
        let count = super::LAYERS
            .into_iter()
            .filter_map(|layer| archive.stacks(&player, &definition.id, layer))
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(definition.size as usize);
        for index in 0..count {
            for layer in super::LAYERS {
                if let Some(cell) = archive
                    .stacks(&player, &definition.id, layer)
                    .and_then(|cells| cells.get(index))
                    .filter(|cell| !cell.is_empty())
                {
                    if stacks.len() == moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS {
                        return None;
                    }
                    stacks.push(super::bytes_u8(cell));
                }
            }
        }
    }
    if !stacks.is_empty() {
        clear(archive, player, base, slot, false)?;
    }
    Some(stacks)
}

fn drop_inventory(
    runtime: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    player: [u8; UUID_BYTES],
    slot: Option<&str>,
) -> Option<usize> {
    let position = entity.as_player()?.position();
    let origin = [
        position.x,
        position.y + entity.eye_height()? - 0.3,
        position.z,
    ];
    let drops = block_output::require_archive_drops().ok()?;
    let base = player_slots(runtime);
    let _guard = ARCHIVE_LOCK.lock().ok()?;
    let before = runtime.saved.read(&world, runtime.key);
    let mut archive = match before.as_deref() {
        Some(bytes) => fastnbt::from_bytes::<Archive>(bytes).ok()?,
        None => Archive::default(),
    };
    let outputs = drop_plan(&mut archive, player, &base, slot)?;
    if outputs.is_empty() {
        return Some(0);
    }
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    let stacks: Vec<_> = outputs.iter().map(Vec::as_slice).collect();
    drops
        .spawn(
            world,
            origin,
            &stacks,
            ArchiveEdit {
                key: runtime.key,
                expected: before.as_deref(),
                replacement: &replacement,
            },
            None,
        )
        .then_some(stacks.len())
}

pub(super) fn command(tag: u64, command: &Command<'_>) -> i32 {
    let (Ok(commands), Some(&runtime)) = (commands::require(), RUNTIME.get()) else {
        return 0;
    };
    let slot = commands.string(command, "slot");
    let amount = commands.integer(command, "amount").unwrap_or(1);
    let mut changed = false;
    let _ = commands.select(
        command,
        "player",
        Argument::Player,
        |world, entity, name| {
            let Some(uuid) = runtime.mobs.uuid(entity) else {
                return;
            };
            let feedback = match tag {
                DROP => drop_inventory(runtime, world, entity, uuid, slot.as_deref())
                    .map(|count| format!("Curios dropped for {name}: {count}")),
                CLEAR | RESET => {
                    clear_inventory(runtime, world, uuid, slot.as_deref(), tag == RESET).map(|()| {
                        let verb = if tag == RESET { "reset" } else { "cleared" };
                        format!("Curios inventory {verb} for {name}")
                    })
                }
                _ => slot.as_deref().and_then(|slot| {
                    change(runtime, world, uuid, slot, tag, amount)
                        .map(|size| format!("Curios slots for {name}: {slot} = {size}"))
                }),
            };
            if let Some(message) = feedback {
                commands.feedback(command, &message);
                changed = true;
            }
        },
    );
    if !changed {
        commands.failure(command, "Curios operator edit refused");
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

    #[test]
    fn targeted_clear_keeps_other_slot_and_capacity_modifier() {
        let player = [7; UUID_BYTES];
        let owner = hex(&player);
        let definitions = ["charm", "ring"].map(|id| super::super::slots::SlotType {
            id: id.into(),
            order: 0,
            size: 1,
            use_native_gui: true,
            add_cosmetic: true,
            render_toggle: true,
            drop_rule: Default::default(),
            validators: Default::default(),
        });
        let mut archive = Archive::default();
        archive
            .command_slots
            .entry(owner.clone())
            .or_default()
            .insert("charm".into(), 1);
        for layer in super::super::LAYERS {
            archive.set(&player, "charm", 1, layer, Some(&[7]));
            archive.set(&player, "ring", 0, layer, Some(&[8]));
        }

        assert!(clear(&mut archive, player, &definitions, Some("charm"), false).is_some());
        assert_eq!(archive.command_slots[&owner]["charm"], 1);
        assert!(archive.returns.is_empty());
        for layer in super::super::LAYERS {
            assert!(archive.stacks(&player, "charm", layer).is_none());
            assert_eq!(
                &archive.stacks(&player, "ring", layer).unwrap()[0][..],
                &[8]
            );
        }

        assert!(clear(&mut archive, player, &definitions, None, false).is_some());
        assert_eq!(archive.command_slots[&owner]["charm"], 1);
        assert!(archive.players.is_empty() && archive.cosmetics.is_empty());
    }

    #[test]
    fn reset_does_not_take_pending_returns_or_other_players_inventory() {
        let player = [7; UUID_BYTES];
        let other = [8; UUID_BYTES];
        let owner = hex(&player);
        let mut archive = Archive::default();
        for layer in super::super::LAYERS {
            archive.set(&player, "charm", 0, layer, Some(&[7]));
            archive.set(&other, "charm", 0, layer, Some(&[8]));
        }
        archive
            .command_slots
            .entry(owner.clone())
            .or_default()
            .insert("charm".into(), 1);
        archive
            .returns
            .insert(owner.clone(), vec![fastnbt::ByteArray::new(vec![9])]);

        assert!(clear(&mut archive, player, &[], Some("unknown"), false).is_none());
        assert!(archive.players.contains_key(&owner));
        assert!(clear(&mut archive, player, &[], None, true).is_some());
        assert!(!archive.command_slots.contains_key(&owner));
        assert_eq!(&archive.returns[&owner][0][..], &[9]);
        for layer in super::super::LAYERS {
            assert!(archive.stacks(&player, "charm", layer).is_none());
            assert_eq!(
                &archive.stacks(&other, "charm", layer).unwrap()[0][..],
                &[8]
            );
        }
    }

    #[test]
    fn drop_queues_exact_layers_and_refuses_an_oversized_plan_without_mutation() {
        let player = [7; UUID_BYTES];
        let owner = hex(&player);
        let max = moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS;
        let definition = super::super::slots::SlotType {
            id: "charm".into(),
            order: 0,
            size: (max + 1) as u32,
            use_native_gui: true,
            add_cosmetic: true,
            render_toggle: true,
            drop_rule: super::super::slots::DropRule::AlwaysKeep,
            validators: Default::default(),
        };
        let mut archive = Archive::default();
        for i in 0..max {
            archive.set(
                &player,
                "charm",
                i,
                super::super::Layer::Equipped,
                Some(&[7]),
            );
        }
        archive.set(
            &player,
            "charm",
            0,
            super::super::Layer::Cosmetic,
            Some(&[8]),
        );
        let saved = fastnbt::to_bytes(&archive).unwrap();
        assert!(
            drop_plan(
                &mut archive,
                player,
                std::slice::from_ref(&definition),
                None
            )
            .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&archive).unwrap(), saved);

        archive.set(
            &player,
            "charm",
            max - 1,
            super::super::Layer::Equipped,
            None,
        );
        let outputs = drop_plan(&mut archive, player, &[definition], Some("charm")).unwrap();
        assert_eq!(outputs.len(), max);
        assert_eq!(&outputs[..2], &[vec![7], vec![8]]);
        assert!(!archive.players.contains_key(&owner));
        assert!(!archive.cosmetics.contains_key(&owner));
        assert!(archive.returns.is_empty());
    }
}
