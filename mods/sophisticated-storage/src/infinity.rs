//! Released Survival Infinity on an ordinary, unlinked placed barrel.
//! The real finite seed stays in its owner cell. The native result control
//! journals each paid player result against that exact cell, even unchanged.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, Control, ManagedSlots, Validity},
    multi_entity_cas::{self, MenuEdit, Participant},
    player_transactions::{self, SlotEdit, StackEdit},
};

use crate::{
    API, MENU,
    blocks::{Family, Storage},
    inventory::{Compound, Inventory},
    pages, stack_upgrades, upgrade_slots, within_storage_reach,
};

const UPGRADE: &str = "sophisticatedstorage:survival_infinity_upgrade";
const OFFSET: u64 = 8;
const MAGIC: &[u8; 8] = b"INF-SURV";
const NEXT_LIMIT: u64 = 1 << 55;
static NEXT: AtomicU64 = AtomicU64::new(1);
static HAS_SESSIONS: AtomicBool = AtomicBool::new(false);
type Owner = (usize, [u8; 16]);
static SESSIONS: LazyLock<Mutex<HashMap<Owner, Session>>> = LazyLock::new(Mutex::default);

#[derive(Clone)]
struct Session {
    id: u64,
    position: Pos,
    snapshot: EntitySnapshot,
}

// Normal single pages are 0..5, pairs start at 16, compression at 32,
// Tanks use 63, and editor IDs have nonzero top three bits. This reserved
// low offset is independent of the physical incarnation and never reused.
pub(crate) fn is_view(id: u64) -> bool {
    id < (1 << 61) && id % pages::ID_STRIDE == OFFSET
}

fn context(id: u64) -> [u8; 16] {
    let mut result = [0; 16];
    result[..8].copy_from_slice(MAGIC);
    result[8..].copy_from_slice(&id.to_le_bytes());
    result
}

pub(crate) fn is_context(bytes: &[u8]) -> bool {
    bytes.len() == 16 && bytes.starts_with(MAGIC)
}

pub(crate) fn is_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack) == Some(UPGRADE)
}

pub(crate) fn has(data: &Compound) -> bool {
    stack_upgrades::installed(data)
        .iter()
        .any(|item| matches!(item, Value::Compound(stack) if is_upgrade(stack)))
}

pub(crate) fn has_bytes(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(bytes)
        .ok()
        .is_some_and(|data| has(&data))
}

fn paid_upgrade(stack: &Compound) -> bool {
    is_upgrade(stack) && matches!(stack.get("count"), Some(Value::Int(1)))
}

fn owner(world: World<'_>, player: &Player<'_>) -> Option<Owner> {
    let mobs = moddedmc_api::mobs::require().ok()?;
    let uuid = player
        .with_entity_context(|_, actor| {
            (mobs.game_mode(actor)? == 0)
                .then(|| mobs.uuid(actor))
                .flatten()
        })
        .flatten()?;
    Some((world.id(), uuid))
}

fn same(a: &EntitySnapshot, b: &EntitySnapshot) -> bool {
    a.state == b.state && a.incarnation == b.incarnation && a.nbt == b.nbt
}

fn session(world: World<'_>, player: &Player<'_>, id: u64) -> Option<(Owner, Session)> {
    let key = owner(world, player)?;
    let session = SESSIONS.lock().ok()?.get(&key)?.clone();
    (session.id == id && within_storage_reach(player, session.position)).then_some((key, session))
}

fn retire(key: Owner, id: u64) {
    if let Ok(mut sessions) = SESSIONS.lock() {
        if sessions.get(&key).is_some_and(|s| s.id == id) {
            sessions.remove(&key);
        }
        HAS_SESSIONS.store(!sessions.is_empty(), Ordering::Relaxed);
    }
}

pub(crate) fn prune(world: World<'_>) {
    if !HAS_SESSIONS.load(Ordering::Relaxed) {
        return;
    }
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return;
    };
    let sessions = SESSIONS.lock().ok().map(|sessions| {
        sessions
            .iter()
            .filter_map(|(&key, s)| (key.0 == world.id()).then_some((key, s.id)))
            .collect::<Vec<_>>()
    });
    // No session lock is held across a native query or callback.
    for (key, id) in sessions.into_iter().flatten() {
        if !api.menus.is_open(world, menu, id) {
            retire(key, id);
        }
    }
}

fn natural(raw: &[u8], count: u32) -> Option<u32> {
    let item = crate::inventory::decode_stack(raw)?;
    if !crate::filters::item_id(&item)?.starts_with("minecraft:") {
        return None;
    }
    // Do not extend the initial finite-seed route to portable contents,
    // model/stack-limit overrides, or an embedded mod archive identity.
    if let Some(value) = item.get("components") {
        let Value::Compound(components) = value else {
            return None;
        };
        if components.keys().any(|key| key != "minecraft:custom_data") {
            return None;
        }
        if let Some(value) = components.get("minecraft:custom_data") {
            let Value::Compound(data) = value else {
                return None;
            };
            if data.keys().any(|key| key.starts_with("moddedmc:")) {
                return None;
            }
        }
    }
    let max = API.get()?.stacks.info(raw)?.max_count;
    ((2..=64).contains(&max) && (1..=max).contains(&count)).then_some(max)
}

fn eligible(
    storage: &Storage,
    inventory: &Inventory,
) -> Option<(pages::Page, Vec<Option<Compound>>)> {
    let data = inventory.entity_data();
    if storage.family != Family::Barrel
        || storage.is_limited()
        || crate::packing::is_packed(data)
        || crate::linked_storage::is_marked(data)
        || crate::linked_storage::belongs_to_pair(data)
        || crate::linked_storage::is_pair_primary(data)
        || crate::compression::has_mode(data)
        || crate::locking::is_locked(data)
        || crate::memory::configured(data)
        || !inventory.occupied().all(|slot| {
            inventory
                .preview(slot as usize)
                .is_some_and(|(count, template)| natural(&template, count).is_some())
        })
    {
        return None;
    }
    let count = upgrade_slots::count(storage, data);
    let page = pages::Page::new(inventory.capacity(), count, true, 0)?;
    if page.item_count() != inventory.capacity() {
        return None;
    }
    Some((page, stack_upgrades::movable_slots(data, count)?))
}

fn active(
    storage: &Storage,
    inventory: &Inventory,
) -> Option<(pages::Page, usize, Vec<Option<Compound>>)> {
    let (page, upgrades) = eligible(storage, inventory)?;
    let mut installed = upgrades
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| stack.as_ref().map(|stack| (slot, stack)));
    let (slot, wrapper) = installed.next()?;
    if !paid_upgrade(wrapper) || installed.next().is_some() {
        return None;
    }
    Some((page, slot, upgrades))
}

pub(crate) fn comparator(storage: &Storage, inventory: &Inventory) -> Option<u8> {
    active(storage, inventory)?;
    // Each occupied Infinity slot has maximum count and maximum capacity
    // in the original comparator fraction, while its physical seed is finite.
    Some(crate::inventory::signal(
        inventory.occupied().count() as f64,
        inventory.capacity(),
    ))
}

pub(crate) fn use_storage(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if has_bytes(&snapshot.nbt) {
        if !event.main_hand {
            return Some(BlockUseResult::Fail);
        }
        if event.with_item {
            // The item-use hook runs even with an empty main hand. Only that
            // physical empty hand may proceed to the default block-use hook.
            return Some(if event.stack.count() == 0 {
                BlockUseResult::TryEmptyHand
            } else {
                BlockUseResult::Fail
            });
        }
        let opened = event
            .player
            .and_then(|actor| actor.as_player())
            .is_some_and(|player| open(event.world, &player, event.position).is_some());
        return Some(if opened {
            BlockUseResult::Consume
        } else {
            BlockUseResult::Fail
        });
    }
    if !event.with_item || !event.main_hand {
        return None;
    }
    let hand = event.stack.read()?;
    let wrapper = crate::inventory::decode_stack(&hand)?;
    if !is_upgrade(&wrapper) {
        return None;
    }
    let install = || {
        // Older Hosts keep their ordinary Storage behavior. Only admit
        // this new paid wrapper when all existing result authorities are present.
        multi_entity_cas::require_menu().ok()?;
        inventory_menu::require_result_actions().ok()?;
        inventory_menu::require_hotbar_actions().ok()?;
        inventory_menu::require_cursor().ok()?;
        player_transactions::require_archive_transfers().ok()?;
        let actor = event.player?;
        if moddedmc_api::mobs::require().ok()?.game_mode(actor)? != 0
            || event.face != crate::limited::Direction::read(event.state)?.front
            || snapshot.state != event.state
            || !paid_upgrade(&wrapper)
        {
            return None;
        }
        let mut inventory = Inventory::read_storage(&snapshot.nbt, storage)?;
        let (_, mut upgrades) = eligible(storage, &inventory)?;
        if upgrades.iter().any(Option::is_some) {
            return None;
        }
        *upgrades.first_mut()? = Some(wrapper);
        stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
        event
            .compare_hand_block(&hand, &[], snapshot, &inventory.encode()?)
            .then_some(())
    };
    Some(if install().is_some() {
        event.world.update_comparator_output(event.position);
        crate::upgrade_visual::refresh(event.world, event.position);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn open(world: World<'_>, player: &Player<'_>, position: Pos) -> Option<()> {
    let key = owner(world, player)?;
    if !within_storage_reach(player, position) {
        return None;
    }
    let snapshot = world.entity_snapshot(position)?;
    let storage = crate::blocks::storage(snapshot.state)?;
    let inventory = Inventory::read_storage(&snapshot.nbt, storage)?;
    let (page, wrapper, upgrades) = active(storage, &inventory)?;
    let seq = NEXT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
            (next < NEXT_LIMIT).then_some(next + 1)
        })
        .ok()?;
    let id = seq * pages::ID_STRIDE + OFFSET;
    let slots = page.menu_slots();
    let wrapper_slot = inventory.capacity() + wrapper;
    let mut stacks = inventory.page_stacks(0..inventory.capacity())?;
    for bytes in stacks.iter_mut().flatten() {
        let stack = crate::inventory::decode_stack(bytes)?;
        let Some(Value::Int(count)) = stack.get("count") else {
            return None;
        };
        let max = natural(bytes, u32::try_from(*count).ok()?)?;
        *bytes = crate::limited::remainder(bytes, i32::try_from(max).ok()?)?;
    }
    stacks.resize_with(slots, || None);
    *stacks.get_mut(wrapper_slot)? =
        Some(fastnbt::to_bytes(upgrades.get(wrapper)?.as_ref()?).ok()?);
    let controls: Vec<_> = (0..inventory.capacity())
        .chain(std::iter::once(wrapper_slot))
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect();
    let mask = controls
        .iter()
        .fold(0, |mask, control| mask | (1u64 << control.slot));
    let access = vec![
        Access {
            take: false,
            insert: false
        };
        slots
    ];
    let context = context(id);
    let api = API.get()?;
    let &menu = MENU.get()?;
    {
        let mut sessions = SESSIONS.lock().ok()?;
        sessions.insert(
            key,
            Session {
                id,
                position,
                snapshot,
            },
        );
        HAS_SESSIONS.store(true, Ordering::Relaxed);
    }
    let opened = api.menus.open(
        player,
        menu,
        id,
        "Survival Infinity Upgrade",
        ManagedSlots {
            world,
            access: &access,
            controls: &controls,
            context: &context,
        },
        || Some(stacks),
    ) && inventory_menu::require_result_actions()
        .is_ok_and(|actions| actions.allow(player, menu, id, mask))
        && inventory_menu::require_hotbar_actions()
            .is_ok_and(|actions| actions.allow(player, menu, id, mask));
    if opened {
        Some(())
    } else {
        retire(key, id);
        None
    }
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    if !is_view(event.inventory) || event.context != context(event.inventory).as_slice() {
        return false;
    }
    let Some((_, session)) = session(event.world, &event.player, event.inventory) else {
        return false;
    };
    event
        .world
        .entity_snapshot(session.position)
        .is_some_and(|current| same(&current, &session.snapshot))
}

/// Deferred registered result actions only: actual primary cursor, or
/// opted-in native number key. No shift, offhand, legacy routes or fallback.
pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    actor: Entity<'_>,
    id: u64,
    tag: u64,
    quick: bool,
    hotbar: Option<(u8, &[u8])>,
) -> Option<()> {
    if quick || hotbar.is_some_and(|(slot, _)| slot > 8) {
        return None;
    }
    let (key, session) = session(world, player, id)?;
    let position = session.position;
    let snapshot = world.entity_snapshot(position)?;
    if !same(&snapshot, &session.snapshot) {
        return None;
    }
    let storage = crate::blocks::storage(snapshot.state)?;
    let mut inventory = Inventory::read_storage(&snapshot.nbt, storage)?;
    let (_, wrapper, mut upgrades) = active(storage, &inventory)?;
    let menu = *MENU.get()?;
    let cursor_api = inventory_menu::require_cursor().ok()?;
    let cursor = cursor_api.get(player, menu, id)?;
    let before = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(actor)?;
    if before.cursor != cursor {
        return None;
    }
    if let Some((slot, expected)) = hotbar
        && (!cursor.is_empty() || before.slots.get(usize::from(slot))?.as_slice() != expected)
    {
        return None;
    }
    let source = hotbar.map_or(cursor.as_slice(), |(_, expected)| expected);
    let slot = usize::try_from(tag).ok()?;
    let (after, changed) = if slot < inventory.capacity() {
        if let Some((count, template)) = inventory.preview(slot) {
            if !source.is_empty() {
                return None;
            }
            let max = natural(&template, count)?;
            (
                crate::limited::remainder(&template, i32::try_from(max).ok()?)?,
                false,
            )
        } else {
            let item = crate::inventory::decode_stack(source)?;
            let Some(Value::Int(count)) = item.get("count") else {
                return None;
            };
            let max = natural(source, u32::try_from(*count).ok()?)?;
            if inventory.insert_slot(slot, source, max, false)? != 0 {
                return None;
            }
            (Vec::new(), true)
        }
    } else if slot == inventory.capacity() + wrapper && source.is_empty() {
        let raw = fastnbt::to_bytes(&upgrades.get_mut(wrapper)?.take()?).ok()?;
        stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
        (raw, true)
    } else {
        return None;
    };
    let changed_cell = if changed {
        Some(inventory.encode()?)
    } else {
        None
    };
    let cells = [Participant {
        position,
        expected: &snapshot,
        // The untouched physical seed is still an exact native cell guard.
        replacement: changed_cell.as_deref().unwrap_or(&snapshot.nbt),
    }];
    let selected = before.slots.get(usize::from(before.selected))?;
    let mut slots = vec![SlotEdit {
        slot: u32::from(before.selected),
        expected: selected,
        replacement: selected,
    }];
    if let Some((slot, expected)) = hotbar {
        let payer = SlotEdit {
            slot: u32::from(slot),
            expected,
            replacement: &after,
        };
        if slot == before.selected {
            slots[0] = payer;
        } else {
            slots.push(payer);
        }
    }
    let committed = multi_entity_cas::require_menu().ok()?.compare(
        world,
        actor,
        MenuEdit {
            menu: (menu, id),
            selected: before.selected,
            cursor: StackEdit {
                expected: &cursor,
                replacement: if hotbar.is_some() { &cursor } else { &after },
            },
            slots: &slots,
            cells: &cells,
            archive: None,
            drops: &[],
        },
    );
    if !committed {
        return None;
    }
    if changed {
        world.update_comparator_output(position);
        crate::upgrade_visual::refresh(world, position);
        // Only reopen the same current registered view with an empty cursor.
        // A retained native cursor is recovered by the normal close path.
        if cursor_api
            .get(player, menu, id)
            .is_some_and(|value| value.is_empty())
        {
            let Some(current) = world.entity_snapshot(position) else {
                retire(key, id);
                return Some(());
            };
            if has_bytes(&current.nbt) {
                let _ = open(world, player, position);
            } else if let Some(container) =
                crate::double_chests::Container::from_snapshot(world, position, current)
                && let Some(page) = container.page(0)
            {
                let _ = crate::open_view(world, player, page, &container);
            }
        }
        retire(key, id);
    }
    Some(())
}
