//! The release's 54-slot horse cart inventory, backed by the host's
//! saved-data/player transaction. Actor state holds movement, not item copies.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::ByteArray;
use moddedmc_api::{
    Player,
    abi::{MAX_SAVED_DATA_BYTES, MAX_STACK_BYTES},
    content::World,
    inventory_menu::{Access, Action, ManagedChange, ManagedSlots, Validity},
};

use crate::{RUNTIME, Runtime, uuid_key};

const SLOTS: usize = 54;
type Archive = BTreeMap<String, Vec<ByteArray>>;

#[derive(Clone)]
struct LiveCart {
    dimension: String,
    inventory: u64,
}

static LIVE: OnceLock<Mutex<BTreeMap<[u8; 16], LiveCart>>> = OnceLock::new();
static NEXT_INVENTORY: AtomicU64 = AtomicU64::new(1);
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());

fn live() -> &'static Mutex<BTreeMap<[u8; 16], LiveCart>> {
    LIVE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub fn loaded(world: World<'_>, uuid: [u8; 16]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(mut carts) = live().lock() else { return };
    let entry = carts.entry(uuid).or_insert_with(|| LiveCart {
        dimension: dimension.to_owned(),
        inventory: NEXT_INVENTORY.fetch_add(1, Ordering::Relaxed),
    });
    if entry.dimension != dimension {
        *entry = LiveCart {
            dimension: dimension.to_owned(),
            inventory: NEXT_INVENTORY.fetch_add(1, Ordering::Relaxed),
        };
    }
}

pub fn unloaded(world: World<'_>, uuid: [u8; 16]) {
    if let Ok(mut carts) = live().lock()
        && carts
            .get(&uuid)
            .is_some_and(|cart| world.dimension_id() == Some(cart.dimension.as_str()))
    {
        carts.remove(&uuid);
    }
}

fn current(world: World<'_>, uuid: &[u8; 16]) -> Option<u64> {
    let carts = live().lock().ok()?;
    let cart = carts.get(uuid)?;
    (world.dimension_id()? == cart.dimension).then_some(cart.inventory)
}

fn in_reach(runtime: Runtime, world: World<'_>, uuid: &[u8; 16], position: [f64; 3]) -> bool {
    runtime.apis.mobs.by_uuid(world, uuid).is_some_and(|id| {
        runtime
            .apis
            .entities
            .with_entity(world, id, |cart| {
                cart.view().is_some_and(|view| {
                    view.position
                        .iter()
                        .zip(position)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>()
                        < 64.0
                })
            })
            .unwrap_or(false)
    })
}

fn archive_valid(archive: &Archive) -> bool {
    archive.iter().all(|(key, slots)| {
        key.len() == 32
            && key.bytes().all(|byte| byte.is_ascii_hexdigit())
            && slots.len() == SLOTS
            && slots.iter().all(|stack| stack.len() <= MAX_STACK_BYTES)
    })
}

fn read(runtime: Runtime, world: World<'_>) -> Option<Archive> {
    let Some(bytes) = runtime.apis.saved.read(&world, runtime.cart_inventory_key) else {
        return Some(Archive::new());
    };
    if bytes.len() > MAX_SAVED_DATA_BYTES {
        return None;
    }
    let archive = fastnbt::from_bytes::<Archive>(&bytes).ok()?;
    archive_valid(&archive).then_some(archive)
}

fn slots(archive: &Archive, uuid: &[u8; 16]) -> Vec<Option<Vec<u8>>> {
    match archive.get(&uuid_key(uuid)) {
        Some(slots) => slots
            .iter()
            .map(|stack| {
                (!stack.is_empty()).then(|| stack.iter().map(|&byte| byte as u8).collect())
            })
            .collect(),
        None => vec![None; SLOTS],
    }
}

/// Move the released cart's inventory to item entities on lethal damage, or
/// erase it on creative discard / disabled entity drops. The archive remains
/// authoritative until every spawn and the replacement write succeed.
pub(super) fn destroy(
    runtime: Runtime,
    world: World<'_>,
    uuid: [u8; 16],
    position: [f64; 3],
    killed: bool,
) -> bool {
    let Ok(_guard) = ARCHIVE_LOCK.lock() else {
        return false;
    };
    // A dead cart cannot continue accepting inventory clicks while a failed
    // drop is being retried on its next tick.
    if killed {
        unloaded(world, uuid);
    }
    let Some(mut archive) = read(runtime, world) else {
        return false;
    };
    let Some(row) = archive.remove(&uuid_key(&uuid)) else {
        unloaded(world, uuid);
        return true;
    };
    let drop_contents = if killed {
        let Some(enabled) = runtime
            .apis
            .mobs
            .boolean_gamerule(world, "minecraft:entity_drops")
        else {
            return false;
        };
        enabled
    } else {
        false
    };
    let Ok(replacement) = fastnbt::to_bytes(&archive) else {
        return false;
    };
    let contents: Vec<Vec<u8>> = row
        .iter()
        .filter(|stack| !stack.is_empty())
        .map(|stack| stack.iter().map(|&byte| byte as u8).collect())
        .collect();
    if drop_contents
        && contents
            .iter()
            .any(|stack| runtime.apis.stacks.info(stack).is_none())
    {
        return false;
    }
    // shortcut: live rollback prevents ordinary partial transfers; a crash
    // between archive and entity saves still needs host durable transfers.
    let success = release_contents(
        &contents,
        drop_contents,
        |stack| {
            runtime
                .apis
                .stacks
                .spawn(world, position, [0.0, 0.2, 0.0], stack)
        },
        || {
            runtime
                .apis
                .saved
                .write(&world, runtime.cart_inventory_key, &replacement)
        },
        |id| {
            if runtime
                .apis
                .entities
                .with_entity(world, id, |entity| entity.discard())
                != Some(true)
            {
                moddedmc_api::warn("siegeweapons: cart drop rollback failed");
            }
        },
    );
    if success {
        unloaded(world, uuid);
    }
    success
}

fn release_contents(
    contents: &[Vec<u8>],
    drop_contents: bool,
    mut spawn: impl FnMut(&[u8]) -> Option<i32>,
    save: impl FnOnce() -> bool,
    mut rollback: impl FnMut(i32),
) -> bool {
    let mut spawned = Vec::new();
    if drop_contents {
        for stack in contents {
            let Some(id) = spawn(stack) else {
                spawned.into_iter().for_each(rollback);
                return false;
            };
            spawned.push(id);
        }
    }
    if save() {
        true
    } else {
        spawned.into_iter().for_each(&mut rollback);
        false
    }
}

pub fn open(runtime: Runtime, world: World<'_>, uuid: [u8; 16], player: &Player<'_>) -> bool {
    let Some(inventory) = current(world, &uuid) else {
        return false;
    };
    if !player
        .with_entity_context(|_, entity| {
            entity
                .view()
                .is_some_and(|view| in_reach(runtime, world, &uuid, view.position))
        })
        .unwrap_or(false)
    {
        return false;
    }
    runtime.apis.cart_menus.open(
        player,
        runtime.cart_menu,
        inventory,
        "Small Horse Cart",
        ManagedSlots {
            world,
            access: &[Access {
                take: true,
                insert: true,
            }; SLOTS],
            controls: &[],
            context: &uuid,
        },
        || {
            let _guard = ARCHIVE_LOCK.lock().ok()?;
            let contents = slots(&read(runtime, world)?, &uuid);
            contents
                .iter()
                .flatten()
                .all(|stack| runtime.apis.stacks.info(stack).is_some())
                .then_some(contents)
        },
    )
}

pub fn valid(event: Validity<'_>) -> bool {
    if crate::siege_table::is_menu(event.inventory) {
        return crate::siege_table::valid(event);
    }
    let (Some(&runtime), Ok(uuid)) = (RUNTIME.get(), <[u8; 16]>::try_from(event.context)) else {
        return false;
    };
    current(event.world, &uuid) == Some(event.inventory)
        && event
            .player
            .with_entity_context(|_, player| {
                player
                    .view()
                    .is_some_and(|view| in_reach(runtime, event.world, &uuid, view.position))
            })
            .unwrap_or(false)
}

pub fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    context.len() == 16
        && usize::from(slot) < SLOTS
        && !stack.is_empty()
        && stack.len() <= MAX_STACK_BYTES
}

pub fn route(context: &[u8], stack: &[u8]) -> u64 {
    if accepts(context, 0, stack) {
        (1u64 << SLOTS) - 1
    } else {
        0
    }
}

pub fn action(event: Action<'_>) {
    if crate::siege_table::is_menu(event.inventory) {
        crate::siege_table::action(event);
    }
}

pub fn changed(mut event: ManagedChange<'_>) {
    let (Some(&runtime), Ok(uuid)) = (RUNTIME.get(), <[u8; 16]>::try_from(event.context)) else {
        return;
    };
    let world = event.change.world;
    if current(world, &uuid) != Some(event.change.inventory)
        || event.change.slots().len() != SLOTS
        || event.change.overflow().len() != 0
    {
        return;
    }
    let Some(player_id) = runtime.apis.mobs.by_uuid(world, &event.change.player_uuid) else {
        return;
    };
    if !runtime
        .apis
        .entities
        .with_entity(world, player_id, |player| {
            player
                .view()
                .is_some_and(|view| in_reach(runtime, world, &uuid, view.position))
        })
        .unwrap_or(false)
    {
        return;
    }
    let proposed: Vec<_> = event
        .change
        .slots()
        .map(|slot| {
            ByteArray::new(
                slot.unwrap_or_default()
                    .iter()
                    .map(|&byte| byte as i8)
                    .collect(),
            )
        })
        .collect();
    let Ok(_guard) = ARCHIVE_LOCK.lock() else {
        return;
    };
    let Ok(carts) = live().lock() else { return };
    if !carts.get(&uuid).is_some_and(|cart| {
        cart.inventory == event.change.inventory
            && world.dimension_id() == Some(cart.dimension.as_str())
    }) {
        return;
    }
    let Some(mut archive) = read(runtime, world) else {
        return;
    };
    let key = uuid_key(&uuid);
    if proposed.iter().all(|stack| stack.is_empty()) {
        archive.remove(&key);
    } else {
        archive.insert(key, proposed);
    }
    if !archive_valid(&archive) {
        return;
    }
    // The host commits the archive and player-side click together. Never
    // publish a second item copy in the carrier's independently saved data.
    if let Ok(bytes) = fastnbt::to_bytes(&archive)
        && bytes.len() <= MAX_SAVED_DATA_BYTES
    {
        let _ = event.change.commit(runtime.cart_inventory_key, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destruction_drops_exact_stacks_or_rolls_back_without_consuming_archive() {
        let contents = vec![vec![1, 2], vec![3, 4]];
        let mut seen = Vec::new();
        let mut rolled_back = Vec::new();
        assert!(release_contents(
            &contents,
            true,
            |stack| {
                seen.push(stack.to_vec());
                Some(seen.len() as i32)
            },
            || true,
            |id| rolled_back.push(id)
        ));
        assert_eq!(seen, contents);
        assert!(rolled_back.is_empty());
        assert!(!release_contents(
            &contents,
            true,
            |stack| { (stack == [1, 2]).then_some(7) },
            || panic!("partial spawn must not save"),
            |id| rolled_back.push(id)
        ));
        assert_eq!(rolled_back, [7]);
        rolled_back.clear();
        assert!(!release_contents(
            &contents,
            true,
            |stack| Some(i32::from(stack[0])),
            || false,
            |id| rolled_back.push(id)
        ));
        assert_eq!(rolled_back, [1, 3]);
        assert!(release_contents(
            &contents,
            false,
            |_| panic!("discard must not drop"),
            || true,
            |_| panic!("nothing spawned")
        ));
    }

    #[test]
    fn cart_archive_isolated_by_uuid_and_preserves_exact_stack_bytes() {
        let mut archive = Archive::new();
        let first = [1; 16];
        let second = [2; 16];
        let stack = vec![10, 0, 0, 0, 255, 128];
        let mut row: Vec<_> = (0..SLOTS).map(|_| ByteArray::new(Vec::new())).collect();
        row[53] = ByteArray::new(stack.iter().map(|&byte| byte as i8).collect());
        archive.insert(uuid_key(&first), row);
        assert!(archive_valid(&archive));
        let mut restored =
            fastnbt::from_bytes::<Archive>(&fastnbt::to_bytes(&archive).unwrap()).unwrap();
        assert_eq!(slots(&restored, &first)[53], Some(stack));
        assert_eq!(slots(&restored, &second), vec![None; SLOTS]);
        restored.get_mut(&uuid_key(&first)).unwrap().pop();
        assert!(!archive_valid(&restored));
        assert_eq!(route(&first, &[1]), (1u64 << 54) - 1);
        assert!(!accepts(&first, 54, &[1]));
    }
}
