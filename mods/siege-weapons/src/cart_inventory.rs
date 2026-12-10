//! The release's 54-slot horse cart inventory, backed by the host's
//! saved-data/player transaction. Actor state holds movement, not item copies.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Player,
    abi::{ENTITY_PLAYER, MAX_SAVED_DATA_BYTES, MAX_STACK_BYTES},
    block_output::ArchiveEdit,
    containers::ActorHopperEvent,
    content::World,
    entities::Entity,
    inventory_menu::{Access, Action, ManagedChange, ManagedSlots, Validity},
};

use crate::{ActorData, Cart, CartKind, RUNTIME, Runtime, uuid_key};

const SLOTS: usize = 54;
const ACCESS: [Access; SLOTS] = [Access {
    take: true,
    insert: true,
}; SLOTS];
type Archive = BTreeMap<String, Vec<ByteArray>>;
type PendingDiscards = BTreeMap<String, BTreeMap<[u8; 16], Vec<u8>>>;

#[derive(Clone)]
struct LiveCart {
    dimension: String,
    inventory: u64,
}

static LIVE: OnceLock<Mutex<BTreeMap<[u8; 16], LiveCart>>> = OnceLock::new();
static NEXT_INVENTORY: AtomicU64 = AtomicU64::new(1);
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());
static HAS_PENDING_DISCARDS: AtomicBool = AtomicBool::new(false);
static PENDING_DISCARDS: Mutex<PendingDiscards> = Mutex::new(BTreeMap::new());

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
    match runtime
        .apis
        .archives
        .read(world, runtime.cart_inventory_key)?
    {
        Some(bytes) => decode_archive(&bytes),
        None => Some(Archive::new()),
    }
}

fn decode_archive(bytes: &[u8]) -> Option<Archive> {
    if bytes.len() > MAX_SAVED_DATA_BYTES {
        return None;
    }
    let archive = fastnbt::from_bytes::<Archive>(bytes).ok()?;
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

pub(super) fn queue_discard(world: World<'_>, uuid: [u8; 16], payload: Vec<u8>) {
    unloaded(world, uuid);
    if let (Some(dimension), Ok(mut pending)) = (world.dimension_id(), PENDING_DISCARDS.lock()) {
        let entries = if let Some(existing) = pending.get_mut(dimension) {
            existing
        } else {
            pending.entry(dimension.to_owned()).or_default()
        };
        entries.insert(uuid, payload);
        HAS_PENDING_DISCARDS.store(true, Ordering::Relaxed);
    }
}

pub(super) fn discard_pending(world: World<'_>) {
    if !HAS_PENDING_DISCARDS.load(Ordering::Relaxed) {
        return;
    }
    let (Some(&runtime), Some(dimension)) = (RUNTIME.get(), world.dimension_id()) else {
        return;
    };
    let queued = PENDING_DISCARDS.lock().ok().and_then(|mut pending| {
        let removed = pending.remove(dimension);
        if pending.is_empty() {
            HAS_PENDING_DISCARDS.store(false, Ordering::Relaxed);
        }
        removed
    });
    for (uuid, expected) in queued.into_iter().flatten() {
        let Some(id) = runtime.apis.mobs.by_uuid(world, &uuid) else {
            continue;
        };
        runtime.apis.entities.with_entity(world, id, |actor| {
            if runtime.apis.mobs.uuid(actor) != Some(uuid) {
                return;
            }
            let Some(payload) = runtime.apis.actors.data(actor) else {
                return;
            };
            let Some(cart) = pending_discard(&expected, &payload) else {
                return;
            };
            for id in runtime.apis.mobs.passengers(actor) {
                if !runtime
                    .apis
                    .entities
                    .with_entity(world, id, |rider| {
                        let Some(view) = rider.view() else {
                            return false;
                        };
                        if view.kind & ENTITY_PLAYER != 0 {
                            rider.stop_riding()
                        } else {
                            let equine = rider.equine_control(false, None);
                            let dismounted = runtime
                                .apis
                                .actors
                                .dismount_persistent(world, actor, id, &payload);
                            if !dismounted && equine {
                                let _ = rider.equine_control(true, None);
                            }
                            dismounted
                        }
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            if runtime.apis.mobs.passengers(actor).is_empty() {
                destroy(runtime, world, actor, uuid, &payload, &cart);
            }
        });
    }
}

fn pending_discard(expected: &[u8], payload: &[u8]) -> Option<Cart> {
    if payload != expected {
        return None;
    }
    let ActorData::Cart(cart) = serde_json::from_slice(payload).ok()? else {
        return None;
    };
    (cart.kind == CartKind::SmallHorse && cart.health == 0.0 && cart.validate()).then_some(cart)
}

/// Remove the cart, its claim and every exact output in one journal decision.
/// The host admits only a checkpointed root actor; callers dismount riders.
fn destroy(
    runtime: Runtime,
    world: World<'_>,
    actor: Entity<'_>,
    uuid: [u8; 16],
    expected_payload: &[u8],
    cart: &Cart,
) -> bool {
    let Ok(_guard) = ARCHIVE_LOCK.lock() else {
        return false;
    };
    let Some(expected) = runtime
        .apis
        .archives
        .read(world, runtime.cart_inventory_key)
    else {
        return false;
    };
    let Some(expected) = expected else {
        return actor.discard();
    };
    let Some(archive) = decode_archive(&expected) else {
        return false;
    };
    let key = uuid_key(&uuid);
    if !archive.contains_key(&key) {
        // No item claim exists, so no cross-save disposition is needed.
        return actor.discard();
    }
    let drop_contents = if !cart.discard_without_drops {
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
    let Some((replacement, drops)) = destruction_plan(archive, &key, drop_contents) else {
        return false;
    };
    if drops
        .iter()
        .any(|stack| runtime.apis.stacks.info(stack).is_none())
    {
        return false;
    }
    runtime.apis.archive_discard.discard(
        world,
        actor,
        runtime.cart_inventory_key,
        Some(&expected),
        |record| checkpoint_matches(record, expected_payload).then_some((replacement, drops)),
    )
}

fn destruction_plan(
    mut archive: Archive,
    key: &str,
    drop_contents: bool,
) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
    let row = archive.remove(key)?;
    let drops = if drop_contents {
        row.into_iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| stack.iter().map(|byte| byte.cast_unsigned()).collect())
            .collect()
    } else {
        Vec::new()
    };
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    (replacement.len() <= MAX_SAVED_DATA_BYTES).then_some((replacement, drops))
}

fn checkpoint_matches(record: &[u8], expected: &[u8]) -> bool {
    let Ok(record) = fastnbt::from_bytes::<BTreeMap<String, Value>>(record) else {
        return false;
    };
    let Some(Value::Compound(data)) = record.get("data") else {
        return false;
    };
    let Some(Value::Compound(namespace)) = data.get("moddedmc") else {
        return false;
    };
    if !matches!(namespace.get("native_actor"), Some(Value::String(owner)) if owner == env!("CARGO_PKG_NAME"))
    {
        return false;
    }
    let Some(Value::ByteArray(payload)) = namespace.get("native_actor_data") else {
        return false;
    };
    payload
        .iter()
        .map(|byte| byte.cast_unsigned())
        .eq(expected.iter().copied())
}

pub fn open(
    runtime: Runtime,
    world: World<'_>,
    uuid: [u8; 16],
    player: &Player<'_>,
    name: Option<&str>,
) -> bool {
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
    let name = name.and_then(|json| runtime.apis.text.resolve(json));
    let title = name.as_deref().unwrap_or("Small Horse Cart");
    let title = if cfg!(feature = "release-assets") {
        // The upstream horse cart uses the vanilla six-row chest artwork.
        title.to_owned()
    } else {
        moddedmc_api::inventory_menu::layout_title("siegeweapons:cart", title)
    };
    runtime.apis.cart_menus.open(
        player,
        runtime.cart_menu,
        inventory,
        &title,
        ManagedSlots {
            world,
            access: &ACCESS,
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

pub fn hopper(event: ActorHopperEvent<'_>) -> Option<bool> {
    let runtime = *RUNTIME.get()?;
    let payload = runtime.apis.actors.data(event.actor)?;
    let ActorData::Cart(cart) = serde_json::from_slice(&payload).ok()? else {
        return None;
    };
    if cart.kind != CartKind::SmallHorse || !cart.validate() || cart.health <= 0.0 {
        return None;
    }
    let uuid = runtime.apis.mobs.uuid(event.actor)?;
    let inventory = current(event.world, &uuid)?;
    let expected = runtime
        .apis
        .archives
        .read(event.world, runtime.cart_inventory_key)?;
    let mut archive = match expected.as_deref() {
        Some(bytes) => decode_archive(bytes)?,
        None => Archive::new(),
    };
    let contents = slots(&archive, &uuid);
    let automation = runtime.apis.hoppers;
    let native_slots = automation.slots(&event);
    let change = if event.push {
        (0..native_slots).find_map(|native_slot| {
            let stack = automation.stack(&event, native_slot)?;
            let (slot, replacement) = insertion(
                &contents,
                &stack,
                runtime.apis.stacks.info(&stack)?.max_count,
            )?;
            Some((native_slot, stack, slot, Some(replacement)))
        })
    } else {
        contents.iter().enumerate().find_map(|(slot, stack)| {
            let stack = stack.as_deref()?;
            let info = runtime.apis.stacks.info(stack)?;
            let (item, _) = stack_parts(stack)?;
            let offered = counted(item.clone(), 1)?;
            let native_slot = (0..native_slots)
                .find(|&native_slot| automation.accepts(&event, native_slot, &offered))?;
            let replacement = if info.count > 1 {
                Some(counted(item, info.count - 1)?)
            } else {
                None
            };
            Some((native_slot, offered, slot, replacement))
        })
    };
    let Some((native_slot, stack, cart_slot, replacement)) = change else {
        return Some(false);
    };
    let mut contents = contents;
    contents[cart_slot] = replacement;
    update_row(&mut archive, uuid_key(&uuid), &contents);
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    if replacement.len() > MAX_SAVED_DATA_BYTES {
        return Some(false);
    }

    // The shared view lock also serializes clicks. Publish it only once the
    // native slot and exact archive preimage have retired from the journal.
    Some(runtime.apis.cart_menus.mutate(
        event.world,
        runtime.cart_menu,
        inventory,
        &ACCESS,
        &contents,
        || {
            let Ok(_guard) = ARCHIVE_LOCK.lock() else {
                return false;
            };
            runtime.apis.hoppers.transfer(
                &event,
                native_slot,
                &stack,
                &payload,
                ArchiveEdit {
                    key: runtime.cart_inventory_key,
                    expected: expected.as_deref(),
                    replacement: &replacement,
                },
            )
        },
    ))
}

fn update_row(archive: &mut Archive, key: String, contents: &[Option<Vec<u8>>]) {
    if contents.iter().all(Option::is_none) {
        archive.remove(&key);
    } else {
        archive.insert(
            key,
            contents
                .iter()
                .map(|slot| {
                    ByteArray::new(
                        slot.as_deref()
                            .unwrap_or_default()
                            .iter()
                            .map(|b| b.cast_signed())
                            .collect(),
                    )
                })
                .collect(),
        );
    }
}

fn stack_parts(bytes: &[u8]) -> Option<(BTreeMap<String, Value>, u32)> {
    let mut nbt: BTreeMap<_, _> = fastnbt::from_bytes(bytes).ok()?;
    let Value::Int(count) = nbt.remove("count")? else {
        return None;
    };
    u32::try_from(count)
        .ok()
        .filter(|count| *count > 0)
        .map(|count| (nbt, count))
}

fn counted(mut item: BTreeMap<String, Value>, count: u32) -> Option<Vec<u8>> {
    item.insert("count".to_owned(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&item).ok()
}

fn insertion(contents: &[Option<Vec<u8>>], stack: &[u8], limit: u32) -> Option<(usize, Vec<u8>)> {
    let (item, _) = stack_parts(stack)?;
    for (slot, current) in contents.iter().enumerate() {
        let Some(current) = current else {
            return Some((slot, counted(item, 1)?));
        };
        if let Some((stored, count)) = stack_parts(current)
            && stored == item
            && count < limit
        {
            return Some((slot, counted(item, count + 1)?));
        }
    }
    None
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
        .map(|slot| slot.map(<[u8]>::to_vec))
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
    let Some(before_slots) = event.change.before_slots() else {
        return;
    };
    if !before_slots.eq(slots(&archive, &uuid).iter().map(Option::as_deref)) {
        return;
    }
    update_row(&mut archive, uuid_key(&uuid), &proposed);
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
    fn hopper_inserts_one_exact_item_in_first_eligible_cart_slot() {
        let item = |name: &str, count| {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": count,
                "components": {"minecraft:custom_name": name},
            }))
            .unwrap()
        };
        let stack = item("delivery", 5_i32);
        let slots = [
            Some(item("other", 2)),
            Some(item("delivery", 64)),
            Some(item("delivery", 4)),
            None,
        ];
        let (slot, after) = insertion(&slots, &stack, 64).unwrap();
        assert_eq!(slot, 2);
        assert_eq!(stack_parts(&after).unwrap(), stack_parts(&stack).unwrap());
        let (slot, after) = insertion(&[None, Some(stack.clone())], &stack, 64).unwrap();
        assert_eq!(slot, 0);
        assert_eq!(stack_parts(&after).unwrap().1, 1);
        assert!(insertion(&slots[..2], &stack, 64).is_none());
    }

    #[test]
    fn destruction_plans_exact_stacks_and_preserves_other_claims() {
        let key = uuid_key(&[1; 16]);
        let other = uuid_key(&[2; 16]);
        let mut row: Vec<_> = (0..SLOTS).map(|_| ByteArray::new(Vec::new())).collect();
        row[0] = ByteArray::new(vec![1, -2]);
        row[53] = ByteArray::new(vec![3, 4]);
        let archive = Archive::from([(key.clone(), row.clone()), (other.clone(), row.clone())]);
        let (replacement, drops) = destruction_plan(archive.clone(), &key, true).unwrap();
        assert_eq!(drops, vec![vec![1, 254], vec![3, 4]]);
        let restored: Archive = fastnbt::from_bytes(&replacement).unwrap();
        assert!(!restored.contains_key(&key));
        assert_eq!(restored.get(&other), Some(&row));
        assert!(destruction_plan(restored, &key, true).is_none());
        let (discard, drops) = destruction_plan(archive.clone(), &key, false).unwrap();
        assert!(drops.is_empty());
        assert_eq!(discard, replacement);
        assert_eq!(archive.get(&key), Some(&row)); // rejected plan leaves the preimage
    }

    #[test]
    fn discard_checks_checkpointed_payload_bytes() {
        let expected = [1, 128, 255];
        let record = BTreeMap::from([(
            "data",
            Value::Compound(std::collections::HashMap::from([(
                "moddedmc".to_owned(),
                Value::Compound(std::collections::HashMap::from([
                    (
                        "native_actor".to_owned(),
                        Value::String(env!("CARGO_PKG_NAME").to_owned()),
                    ),
                    (
                        "native_actor_data".to_owned(),
                        Value::ByteArray(ByteArray::new(vec![1, -128, -1])),
                    ),
                ])),
            )])),
        )]);
        let bytes = fastnbt::to_bytes(&record).unwrap();
        assert!(checkpoint_matches(&bytes, &expected));
        assert!(!checkpoint_matches(&bytes, &[1, 128, 0]));
        assert!(!checkpoint_matches(&[], &expected));
    }

    #[test]
    fn pending_discard_requires_the_exact_dead_cart_payload_after_reload() {
        use crate::encode_actor;

        let cart = Cart::new(CartKind::SmallHorse, [1; 16], 0.0).unwrap();
        let healthy = encode_actor(&ActorData::Cart(cart.clone())).unwrap();
        assert!(pending_discard(&healthy, &healthy).is_none());
        for creative in [false, true] {
            let mut dead = cart.clone();
            if creative {
                dead.mark_creative_discard();
            } else {
                assert!(dead.damage(dead.max_health()));
            }
            let saved = encode_actor(&ActorData::Cart(dead.clone())).unwrap();
            assert!(pending_discard(&saved, &healthy).is_none());
            assert_eq!(
                pending_discard(&saved, &saved)
                    .unwrap()
                    .discard_without_drops,
                creative
            );
            dead.owner = [2; 16];
            let other = encode_actor(&ActorData::Cart(dead)).unwrap();
            assert!(pending_discard(&saved, &other).is_none());
        }
        let mut transport = Cart::new(CartKind::Transport, [1; 16], 0.0).unwrap();
        assert!(transport.damage(transport.max_health()));
        let transport = encode_actor(&ActorData::Cart(transport)).unwrap();
        assert!(pending_discard(&transport, &transport).is_none());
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
