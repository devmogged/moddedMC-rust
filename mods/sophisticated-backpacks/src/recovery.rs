//! Operator recovery of save-global backpack storage.

use super::*;
use moddedmc_api::commands::{self, Argument, Node};

pub(super) const LIST: u64 = 16;
const LIST_PLAYER: u64 = 17;
const GIVE: u64 = 18;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Access {
    player: String,
    stack: Vec<u8>,
    time: u64,
}

pub(super) fn remember(
    store: &mut Store,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    player: &str,
) -> bool {
    let stack = store.placed.get(&id).map(|p| p.stack.clone()).or_else(|| {
        (0..=40).find_map(|slot| {
            let stack = entity.player_inventory_stack(slot)?;
            (single_bag(&stack) == Some((id, tier))).then_some(stack)
        })
    });
    let Some(stack) = stack else { return false };
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    if store.access.get(&id).is_some_and(|record| {
        record.player == player
            && same_stack(&Some(record.stack.clone()), &Some(stack.clone()))
            && time.saturating_sub(record.time) < 30
    }) {
        return false;
    }
    store.access.insert(
        id,
        Access {
            player: player.into(),
            stack,
            time,
        },
    );
    true
}

fn reissue(store: &mut Store, old: u64) -> Option<(u64, Vec<u8>)> {
    let tier = store.bags.get(&old)?.tier;
    if store.root_lockout(old, tier).is_some() {
        return None;
    }
    let item = store
        .access
        .get(&old)
        .map(|record| record.stack.as_slice())
        .filter(|raw| single_bag(raw) == Some((old, tier)));
    let fallback;
    let raw = if let Some(raw) = item {
        raw
    } else {
        let (path, _, _, _) = TIERS.get(usize::from(tier))?;
        fallback = marker(&format!("{NS}{path}"))?;
        &fallback
    };
    let new = store.next_id()?;
    let replacement = with_replaced_identity(raw, new)?;
    store.rekey_endpoint(old, new)?;
    let bag = store.bags.remove(&old)?;
    store.bags.insert(new, bag);
    if let Some(mut record) = store.access.remove(&old) {
        record.stack.clone_from(&replacement);
        store.access.insert(new, record);
    }
    store.next = new;
    Some((new, replacement))
}

fn recover(world: World<'_>, target: Entity<'_>, old: u64) -> Option<u64> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let canonical = store.canonical(old);
    if ACTIVE
        .try_lock()
        .ok()?
        .keys()
        .any(|&id| store.canonical(id) == canonical)
        || !no_foreign_carrier(world, None, old)
        || !player_transactions::require_external_item_custody_audit()
            .ok()?
            .clear(world, key, |raw| {
                stack_bag(raw).is_some_and(|(id, _)| id == old)
            })
    {
        return None;
    }
    let snapshot = host.transfers.snapshot(target)?;
    if snapshot
        .slots
        .iter()
        .chain([&snapshot.cursor])
        .any(|raw| stack_bag(raw).is_some_and(|(id, _)| id == old))
    {
        return None;
    }
    let empty = (0..36).find(|&slot| snapshot.slots.get(slot).is_some_and(Vec::is_empty))?;
    let (new, stack) = reissue(&mut store, old)?;
    let mut after = snapshot.slots.clone();
    after[empty] = stack;
    transfers::commit(
        world,
        target,
        host,
        key,
        Some(&before),
        &store,
        &snapshot,
        &after,
        None,
        None,
    )?
    .then_some(new)
}

pub(super) fn command(tag: u64, command: &moddedmc_api::Command<'_>) -> i32 {
    let (Ok(commands), Ok(content)) = (commands::require(), content::require()) else {
        return 0;
    };
    if tag == GIVE {
        let Some(id) = commands
            .string(command, "identity")
            .and_then(|text| text.parse().ok())
        else {
            commands.failure(
                command,
                "Enter the numeric identity shown by /sophisticatedbackpacks list.",
            );
            return 0;
        };
        let mut recovered = None;
        commands.select(command, "target", Argument::Player, |world, target, _| {
            recovered = recover(world, target, id);
        });
        if let Some(new) = recovered {
            command.reply(&format!("Recovered backpack {id} as {new}."));
            return 1;
        }
        commands.failure(
            command,
            "Recovery requires an unclaimed archive and an empty player slot.",
        );
        return 0;
    }
    let Some(store) = content.command_world(command).and_then(read) else {
        return 0;
    };
    let player = if tag == LIST_PLAYER {
        let Some(name) = commands.string(command, "player") else {
            return 0;
        };
        Some(name)
    } else {
        None
    };
    let mut entries: Vec<_> = store
        .bags
        .iter()
        .filter_map(|(&id, bag)| {
            let access = store.access.get(&id);
            (bag.valid()
                && player.as_ref().is_none_or(|name| {
                    access.is_some_and(|record| record.player.eq_ignore_ascii_case(name))
                }))
            .then_some((id, bag, access))
        })
        .collect();
    entries.sort_by_key(|(_, _, access)| std::cmp::Reverse(access.map_or(0, |record| record.time)));
    command.reply("Saved backpacks");
    for (id, bag, access) in entries {
        let title = TIERS
            .get(usize::from(bag.tier))
            .map_or("Backpack", |(_, title, _, _)| *title);
        let owner = access.map_or("unknown player", |record| record.player.as_str());
        command.reply(&format!("{id}  {title}  {owner}"));
    }
    1
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let commands = commands::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    commands
        .require_selectors()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    commands.add(
        reg,
        "sophisticatedbackpacks",
        "List or recover saved backpacks",
        2,
        &[
            Node {
                parent: None,
                name: "list",
                argument: Argument::Literal,
                tag: Some(LIST),
            },
            Node {
                parent: Some(0),
                name: "player",
                argument: Argument::String,
                tag: Some(LIST_PLAYER),
            },
            Node {
                parent: None,
                name: "give",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(2),
                name: "target",
                argument: Argument::Player,
                tag: None,
            },
            Node {
                parent: Some(3),
                name: "identity",
                argument: Argument::String,
                tag: Some(GIVE),
            },
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_retires_the_previous_identity_without_cloning_storage() {
        let mut store = Store::default();
        let old = store.reserve(0).unwrap();
        let original_stack = marker("minecraft:diamond");
        store.bags.get_mut(&old).unwrap().items[0] = original_stack.clone();
        let (new, stack) = reissue(&mut store, old).unwrap();
        assert!(new > old);
        assert_eq!(single_bag(&stack), Some((new, 0)));
        assert!(store.root_lockout(old, 0).is_some());
        assert_eq!(store.bags[&new].items[0], original_stack);
        let mut saved = Store::decode(&store.encode().unwrap()).unwrap();
        assert!(reissue(&mut saved, old).is_none());
    }
}
