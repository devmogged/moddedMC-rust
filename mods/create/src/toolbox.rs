//! Toolbox block states and compartment layout from Create 6.0.10.
use moddedmc_api::{
    InterfaceUnavailable, Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, EntitySnapshot, Placement, ShapeBox, State, World,
    },
    entities::Entity,
    interaction::{
        BlockAttackStart, BlockUseResult, PlayerDestroyed, PlayerWillDestroy, UseBlock, UseOnBlock,
        UseResult,
    },
    inventory_menu::{Access, ManagedChange, ManagedSlots, Validity},
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use crate::{CONTENT, DIRECTIONS, StateIds};

const MENU_SLOTS: usize = 36;
const RESTOCK_RANGE: f64 = 10.0;
const PREFIX: &str = "create:toolbox_equip/";
const DISPOSE_ALL: usize = 18 + COMPARTMENTS;
static SAVED: OnceLock<(SavedData, Key)> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static BINDINGS: LazyLock<Mutex<HashMap<usize, Vec<Binding>>>> = LazyLock::new(Mutex::default);
static EMPTY_WORLDS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

fn is_known_empty_world(id: usize) -> bool {
    id != 0
        && EMPTY_WORLDS
            .iter()
            .any(|slot| slot.load(Ordering::Acquire) == id)
}

fn mark_empty_world(id: usize) {
    if id == 0
        || EMPTY_WORLDS
            .iter()
            .any(|slot| slot.load(Ordering::Relaxed) == id)
    {
        return;
    }
    if let Some(slot) = EMPTY_WORLDS
        .iter()
        .find(|slot| slot.load(Ordering::Relaxed) == 0)
    {
        slot.store(id, Ordering::Release);
    } else {
        EMPTY_WORLDS[id % EMPTY_WORLDS.len()].store(id, Ordering::Release);
    }
}

fn clear_empty_world(id: usize) {
    if id == 0 {
        return;
    }
    for slot in &EMPTY_WORLDS {
        if slot.load(Ordering::Relaxed) == id {
            slot.store(0, Ordering::Release);
        }
    }
}
static NONCE: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<[i32; 4], EquipSession>>> = LazyLock::new(Mutex::default);
const PORTABLE_KEY: &str = "create:toolbox_inventory";
type PendingKey = (usize, i32, Pos);
struct PendingItem {
    item: Stack,
    expires: u64,
    refund: bool,
}
static PLACING: LazyLock<Mutex<HashMap<PendingKey, PendingItem>>> = LazyLock::new(Mutex::default);
static BREAKING: LazyLock<Mutex<HashMap<PendingKey, PendingItem>>> = LazyLock::new(Mutex::default);

fn remember_item(
    map: &Mutex<HashMap<PendingKey, PendingItem>>,
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    item: Stack,
    refund: bool,
) {
    let now = moddedmc_api::tick_count();
    let mut pending = map.lock().unwrap_or_else(PoisonError::into_inner);
    pending.retain(|_, entry| entry.expires > now);
    pending.insert(
        (world.id(), player.id(), pos),
        PendingItem {
            item,
            expires: now.saturating_add(4),
            refund,
        },
    );
}
fn take_item(
    map: &Mutex<HashMap<PendingKey, PendingItem>>,
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
) -> Option<PendingItem> {
    let item = map
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), player.id(), pos))?;
    (item.expires > moddedmc_api::tick_count()).then_some(item)
}

fn unique_id(world: World<'_>, pos: Pos, incarnation: u64) -> Stack {
    use std::hash::{BuildHasher, RandomState};
    let random = RandomState::new();
    let a = random.hash_one((world.id(), pos.x, pos.y, pos.z, incarnation, 0u8));
    let b = random.hash_one((world.id(), pos.x, pos.y, pos.z, incarnation, 1u8));
    let mut words = [(a >> 32) as i32, a as i32, (b >> 32) as i32, b as i32];
    words[1] = (words[1] & !0xf000) | 0x4000;
    words[2] = ((words[2] as u32 & 0x3fff_ffff) | 0x8000_0000) as i32;
    Stack::IntArray(fastnbt::IntArray::new(words.to_vec()))
}

fn valid_uuid(value: &Stack) -> bool {
    matches!(value,Stack::IntArray(words) if words.len()==4)
}

fn portable_item(world: World<'_>, pos: Pos, before: &EntitySnapshot) -> Option<Stack> {
    let block = crate::states()?.by_id.get(&before.state)?.block;
    if !blocks().any(|id| id == block) {
        return None;
    }
    let tag: HashMap<String, Stack> = fastnbt::from_bytes(&before.nbt).ok()?;
    let inv = Inventory::load(&tag)?;
    let mut item = fastnbt::nbt!({"id":block,"count":1i32});
    let payload = crate::filtering::settings_mut(&mut item, PORTABLE_KEY)?;
    inv.save(payload);
    payload.insert(
        "UniqueId".into(),
        tag.get("UniqueId")
            .filter(|v| valid_uuid(v))
            .cloned()
            .unwrap_or_else(|| unique_id(world, pos, before.incarnation)),
    );
    if let Stack::Compound(stack) = &mut item {
        crate::release_block_components::PLAN.collect(block, &tag, stack);
    }
    Some(item)
}

pub(crate) fn use_on_block(ctx: &mut UseOnBlock<'_>, states: &StateIds) -> Option<UseResult> {
    if !blocks().any(|id| id == ctx.item) {
        return None;
    }
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return Some(UseResult::Fail);
    };
    if ctx.face >= 6 {
        return Some(UseResult::Fail);
    }
    let Some(item) = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Stack>(&bytes).ok())
    else {
        return Some(UseResult::Fail);
    };
    if crate::filtering::settings(&item, PORTABLE_KEY)
        .is_some_and(|payload| Inventory::load(payload).is_none())
    {
        return Some(UseResult::Fail);
    }
    let pos = if states
        .replaceable
        .contains(&crate::belt_tunnel::read(ctx.world, ctx.position))
    {
        ctx.position
    } else {
        crate::belt_tunnel::shift(ctx.position, ctx.face)
    };
    remember_item(
        &PLACING,
        ctx.world,
        player,
        pos,
        crate::belt_inventory::with_count(&item, 1),
        !ctx.creative,
    );
    Some(UseResult::Pass)
}

pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos) {
    let Some(before) = world.entity_snapshot(pos).filter(|s| is_toolbox(s.state)) else {
        return;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<HashMap<String, Stack>>(&before.nbt) else {
        return;
    };
    let Some(PendingItem { item, refund, .. }) = take_item(&PLACING, world, player, pos) else {
        return;
    };
    if crate::states()
        .and_then(|states| states.by_id.get(&before.state))
        .map(|state| state.block)
        != crate::processing_recipes::item_id(&item)
    {
        return;
    }
    if let Some(payload) = crate::filtering::settings(&item, PORTABLE_KEY) {
        if let Some(inv) = Inventory::load(payload) {
            inv.save(&mut tag);
        }
        if let Some(id) = payload.get("UniqueId").filter(|v| valid_uuid(v)) {
            tag.insert("UniqueId".into(), id.clone());
        }
    }
    if let (Some(block), Some(stack)) = (
        crate::processing_recipes::item_id(&item),
        crate::filtering::compound(&item),
    ) {
        crate::release_block_components::PLAN.place(block, stack, &mut tag);
    }
    tag.entry("UniqueId".into())
        .or_insert_with(|| unique_id(world, pos, before.incarnation));
    let installed =
        fastnbt::to_bytes(&tag).is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes));
    if installed {
        world.update_comparator_output(pos);
    }
    if !installed
        && let Some(destination) = CONTENT.get().and_then(|c| {
            c.state(
                if c.describe_state(before.state)
                    .is_some_and(|s| s.contains("waterlogged=true"))
                {
                    "minecraft:water"
                } else {
                    "minecraft:air"
                },
            )
        })
        && world.compare_replace_entity(pos, &before, destination, None)
        && refund
        && let (Some(api), Ok(bytes)) = (crate::INTERACTION.get(), fastnbt::to_bytes(&item))
    {
        api.give(player, &bytes);
    }
}

/// Create's ToolboxBlock.attack calls unequipTracked before it snapshots inventory
/// or destroys the block. Keep all slot and cell edits guarded by the existing transaction.
pub(crate) fn attack_start(ctx: &BlockAttackStart<'_>) -> bool {
    if !is_toolbox(ctx.state) {
        return false;
    }
    // Do not return anyone's linked items on a denied or distant attack.
    if ctx.face >= 6
        || !ctx.player.may_build()
        || !crate::CONTAINERS.get().is_some_and(|containers| {
            containers.player_may_access(ctx.world, ctx.player, ctx.position)
        })
    {
        return true;
    }
    let (Ok(removal), Ok(output)) = (
        moddedmc_api::multi_entity_cas::require_player_removal(),
        moddedmc_api::multi_entity_cas::require_player_output(),
    ) else {
        return false; // older hosts keep normal timed mining
    };
    // The release sets no item in the inventory until the actual block is gone.
    // Commit that decision with the exact slot (or durable full-inventory drop).
    let pickup = || {
        if !return_bindings(ctx.world, ctx.player, ctx.position) {
            return None;
        }
        let before = ctx
            .world
            .entity_snapshot(ctx.position)
            .filter(|b| b.state == ctx.state)?;
        let item = fastnbt::to_bytes(&portable_item(ctx.world, ctx.position, &before)?).ok()?;
        let content = CONTENT.get()?;
        let state = content.describe_state(before.state)?;
        let waterlogged = state
            .trim_end_matches(']')
            .split(['[', ','])
            .any(|v| v == "waterlogged=true");
        let cell = [moddedmc_api::block_output::CellEdit {
            position: ctx.position,
            state: before.state,
            incarnation: before.incarnation,
            expected: Some(&before.nbt),
            replacement_state: content.state(if waterlogged {
                "minecraft:water"
            } else {
                "minecraft:air"
            })?,
            replacement: None,
        }];
        if let Some(slot) = (0..36).find(|slot| {
            ctx.player
                .player_inventory_stack(*slot)
                .is_none_or(|s| s.is_empty())
        }) {
            removal
                .remove(
                    ctx.world,
                    ctx.player,
                    &[SlotEdit {
                        slot,
                        expected: &[],
                        replacement: &item,
                    }],
                    &cell,
                )
                .then_some(())
        } else {
            // Drop at the player only if *all* physical inventory slots still
            // contain these exact stacks at the decision, not on a stale capacity scan.
            let stacks: Vec<_> = (0..36)
                .map(|slot| {
                    ctx.player
                        .player_inventory_stack(slot)
                        .filter(|stack| !stack.is_empty())
                })
                .collect::<Option<_>>()?;
            let guards: Vec<_> = stacks
                .iter()
                .enumerate()
                .map(|(slot, stack)| SlotEdit {
                    slot: slot as u32,
                    expected: stack,
                    replacement: stack,
                })
                .collect();
            output
                .compare(ctx.world, ctx.player, &guards, &cell, &[&item])
                .then_some(())
        }
    };
    if pickup().is_some() {
        let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut all) = bindings(&mut cache, ctx.world) {
            let n = all.len();
            all.retain(|b| {
                ctx.world.dimension_id() != Some(b.dimension.as_str())
                    || b.position != [ctx.position.x, ctx.position.y, ctx.position.z]
            });
            if all.len() != n {
                save_bindings(&mut cache, ctx.world, &all);
            }
        }
        ctx.world.update_comparator_output(ctx.position);
    }
    // Includes refusal: never follow a failed paid removal with vanilla drops.
    true
}

fn return_bindings(world: World<'_>, actor: Entity<'_>, pos: Pos) -> bool {
    let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut all) = bindings(&mut cache, world) else {
        return false;
    };
    let dimension = world.dimension_id();
    let matches = |b: &Binding| {
        dimension == Some(b.dimension.as_str()) && b.position == [pos.x, pos.y, pos.z]
    };
    if !all.iter().any(matches) {
        return true;
    }
    let original = all.len();
    // Process the event actor directly; other tracked players may be connected
    // or elsewhere. Never discard a live binding after a rejected paired edit.
    let mut ok = true;
    let mut release = |entity: Entity<'_>| {
        let Some(uuid) = crate::logistics_network::player_uuid(entity) else {
            return;
        };
        all.retain(|b| {
            if !matches(b) || b.player != uuid {
                return true;
            }
            let returned = return_bound(world, entity, b);
            ok &= returned;
            !returned
        });
    };
    release(actor);
    if let Some(api) = crate::ENTITIES.get() {
        for id in api.players(world) {
            if id != actor.id() {
                api.with_entity(world, id, &mut release);
            }
        }
    }
    if all.len() != original {
        ok &= save_bindings(&mut cache, world, &all);
    }
    ok
}

pub(crate) fn player_will_destroy(ctx: &PlayerWillDestroy<'_>) {
    if !is_toolbox(ctx.state) || ctx.creative {
        return;
    }
    let Some(player) = ctx.player else {
        return;
    };
    return_bindings(ctx.world, player, ctx.position);
    if let Some(item) = ctx
        .world
        .entity_snapshot(ctx.position)
        .and_then(|before| portable_item(ctx.world, ctx.position, &before))
    {
        remember_item(&BREAKING, ctx.world, player, ctx.position, item, false);
    }
}

pub(crate) fn player_destroyed(ctx: &PlayerDestroyed<'_>) {
    if ctx.creative || !is_toolbox(ctx.state) {
        return;
    }
    let Some(player) = ctx.player else {
        return;
    };
    let Some(PendingItem { item, .. }) = take_item(&BREAKING, ctx.world, player, ctx.position)
    else {
        return;
    };
    if let Ok(bytes) = fastnbt::to_bytes(&item)
        && !crate::INTERACTION
            .get()
            .is_some_and(|api| api.give(player, &bytes))
        && let Some(stacks) = crate::STACKS.get()
    {
        stacks.spawn(
            ctx.world,
            [ctx.position.x, ctx.position.y, ctx.position.z].map(|v| f64::from(v) + 0.5),
            [0., 0.125, 0.],
            &bytes,
        );
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Binding {
    player: [i32; 4],
    hotbar: u32,
    dimension: String,
    position: [i32; 3],
    compartment: usize,
}
#[derive(Clone)]
struct EquipSession {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    hotbar: u32,
    expires: u64,
}
pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::inventory_menu::require_before_slots()?;
    let _ = TRANSACTIONS.set(player_transactions::require()?);
    Ok(())
}
fn cached_bindings<'a>(
    cache: &'a mut HashMap<usize, Vec<Binding>>,
    world: World<'_>,
) -> Option<&'a Vec<Binding>> {
    use std::collections::hash_map::Entry;
    match cache.entry(world.id()) {
        Entry::Occupied(entry) => Some(entry.into_mut()),
        Entry::Vacant(entry) => {
            let &(api, key) = SAVED.get()?;
            let loaded = match api.read(&world, key) {
                Some(bytes) => serde_json::from_slice(&bytes).ok()?,
                None => Vec::new(),
            };
            Some(entry.insert(loaded))
        }
    }
}
fn bindings(cache: &mut HashMap<usize, Vec<Binding>>, world: World<'_>) -> Option<Vec<Binding>> {
    cached_bindings(cache, world).cloned()
}
fn save_bindings(
    cache: &mut HashMap<usize, Vec<Binding>>,
    world: World<'_>,
    bindings: &[Binding],
) -> bool {
    let saved = SAVED.get().is_some_and(|(api, key)| {
        serde_json::to_vec(bindings).is_ok_and(|bytes| api.write(&world, *key, &bytes))
    });
    if saved {
        if bindings.is_empty() {
            mark_empty_world(world.id());
        } else {
            clear_empty_world(world.id());
        }
        cache.insert(world.id(), bindings.to_vec());
    }
    saved
}
fn within_range(player: Entity<'_>, pos: Pos) -> bool {
    player.view().is_some_and(|view| {
        let [x, y, z] = view.position;
        (x - f64::from(pos.x) - 0.5).powi(2)
            + (y - f64::from(pos.y)).powi(2)
            + (z - f64::from(pos.z) - 0.5).powi(2)
            < RESTOCK_RANGE.powi(2)
    })
}
fn open_equip(world: World<'_>, entity: Entity<'_>, pos: Pos) -> Option<()> {
    let player = entity.as_player()?;
    let uuid = crate::logistics_network::player_uuid(entity)?;
    let hotbar = entity.player_selected_slot().filter(|slot| *slot < 9)?;
    let before = world.entity_snapshot(pos)?;
    if !is_toolbox(before.state) || !within_range(entity, pos) {
        return None;
    }
    let inventory = Inventory::load(&fastnbt::from_bytes(&before.nbt).ok()?)?;
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > now);
    let session = EquipSession {
        nonce,
        dimension: world.dimension_id()?.into(),
        pos,
        incarnation: before.incarnation,
        hotbar,
        expires: now.saturating_add(1200),
    };
    sessions.insert(uuid, session.clone());
    drop(sessions);
    show_equip(&player, &session, &inventory);
    Some(())
}

fn show_equip(player: &Player<'_>, session: &EquipSession, inventory: &Inventory) {
    let EquipSession { nonce, hotbar, .. } = *session;
    let mut buttons: Vec<_> = inventory
        .filters
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let id = crate::processing_recipes::item_id(item.as_ref()?)?;
            Some(MenuButton {
                label: format!("Equip compartment {} - {id}", i + 1),
                tooltip: format!("Restock hotbar slot {}", hotbar + 1),
                action: format!("{PREFIX}{nonce}/{i}"),
            })
        })
        .collect();
    buttons.push(MenuButton {
        label: "Disconnect hotbar slot".into(),
        tooltip: "Stop automatic replenishment".into(),
        action: format!("{PREFIX}{nonce}/8"),
    });
    buttons.push(MenuButton {
        label: "Deposit all matching items".into(),
        tooltip: "Disconnect this toolbox and return matching inventory items".into(),
        action: format!("{PREFIX}{nonce}/{DISPOSE_ALL}"),
    });
    for (i, filter) in inventory.filters.iter().enumerate() {
        if filter.is_some() && inventory.compartment_empty(i) {
            buttons.push(MenuButton {
                label: format!("Clear empty compartment {}", i + 1),
                tooltip: "Remove the filter without moving any items".into(),
                action: format!("{PREFIX}{nonce}/{}", 18 + i),
            });
        }
    }
    // Stock clients cannot open the release radial menu with a keybind. Let a
    // player opening this menu with an empty hand target any hotbar slot.
    for slot in 0..9 {
        if slot != hotbar {
            buttons.push(MenuButton {
                label: format!("Choose hotbar slot {}", slot + 1),
                tooltip: "Select a different slot to equip or disconnect".into(),
                action: format!("{PREFIX}{nonce}/{}", 9 + slot),
            });
        }
    }
    player.show_menu(&Menu {
        title: "Toolbox Equip".into(),
        body: format!("Selected hotbar slot {}", hotbar + 1),
        buttons,
    });
}
pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, compartment)) = action
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('/'))
        .and_then(|(n, c)| Some((n.parse::<u64>().ok()?, c.parse::<usize>().ok()?)))
    else {
        return;
    };
    if compartment > DISPOSE_ALL {
        return;
    }
    player.with_entity_context(|world, entity| {
        let Some(uuid) = crate::logistics_network::player_uuid(entity) else {
            return;
        };
        let mut session = {
            let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
            if !sessions
                .get(&uuid)
                .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
            {
                return;
            }
            let Some(session) = sessions.remove(&uuid) else {
                return;
            };
            session
        };
        if world.dimension_id() != Some(session.dimension.as_str())
            || !within_range(entity, session.pos)
        {
            return;
        }
        let Some(before) = world
            .entity_snapshot(session.pos)
            .filter(|s| s.incarnation == session.incarnation && is_toolbox(s.state))
        else {
            return;
        };
        let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
            return;
        };
        let Some(mut inventory) = Inventory::load(&tag) else {
            return;
        };
        if compartment == DISPOSE_ALL {
            player.action_bar(if dispose_all(world, entity, &session, uuid) {
                "Matching items deposited"
            } else {
                "Toolbox changed; retry the operation"
            });
            return;
        }
        if compartment >= 18 {
            let compartment = compartment - 18;
            if !entity.may_build()
                || !inventory.compartment_empty(compartment)
                || inventory.filters[compartment].is_none()
            {
                return;
            }
            let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(mut all) = bindings(&mut cache, world) else {
                return;
            };
            inventory.filters[compartment] = None;
            inventory.save(&mut tag);
            if mutate(world, session.pos, &before, &inventory, &tag) {
                all.retain(|b| {
                    b.dimension != session.dimension
                        || b.position != [session.pos.x, session.pos.y, session.pos.z]
                        || b.compartment != compartment
                });
                save_bindings(&mut cache, world, &all);
                player.action_bar("Toolbox compartment filter cleared");
            }
            return;
        }
        if compartment >= 9 {
            session.hotbar = (compartment - 9) as u32;
            session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
            SESSIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(uuid, session.clone());
            show_equip(player, &session, &inventory);
            return;
        }
        if compartment < COMPARTMENTS && inventory.filters[compartment].is_none() {
            return;
        }
        let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut all) = bindings(&mut cache, world) else {
            return;
        };
        let matches = |b: &Binding| {
            b.player == uuid
                && (b.hotbar == session.hotbar
                    || (b.dimension == session.dimension
                        && b.position == [session.pos.x, session.pos.y, session.pos.z]
                        && b.compartment == compartment))
        };
        for old in all.iter().filter(|b| matches(b)) {
            if !return_bound(world, entity, old) {
                player.action_bar("Toolbox changed; retry the operation");
                return;
            }
        }
        all.retain(|b| !matches(b));
        if compartment < COMPARTMENTS {
            if relocate(world, entity, session.pos, session.hotbar, compartment) != Some(true) {
                save_bindings(&mut cache, world, &all);
                player.action_bar("Not enough room to equip this compartment");
                return;
            }
            all.push(Binding {
                player: uuid,
                hotbar: session.hotbar,
                dimension: session.dimension,
                position: [session.pos.x, session.pos.y, session.pos.z],
                compartment,
            });
        }
        if save_bindings(&mut cache, world, &all) {
            player.action_bar(if compartment < COMPARTMENTS {
                "Toolbox equipped"
            } else {
                "Toolbox disconnected"
            });
        }
    });
}
const ACCESS: [Access; MENU_SLOTS] = {
    let mut slots = [Access {
        take: false,
        insert: false,
    }; MENU_SLOTS];
    let mut i = 0;
    while i < SLOTS {
        slots[i] = Access {
            take: true,
            insert: true,
        };
        i += 1;
    }
    slots
};

pub(crate) fn menu_context(ctx: &[u8]) -> bool {
    ctx.len() == 13 && ctx[0] == 71
}

fn menu_pos(ctx: &[u8]) -> Option<moddedmc_api::Pos> {
    if !menu_context(ctx) {
        return None;
    }
    Some(moddedmc_api::Pos {
        x: i32::from_le_bytes(ctx[1..5].try_into().ok()?),
        y: i32::from_le_bytes(ctx[5..9].try_into().ok()?),
        z: i32::from_le_bytes(ctx[9..13].try_into().ok()?),
    })
}

pub(crate) fn menu_valid(v: Validity<'_>) -> bool {
    menu_pos(v.context).is_some_and(|pos| {
        let p = v.player.position();
        let distance = (p.x - f64::from(pos.x) - 0.5).powi(2)
            + (p.y - f64::from(pos.y) - 0.5).powi(2)
            + (p.z - f64::from(pos.z) - 0.5).powi(2);
        let dimension = v.world.dimension_id() == Some(v.player.dimension());
        let identity = v
            .world
            .entity_snapshot(pos)
            .is_some_and(|s| is_toolbox(s.state) && s.incarnation == v.inventory);
        distance <= 64. && dimension && identity
    })
}

pub(crate) fn menu_accepts(ctx: &[u8], slot: u8, bytes: &[u8]) -> bool {
    menu_context(ctx)
        && usize::from(slot) < SLOTS
        && fastnbt::from_bytes::<Stack>(bytes)
            .ok()
            .is_some_and(|item| containable(&item))
}

pub(crate) fn menu_changed(mut event: ManagedChange<'_>) {
    let Some(pos) = menu_pos(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    if !is_toolbox(before.state)
        || before.incarnation != event.change.inventory
        || event.change.overflow().len() != 0
    {
        return;
    }
    let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
        return;
    };
    let Some(mut inv) = Inventory::load(&tag) else {
        return;
    };
    if !event
        .change
        .before_slots()
        .is_some_and(|slots| inv.matches_menu_preimage(slots))
    {
        return;
    }
    let Some(slots) = event
        .change
        .slots()
        .map(|s| {
            s.map_or(Some(None), |b| {
                Some(Some(fastnbt::from_bytes::<Stack>(b).ok()?))
            })
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    if slots.len() != MENU_SLOTS || slots[SLOTS..].iter().any(Option::is_some) {
        return;
    }
    for (i, item) in slots[..SLOTS].iter().enumerate() {
        if let Some(item) = item {
            if !inv.accepts(i, item) {
                return;
            }
            inv.filters[i / STACKS_PER_COMPARTMENT]
                .get_or_insert_with(|| crate::belt_inventory::with_count(item, 1));
        }
    }
    inv.items.clone_from_slice(&slots[..SLOTS]);
    inv.save(&mut tag);
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return;
    };
    if event.commit_external(|| world.compare_entity(pos, &before, &bytes)) {
        world.update_comparator_output(pos);
    }
}

pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !is_toolbox(ctx.state) || !ctx.main_hand {
        return None;
    }
    if ctx.sneaking {
        if ctx.stack.count() != 0 {
            return None;
        }
        return Some(
            if ctx
                .player
                .and_then(|player| open_equip(ctx.world, player, ctx.position))
                .is_some()
            {
                BlockUseResult::Success
            } else {
                BlockUseResult::Fail
            },
        );
    }
    let Some(player) = ctx.player.and_then(|e| e.as_player()) else {
        return Some(BlockUseResult::Fail);
    };
    let dye = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Stack>(&bytes).ok())
        .and_then(|stack| {
            let color = crate::processing_recipes::item_id(&stack)?
                .strip_prefix("minecraft:")?
                .strip_suffix("_dye")?;
            COLORS.iter().copied().find(|candidate| *candidate == color)
        });
    if let Some(color) = dye {
        let content = *CONTENT.get()?;
        let description = content.describe_state(ctx.state)?;
        let (block, properties) = description.split_once('[')?;
        if block != id(color) {
            let target = content.state(&format!("{}[{properties}", id(color)))?;
            let Some(before) = ctx.world.entity_snapshot(ctx.position) else {
                return Some(BlockUseResult::Fail);
            };
            let Ok(mut saved) =
                fastnbt::from_bytes::<std::collections::HashMap<String, Stack>>(&before.nbt)
            else {
                return Some(BlockUseResult::Fail);
            };
            saved.insert("id".into(), Stack::String(id(color).into()));
            let Ok(replacement) = fastnbt::to_bytes(&saved) else {
                return Some(BlockUseResult::Fail);
            };
            // The release changes color without consuming the dye or clearing the inventory.
            return Some(
                if before.state == ctx.state
                    && ctx.world.compare_replace_entity(
                        ctx.position,
                        &before,
                        target,
                        Some(&replacement),
                    )
                {
                    BlockUseResult::Success
                } else {
                    BlockUseResult::Fail
                },
            );
        }
    }
    let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
        return Some(BlockUseResult::Fail);
    };
    let world = ctx.world;
    let pos = ctx.position;
    let Some(before) = world.entity_snapshot(pos) else {
        return Some(BlockUseResult::Fail);
    };
    let mut context = vec![71];
    for v in [pos.x, pos.y, pos.z] {
        context.extend(v.to_le_bytes());
    }
    // This reports whether a live native view was observed before opening,
    // not whether an unobserved earlier lid had finished closing. The client
    // may reuse its own observed pose or start a viewer-local initial pose
    // when no live view was present; unknown active views are not guessed.
    let preview_fresh = menus
        .require_open_view()
        .is_ok()
        .then(|| !menus.is_open(world, kind, before.incarnation));
    let opened = menus.open(
        &player,
        kind,
        before.incarnation,
        "Toolbox",
        ManagedSlots {
            world,
            access: &ACCESS,
            controls: &[],
            context: &context,
        },
        || {
            let latest = world.entity_snapshot(pos)?;
            // NBT compounds have no defined field order. Compare identity and load
            // the latest inventory under the managed view's initialization lock.
            if latest.incarnation != before.incarnation || !is_toolbox(latest.state) {
                return None;
            }
            let tag = fastnbt::from_bytes(&latest.nbt).ok()?;
            let inv = Inventory::load(&tag)?;
            inv.menu_bytes()
        },
    );
    if opened
        && let Ok(screens) = moddedmc_api::native_screen::require()
        && screens.available(&player)
    {
        use crate::release_layouts::{TOOLBOX_PLAYER, TOOLBOX_SLOTS};
        use moddedmc_api::native_screen::{Layout, Role, Slot, State, Texture, TextureRegion};
        // The other 24 physical compartment stacks remain real inventory. Only
        // their eight release-visible fronts belong on the floor Toolbox screen.
        let slots = TOOLBOX_SLOTS.map(|(index, x, y)| Slot {
            index,
            role: Role::Storage,
            x,
            y,
        });
        let view = screens.show_textured(
            &player,
            kind,
            before.incarnation,
            Layout {
                width: 218,
                height: 255,
                inventory: TOOLBOX_PLAYER,
                slots: &slots,
            },
            State::default(),
            Texture {
                resource: "create:textures/gui/moddedmc_toolbox.png",
                width: 218,
                height: 255,
                status_y: 0,
                regions: &[TextureRegion {
                    x: 0,
                    y: 0,
                    u: 0,
                    v: 0,
                    width: 218,
                    height: 255,
                }],
            },
        );
        if let (Some(view), Some(fresh), Some(viewer), Ok(presentation)) = (
            view,
            preview_fresh,
            ctx.player,
            moddedmc_api::block_entity_presentation::require_variants(),
        ) && world.entity_snapshot(pos).is_some_and(|current| {
            current.incarnation == before.incarnation && current.state == before.state
        }) {
            // The Host supplies this live block's actual registered kind.
            // The existing managed view token binds the visual to its own
            // screen, and no payload invents or modifies a filter or item.
            let payload = serde_json::json!({
                "toolbox_screen": view.token().to_string(),
                "fresh": fresh,
                "state": before.state,
            });
            presentation.send(world, pos, viewer, &payload.to_string());
        }
    }
    Some(if opened {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn blocks() -> impl Iterator<Item = &'static str> {
    COLORS.into_iter().map(id)
}

pub(crate) fn capture_mounted(world: World<'_>, pos: Pos) -> Option<HashMap<String, Stack>> {
    let before = world.entity_snapshot(pos)?;
    let mut tag = fastnbt::from_bytes(&before.nbt).ok()?;
    let inv = Inventory::load(&tag)?;
    inv.save(&mut tag);
    tag.entry("UniqueId".into())
        .or_insert_with(|| unique_id(world, pos, before.incarnation));
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    Some(tag)
}

pub(crate) fn insert_mounted(
    tag: &mut HashMap<String, Stack>,
    item: &Stack,
    max: i32,
    mut remaining: i32,
    merge: bool,
) -> i32 {
    let Some(mut inventory) = Inventory::load(tag) else {
        return remaining;
    };
    let before = remaining;
    for slot in 0..SLOTS {
        if inventory.items[slot].is_some() != merge {
            continue;
        }
        remaining -= inventory.insert(
            slot,
            &crate::belt_inventory::with_count(item, remaining),
            max,
        );
        if remaining == 0 {
            break;
        }
    }
    if remaining != before {
        inventory.save(tag);
    }
    remaining
}

pub(crate) fn take_mounted(
    tag: &mut HashMap<String, Stack>,
    slot: usize,
    limit: i32,
    simulate: bool,
    accepts: impl Fn(&Stack) -> bool,
) -> Option<Stack> {
    let mut inventory = Inventory::load(tag)?;
    inventory
        .items
        .get(slot)?
        .as_ref()
        .filter(|item| accepts(item))?;
    let taken = inventory.extract(slot, limit)?;
    if !simulate {
        inventory.save(tag);
    }
    Some(taken)
}

pub(crate) fn mounted_occupied_slots(
    tag: &HashMap<String, Stack>,
    emit: &mut dyn FnMut(usize, &Stack),
) {
    if let Some(inv) = Inventory::load(tag) {
        for (slot, item) in inv.items.iter().enumerate() {
            if let Some(item) = item {
                emit(slot, item);
            }
        }
    }
}

pub(crate) fn is_toolbox(state: u32) -> bool {
    crate::states()
        .and_then(|states| states.by_id.get(&state))
        .is_some_and(|entry| blocks().any(|block| block == entry.block))
}

pub(crate) fn visible_items(world: World<'_>, pos: Pos) -> Option<Vec<Stack>> {
    let before = world.entity_snapshot(pos)?;
    if !is_toolbox(before.state) {
        return None;
    }
    let tag = fastnbt::from_bytes(&before.nbt).ok()?;
    Some(Inventory::load(&tag)?.items.into_iter().flatten().collect())
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos) -> u8 {
    visible_items(world, pos).map_or(0, |items| {
        crate::belt_inventory::inventory_comparator_output(SLOTS, items)
    })
}

fn mutate(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    before: &moddedmc_api::content::EntitySnapshot,
    inv: &Inventory,
    tag: &std::collections::HashMap<String, Stack>,
) -> bool {
    let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
        return false;
    };
    let Some(slots) = inv.menu_bytes() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(tag) else {
        return false;
    };
    let committed = menus.mutate(world, kind, before.incarnation, &ACCESS, &slots, || {
        world.compare_entity(pos, before, &bytes)
    });
    if committed {
        world.update_comparator_output(pos);
    }
    committed
}

type OwnedEdit = (u32, Vec<u8>, Vec<u8>);

fn commit_slots(
    world: World<'_>,
    player: Entity<'_>,
    edits: &[OwnedEdit],
    toolbox: Option<(Pos, &EntitySnapshot, &Inventory, &HashMap<String, Stack>)>,
) -> bool {
    let Some(transactions) = TRANSACTIONS.get() else {
        return false;
    };
    let edits: Vec<_> = edits
        .iter()
        .map(|(slot, before, after)| SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        })
        .collect();
    let Some((pos, before, inv, tag)) = toolbox else {
        return transactions.compare(world, player, &edits, None);
    };
    let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
        return false;
    };
    let Some(slots) = inv.menu_bytes() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(tag) else {
        return false;
    };
    let committed = menus.mutate(world, kind, before.incarnation, &ACCESS, &slots, || {
        transactions.compare(
            world,
            player,
            &edits,
            Some(BlockEntityEdit {
                position: pos,
                expected: before,
                replacement: &bytes,
            }),
        )
    });
    if committed {
        world.update_comparator_output(pos);
    }
    committed
}

fn stack_bytes(item: &Stack, amount: i32) -> Option<Vec<u8>> {
    if amount == 0 {
        Some(Vec::new())
    } else {
        fastnbt::to_bytes(&crate::belt_inventory::with_count(item, amount)).ok()
    }
}

/// Release ToolboxDisposeAllPacket: return all matching main-inventory and
/// hotbar stacks without assigning new compartment filters.
fn dispose_all(
    world: World<'_>,
    player: Entity<'_>,
    session: &EquipSession,
    uuid: [i32; 4],
) -> bool {
    let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut all) = bindings(&mut cache, world) else {
        return false;
    };
    let Some(before) = world.entity_snapshot(session.pos).filter(|snapshot| {
        is_toolbox(snapshot.state) && snapshot.incarnation == session.incarnation
    }) else {
        return false;
    };
    let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
        return false;
    };
    let Some(mut inventory) = Inventory::load(&tag) else {
        return false;
    };
    let Some(stacks) = crate::STACKS.get() else {
        return false;
    };
    let mut edits = Vec::new();
    for slot in 0..36 {
        let Some(bytes) = player.player_inventory_stack(slot) else {
            continue;
        };
        let (Ok(item), Some(info)) = (fastnbt::from_bytes::<Stack>(&bytes), stacks.info(&bytes))
        else {
            return false;
        };
        let count = crate::belt_inventory::count(&item);
        let remaining = inventory.insert_limited(&item, info.max_count as i32);
        if remaining != count {
            let Some(after) = stack_bytes(&item, remaining) else {
                return false;
            };
            edits.push((slot, bytes, after));
        }
    }
    if !edits.is_empty() {
        inventory.save(&mut tag);
        if !commit_slots(
            world,
            player,
            &edits,
            Some((session.pos, &before, &inventory, &tag)),
        ) {
            return false;
        }
    }
    let original = all.len();
    all.retain(|binding| {
        binding.player != uuid
            || binding.dimension != session.dimension
            || binding.position != [session.pos.x, session.pos.y, session.pos.z]
    });
    original == all.len() || save_bindings(&mut cache, world, &all)
}

/// Return a bound stack before disconnecting. The release leaves it alone if
/// the player is out of range, the toolbox is gone or the compartment is full.
fn return_bound(world: World<'_>, player: Entity<'_>, binding: &Binding) -> bool {
    use crate::belt_inventory::count;
    let [x, y, z] = binding.position;
    let pos = Pos { x, y, z };
    if world.dimension_id() != Some(binding.dimension.as_str())
        || !within_range(player, pos)
        || binding.hotbar >= 9
        || binding.compartment >= COMPARTMENTS
    {
        return true;
    }
    let Some(before) = world.entity_snapshot(pos).filter(|s| is_toolbox(s.state)) else {
        return true;
    };
    let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
        return false;
    };
    let Some(mut inv) = Inventory::load(&tag) else {
        return false;
    };
    let Some(held) = player.player_inventory_stack(binding.hotbar) else {
        return true;
    };
    let Ok(mut item) = fastnbt::from_bytes::<Stack>(&held) else {
        return false;
    };
    let Some(max) = crate::STACKS
        .get()
        .and_then(|s| s.info(&held))
        .map(|i| i.max_count as i32)
    else {
        return false;
    };
    clean_belt_selection(&mut item);
    let moved = inv.distribute(binding.compartment, &item, max);
    if moved == 0 {
        return true;
    }
    let Some(after) = stack_bytes(&item, count(&item) - moved) else {
        return false;
    };
    inv.save(&mut tag);
    commit_slots(
        world,
        player,
        &[(binding.hotbar, held, after)],
        Some((pos, &before, &inv, &tag)),
    )
}

/// Release limited-mode insertion first fills matching filtered toolbox slots,
/// then the player's main inventory excluding the hotbar. All edited stacks
/// and the toolbox entity are committed together with exact preimages.
fn relocate(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    hotbar: u32,
    compartment: usize,
) -> Option<bool> {
    use crate::belt_inventory::count;
    let before = world.entity_snapshot(pos).filter(|s| is_toolbox(s.state))?;
    let mut tag = fastnbt::from_bytes(&before.nbt).ok()?;
    let mut inv = Inventory::load(&tag)?;
    let filter = inv.filters.get(compartment)?.as_ref()?;
    let Some(held) = player.player_inventory_stack(hotbar) else {
        return Some(true);
    };
    let item = fastnbt::from_bytes::<Stack>(&held).ok()?;
    if share_compartment(&item, filter) {
        return Some(true);
    }
    let max = crate::STACKS.get()?.info(&held)?.max_count as i32;
    if max <= 0 {
        return None;
    }
    let original = count(&item);
    let mut remaining = inv.insert_limited(&item, max);
    let toolbox_changed = original != remaining;
    let mut edits = Vec::new();
    if remaining > 0 {
        let player_slots: Vec<_> = (9..36)
            .map(|slot| {
                (
                    slot,
                    player.player_inventory_stack(slot).unwrap_or_default(),
                )
            })
            .collect();
        for empty in [false, true] {
            for (slot, bytes) in &player_slots {
                if bytes.is_empty() != empty {
                    continue;
                }
                let existing = if empty {
                    0
                } else {
                    let Some(stack) = fastnbt::from_bytes::<Stack>(bytes)
                        .ok()
                        .filter(|s| crate::filtering::same_item(s, &item, true))
                    else {
                        continue;
                    };
                    count(&stack)
                };
                let moved = remaining.min((max - existing).max(0));
                if moved == 0 {
                    continue;
                }
                edits.push((*slot, bytes.clone(), stack_bytes(&item, existing + moved)?));
                remaining -= moved;
                if remaining == 0 {
                    break;
                }
            }
            if remaining == 0 {
                break;
            }
        }
    }
    if remaining == original {
        return Some(false);
    }
    edits.push((hotbar, held, stack_bytes(&item, remaining)?));
    inv.save(&mut tag);
    if !commit_slots(
        world,
        player,
        &edits,
        toolbox_changed.then_some((pos, &before, &inv, &tag)),
    ) {
        return None;
    }
    Some(remaining == 0)
}

// A binding is persisted independently of loaded chunks. The stock-client
// fallback uses a server menu instead of the release's radial keybind UI.
pub(crate) fn tick(world: World<'_>) {
    if is_known_empty_world(world.id()) {
        return;
    }
    let (Some(api), Some(transactions)) = (crate::ENTITIES.get(), TRANSACTIONS.get()) else {
        return;
    };
    let mut cache = BINDINGS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(cached) = cached_bindings(&mut cache, world) else {
        return;
    };
    if cached.is_empty() {
        mark_empty_world(world.id());
        return;
    }
    let players = api.players(world);
    if players.is_empty() {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut all = cached.clone();
    let old_len = all.len();
    for player_id in players {
        api.with_entity(world, player_id, |player| {
            let Some(uuid) = crate::logistics_network::player_uuid(player) else {
                return;
            };
            all.retain(|binding| {
                if binding.player != uuid || binding.dimension != dimension {
                    return true;
                }
                let [x, y, z] = binding.position;
                let pos = Pos { x, y, z };
                let state = crate::belt_tunnel::read(world, pos);
                if state == content::UNLOADED_STATE {
                    return true;
                }
                if !is_toolbox(state) || binding.hotbar >= 9 || binding.compartment >= COMPARTMENTS
                {
                    return false;
                }
                if !within_range(player, pos) {
                    return true;
                }
                let Some(before) = world.entity_snapshot(pos) else {
                    return true;
                };
                let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
                    return true;
                };
                let Some(mut inventory) = Inventory::load(&tag) else {
                    return true;
                };
                let Some(filter) = inventory.filters[binding.compartment].clone() else {
                    return false;
                };
                let Some(max) = fastnbt::to_bytes(&filter)
                    .ok()
                    .and_then(|bytes| crate::STACKS.get()?.info(&bytes))
                    .map(|info| info.max_count as i32)
                    .filter(|&max| max > 0)
                else {
                    return true;
                };
                let held = player
                    .player_inventory_stack(binding.hotbar)
                    .unwrap_or_default();
                let item = if held.is_empty() {
                    None
                } else {
                    let Ok(item) = fastnbt::from_bytes::<Stack>(&held) else {
                        return true;
                    };
                    if !share_compartment(&item, &filter) {
                        return false;
                    }
                    Some(item)
                };
                let Some(replacement) = inventory.balance(binding.compartment, item.as_ref(), max)
                else {
                    return true;
                };
                let Ok(after) = fastnbt::to_bytes(&replacement) else {
                    return true;
                };
                inventory.save(&mut tag);
                let Ok(bytes) = fastnbt::to_bytes(&tag) else {
                    return true;
                };
                let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
                    return true;
                };
                let Some(slots) = inventory.menu_bytes() else {
                    return true;
                };
                let committed =
                    menus.mutate(world, kind, before.incarnation, &ACCESS, &slots, || {
                        transactions.compare(
                            world,
                            player,
                            &[SlotEdit {
                                slot: binding.hotbar,
                                expected: &held,
                                replacement: &after,
                            }],
                            Some(BlockEntityEdit {
                                position: pos,
                                expected: &before,
                                replacement: &bytes,
                            }),
                        )
                    });
                if committed {
                    world.update_comparator_output(pos);
                }
                true
            });
        });
    }
    if all.len() != old_len {
        save_bindings(&mut cache, world, &all);
    }
}

pub(crate) fn receive(offer: moddedmc_api::item_input::Offer<'_>) -> u32 {
    let Some(snapshot) = offer.world.entity_snapshot(offer.position) else {
        return 0;
    };
    if !is_toolbox(snapshot.state) {
        return 0;
    }
    let Ok(mut tag) = fastnbt::from_bytes(&snapshot.nbt) else {
        return 0;
    };
    let Some(mut inventory) = Inventory::load(&tag) else {
        return 0;
    };
    let Ok(item) = fastnbt::from_bytes::<Stack>(offer.stack) else {
        return 0;
    };
    let Some(max) = crate::STACKS
        .get()
        .and_then(|s| s.info(offer.stack))
        .map(|i| i.max_count as i32)
    else {
        return 0;
    };
    for slot in 0..SLOTS {
        if inventory.insert(slot, &crate::belt_inventory::with_count(&item, 1), max) == 1 {
            if offer.simulate {
                return 1;
            }
            inventory.save(&mut tag);
            return u32::from(mutate(
                offer.world,
                offer.position,
                &snapshot,
                &inventory,
                &tag,
            ));
        }
    }
    0
}

pub(crate) fn extract(take: moddedmc_api::item_input::Take<'_>) -> Option<Vec<u8>> {
    let snapshot = take.world.entity_snapshot(take.position)?;
    if !is_toolbox(snapshot.state) {
        return None;
    }
    let mut tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut inventory = Inventory::load(&tag)?;
    let item = inventory.extract(usize::try_from(take.slot).ok()?, 1)?;
    let bytes = fastnbt::to_bytes(&item).ok()?;
    if let Some(expected) = take.expected {
        let expected = fastnbt::from_bytes::<Stack>(expected).ok()?;
        if !crate::filtering::same_item(&item, &expected, true) {
            return None;
        }
        let max = crate::STACKS.get()?.info(&bytes)?.max_count as i32;
        if max <= 0 {
            return None;
        }
        inventory.settle(take.slot as usize / STACKS_PER_COMPARTMENT, max);
        inventory.save(&mut tag);
        if !mutate(take.world, take.position, &snapshot, &inventory, &tag) {
            return None;
        }
    }
    Some(bytes)
}

const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

const COMPARTMENTS: usize = 8;
const STACKS_PER_COMPARTMENT: usize = 4;
pub(crate) const SLOTS: usize = COMPARTMENTS * STACKS_PER_COMPARTMENT;

type Stack = fastnbt::Value;

fn containable(item: &Stack) -> bool {
    crate::processing_recipes::item_id(item).is_some_and(|id| {
        id != "minecraft:air"
            && !blocks().any(|block| block == id)
            && !(id.starts_with("minecraft:") && id.ends_with("shulker_box"))
    })
}

fn damageable(item: &Stack) -> bool {
    let Some((api, bytes)) = crate::STACKS.get().zip(fastnbt::to_bytes(item).ok()) else {
        return false;
    };
    api.info(&bytes).is_some_and(|info| info.max_count == 1)
        && api.component(&bytes, "minecraft:max_damage").is_some()
        && api.component(&bytes, "minecraft:damage").is_some()
        && api.component(&bytes, "minecraft:unbreakable").is_none()
}

fn share_compartment(a: &Stack, b: &Stack) -> bool {
    use crate::processing_recipes::item_id;
    crate::filtering::same_item(a, b, true)
        || item_id(a).is_some_and(|id| {
            item_id(b) == Some(id)
                && (id == crate::belt::BELT_CONNECTOR || (damageable(a) && damageable(b)))
        })
}

fn clean_belt_selection(item: &mut Stack) {
    if crate::processing_recipes::item_id(item) != Some(crate::belt::BELT_CONNECTOR) {
        return;
    }
    let Stack::Compound(fields) = item else {
        return;
    };
    if let Some(Stack::Compound(components)) = fields.get_mut("components") {
        if let Some(Stack::Compound(custom)) = components.get_mut("minecraft:custom_data") {
            custom.remove("moddedmc:data");
            if custom.is_empty() {
                components.remove("minecraft:custom_data");
            }
        }
        if components.is_empty() {
            fields.remove("components");
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Inventory {
    items: Vec<Option<Stack>>,
    filters: Vec<Option<Stack>>,
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            items: vec![None; SLOTS],
            filters: vec![None; COMPARTMENTS],
        }
    }
}

impl Inventory {
    fn compartment_empty(&self, compartment: usize) -> bool {
        let start = compartment * STACKS_PER_COMPARTMENT;
        self.items[start..start + STACKS_PER_COMPARTMENT]
            .iter()
            .all(Option::is_none)
    }
    fn menu_bytes(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = self
            .items
            .iter()
            .map(|s| {
                s.as_ref()
                    .map_or(Some(None), |v| Some(Some(fastnbt::to_bytes(v).ok()?)))
            })
            .collect::<Option<Vec<_>>>()?;
        slots.resize(MENU_SLOTS, None);
        Some(slots)
    }

    fn matches_menu_preimage<'a>(
        &self,
        slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> bool {
        slots.len() == MENU_SLOTS
            && slots.enumerate().all(|(index, bytes)| {
                match (self.items.get(index).and_then(Option::as_ref), bytes) {
                    (None, None) => true,
                    (Some(current), Some(bytes)) => {
                        fastnbt::from_bytes::<Stack>(bytes).is_ok_and(|before| {
                            crate::filtering::same_item(current, &before, true)
                                && crate::belt_inventory::count(current)
                                    == crate::belt_inventory::count(&before)
                        })
                    }
                    _ => false,
                }
            })
    }
    fn load(tag: &std::collections::HashMap<String, Stack>) -> Option<Self> {
        let mut result = Self::default();
        for (key, entries) in [
            ("Items", &mut result.items),
            ("Compartments", &mut result.filters),
        ] {
            let Some(raw) = tag.get(key) else { continue };
            let Stack::List(list) = raw else { return None };
            for value in list {
                let Stack::Compound(mut fields) = value.clone() else {
                    return None;
                };
                let Some(Stack::Int(index)) = fields.remove("Slot") else {
                    return None;
                };
                let slot = entries.get_mut(usize::try_from(index).ok()?)?;
                let item = Stack::Compound(fields);
                if slot.is_some()
                    || crate::belt_inventory::count(&item) <= 0
                    || crate::processing_recipes::item_id(&item)
                        .is_none_or(|id| id == "minecraft:air")
                {
                    return None;
                }
                *slot = Some(item);
            }
        }
        Some(result)
    }

    fn save(&self, tag: &mut std::collections::HashMap<String, Stack>) {
        for (key, entries) in [("Items", &self.items), ("Compartments", &self.filters)] {
            let list = entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let Stack::Compound(mut fields) = entry.as_ref()?.clone() else {
                        return None;
                    };
                    fields.insert("Slot".into(), Stack::Int(index as i32));
                    Some(Stack::Compound(fields))
                })
                .collect();
            tag.insert(key.into(), Stack::List(list));
        }
    }

    fn accepts(&self, slot: usize, item: &Stack) -> bool {
        slot < SLOTS
            && containable(item)
            && self.filters[slot / STACKS_PER_COMPARTMENT]
                .as_ref()
                .is_none_or(|filter| share_compartment(filter, item))
    }

    fn insert(&mut self, slot: usize, item: &Stack, max: i32) -> i32 {
        use crate::belt_inventory::{count, with_count};
        if !self.accepts(slot, item) || max <= 0 || count(item) <= 0 {
            return 0;
        }
        let existing = self.items[slot].as_ref();
        if existing.is_some_and(|stack| !crate::filtering::same_item(stack, item, true)) {
            return 0;
        }
        let before = existing.map_or(0, count);
        let accepted = count(item).min((max - before).max(0));
        if accepted > 0 {
            self.items[slot] = Some(with_count(item, before + accepted));
            self.filters[slot / STACKS_PER_COMPARTMENT].get_or_insert_with(|| with_count(item, 1));
            self.settle(slot / STACKS_PER_COMPARTMENT, max);
        }
        accepted
    }

    fn extract(&mut self, slot: usize, amount: i32) -> Option<Stack> {
        use crate::belt_inventory::{count, with_count};
        let entry = self.items.get_mut(slot)?;
        let stack = entry.as_ref()?;
        let taken = amount.min(count(stack));
        if taken <= 0 {
            return None;
        }
        let result = with_count(stack, taken);
        let remaining = count(stack) - taken;
        *entry = (remaining > 0).then(|| with_count(stack, remaining));
        Some(result)
    }

    fn distribute(&mut self, compartment: usize, item: &Stack, max: i32) -> i32 {
        use crate::belt_inventory::{count, with_count};
        if self.filters.get(compartment).is_none_or(Option::is_none) {
            return 0;
        }
        let start = compartment * STACKS_PER_COMPARTMENT;
        let mut moved = 0;
        for slot in (start..start + STACKS_PER_COMPARTMENT).rev() {
            moved += self.insert(slot, &with_count(item, count(item) - moved), max);
            if moved == count(item) {
                break;
            }
        }
        moved
    }

    /// ItemHandlerHelper.insertItemStacked in limited mode: existing stacks
    /// before empty slots, and only already-filtered compartments.
    fn insert_limited(&mut self, item: &Stack, max: i32) -> i32 {
        use crate::belt_inventory::{count, with_count};
        let mut remaining = count(item);
        for empty in [false, true] {
            for slot in 0..SLOTS {
                if self.items[slot].is_none() != empty
                    || self.filters[slot / STACKS_PER_COMPARTMENT].is_none()
                {
                    continue;
                }
                remaining -= self.insert(slot, &with_count(item, remaining), max);
                if remaining == 0 {
                    return 0;
                }
            }
        }
        remaining
    }

    /// Move only the difference from half of the item's maximum stack size.
    /// The caller commits both changed inventories together, or neither.
    fn balance(&mut self, compartment: usize, held: Option<&Stack>, max: i32) -> Option<Stack> {
        use crate::belt_inventory::{count, with_count};
        let reference = self.filters.get(compartment)?.as_ref()?.clone();
        if max <= 0 || held.is_some_and(|item| !share_compartment(item, &reference)) {
            return None;
        }
        let have = held.map_or(0, count);
        let target = (max + 1) / 2;
        let start = compartment * STACKS_PER_COMPARTMENT;
        if have < target {
            let mut moved = 0;
            let mut template = None;
            for slot in (start..start + STACKS_PER_COMPARTMENT).rev() {
                if self.items[slot].as_ref().is_some_and(|item| {
                    !share_compartment(item, &reference)
                        || held.or(template.as_ref()).is_some_and(|existing| {
                            !crate::filtering::same_item(existing, item, true)
                        })
                }) {
                    continue;
                }
                if let Some(stack) = self.extract(slot, target - have - moved) {
                    moved += count(&stack);
                    template = Some(stack);
                }
                if have + moved == target {
                    break;
                }
            }
            if moved == 0 {
                return None;
            }
            self.settle(compartment, max);
            Some(with_count(held.or(template.as_ref())?, have + moved))
        } else if have > target {
            let held = held?;
            let mut moved = 0;
            for slot in (start..start + STACKS_PER_COMPARTMENT).rev() {
                moved += self.insert(slot, &with_count(held, have - target - moved), max);
                if have - moved == target {
                    break;
                }
            }
            (moved > 0).then(|| with_count(held, have - moved))
        } else {
            None
        }
    }

    // Preserve individual component-bearing stacks; only combine identical stacks.
    fn settle(&mut self, compartment: usize, max: i32) {
        use crate::belt_inventory::{count, with_count};
        let start = compartment * STACKS_PER_COMPARTMENT;
        let slots = &mut self.items[start..start + STACKS_PER_COMPARTMENT];
        let mut packed: Vec<Stack> = Vec::new();
        for stack in slots.iter_mut().filter_map(Option::take) {
            let mut remaining = count(&stack);
            if max > 1 {
                for prior in &mut packed {
                    if crate::filtering::same_item(prior, &stack, true) {
                        let moved = remaining.min((max - count(prior)).max(0));
                        *prior = with_count(prior, count(prior) + moved);
                        remaining -= moved;
                    }
                }
            }
            if remaining > 0 {
                packed.push(with_count(&stack, remaining));
            }
        }
        for (slot, stack) in slots.iter_mut().zip(packed) {
            *slot = Some(stack);
        }
    }
}

fn id(color: &str) -> &'static str {
    match color {
        "white" => "create:white_toolbox",
        "orange" => "create:orange_toolbox",
        "magenta" => "create:magenta_toolbox",
        "light_blue" => "create:light_blue_toolbox",
        "yellow" => "create:yellow_toolbox",
        "lime" => "create:lime_toolbox",
        "pink" => "create:pink_toolbox",
        "gray" => "create:gray_toolbox",
        "light_gray" => "create:light_gray_toolbox",
        "cyan" => "create:cyan_toolbox",
        "purple" => "create:purple_toolbox",
        "blue" => "create:blue_toolbox",
        "brown" => "create:brown_toolbox",
        "green" => "create:green_toolbox",
        "red" => "create:red_toolbox",
        "black" => "create:black_toolbox",
        _ => unreachable!("unknown toolbox color"),
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let saved = saved_data::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let key = saved.register(registry, "create_toolbox_bindings")?;
    SAVED
        .set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)?;
    for color in COLORS {
        let block_id = id(color);
        let model = format!("create:block/{color}_toolbox");
        let item_model = format!("create:item/{color}_toolbox");
        let name = color.replace('_', " ") + " toolbox";
        let rows: Vec<_> = [2usize, 3, 4, 5]
            .into_iter()
            .flat_map(|face| {
                [false, true].map(move |wet| {
                    (
                        format!("facing={},waterlogged={wet}", DIRECTIONS[face]),
                        format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
                        [0, 180, 270, 90][face - 2],
                        if face < 4 {
                            ShapeBox {
                                min: [1, 0, 4],
                                max: [15, 9, 12],
                            }
                        } else {
                            ShapeBox {
                                min: [4, 0, 1],
                                max: [12, 9, 15],
                            }
                        },
                    )
                })
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(properties, physical, y, shape)| State {
                properties,
                physical,
                model: "",
                rotating_model: &model,
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(0, *y),
                shape: std::slice::from_ref(shape),
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: block_id,
                display_name: &name,
                entity: block_id,
                item_model: &item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        let map_color = match color {
            "white" => "snow".into(),
            "lime" => "color_light_green".into(),
            color => format!("color_{color}"),
        };
        content.set_block_material(
            registry,
            block_id,
            &BlockMaterial {
                template: "minecraft:stripped_spruce_wood",
                hardness: None,
                map_color: Some(&map_color),
            },
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for color in COLORS {
        for face in &DIRECTIONS[2..] {
            for wet in [false, true] {
                states.add(
                    content,
                    id(color),
                    &format!("facing={face},waterlogged={wet}"),
                    None,
                );
            }
        }
    }
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let description = content.describe_state(args.state)?;
    let (block, _) = description.split_once('[')?;
    let color = block.strip_prefix("create:")?.strip_suffix("_toolbox")?;
    if !COLORS.contains(&color) {
        return None;
    }
    let face = crate::nearest_looking_direction(args.yaw, 0.0) ^ 1;
    let wet = args.world.fluid_id(args.position).as_deref() == Some("minecraft:water");
    content.state(&format!(
        "{block}[facing={},waterlogged={wet}]",
        DIRECTIONS[usize::from(face)]
    ))
}
