//! The server-side port of Curios API 17.0.2+26.3: accessory slots for players.

mod slots;

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::World,
    entities::Entity,
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    mobs::{self, Mobs},
    native_screen::{self, Layout, Role, Screens, Slot, State},
    player_actions::{self, ACTION_PRESSED, PlayerActions},
    player_death::{self, DeathInventory, DeathWithKeptInventory, InventoryPlan},
    resources::{self, Resources},
    saved_data::{self, CheckedSavedData, Key, SavedData},
    services,
    stacks::{self, ArchiveSpawn},
    tags::{self, Tags},
};
use serde::{Deserialize, Serialize};

use slots::{DropRule, SlotType};

const OPEN_ACTION: &str = "curios:open_curios";
const UUID_BYTES: usize = 16;
const COLUMNS: usize = 9;
const SLOT_SIZE: u16 = 18;
/// Vanilla `ChestMenu` geometry, which the stock fallback screen also uses.
const CONTAINER_TOP: u16 = 18;
const INVENTORY_GAP: u16 = 13;
const HOTBAR_OFFSET: u16 = 58;
const SCREEN_WIDTH: u16 = 176;
const SCREEN_BOTTOM: u16 = 83;

#[derive(Clone, Copy)]
struct Runtime {
    saved: SavedData,
    checked: CheckedSavedData,
    key: Key,
    menus: Managed,
    menu: MenuKind,
    screens: Option<Screens>,
    tags: Tags,
    resources: Resources,
    mobs: Mobs,
    spawn: ArchiveSpawn,
}

struct Interfaces {
    saved: SavedData,
    checked: CheckedSavedData,
    menus: Managed,
    screens: Option<Screens>,
    tags: Tags,
    resources: Resources,
    mobs: Mobs,
    spawn: ArchiveSpawn,
    actions: Option<PlayerActions>,
}

static INTERFACES: OnceLock<Interfaces> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
/// Serialize local writers. A death claim can also change the archive in the host.
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());
static SLOT_CACHE: Mutex<Option<(u64, Vec<SlotType>)>> = Mutex::new(None);

/// Worn stacks per player (hex UUID), slot type and index. Empty bytes are empty slots.
#[derive(Default, Serialize, Deserialize)]
struct Archive {
    #[serde(default)]
    players: BTreeMap<String, BTreeMap<String, Vec<ByteArray>>>,
}

impl Archive {
    fn stacks(&self, player: &[u8; UUID_BYTES], slot: &str) -> Option<&Vec<ByteArray>> {
        self.players.get(&hex(player))?.get(slot)
    }

    fn set(&mut self, player: &[u8; UUID_BYTES], slot: &str, index: usize, stack: Option<&[u8]>) {
        let slots = self.players.entry(hex(player)).or_default();
        let stacks = slots.entry(slot.to_owned()).or_default();
        if stacks.len() <= index {
            stacks.resize_with(index + 1, || ByteArray::new(Vec::new()));
        }
        stacks[index] = ByteArray::new(stack.map(bytes_i8).unwrap_or_default());
        if stacks.iter().all(|stack| stack.is_empty()) {
            slots.remove(slot);
        }
        if slots.is_empty() {
            self.players.remove(&hex(player));
        }
    }
}

fn bytes_i8(bytes: &[u8]) -> Vec<i8> {
    bytes.iter().map(|&b| b.cast_signed()).collect()
}

fn bytes_u8(bytes: &ByteArray) -> Vec<u8> {
    bytes.iter().map(|&b| b.cast_unsigned()).collect()
}

fn hex(uuid: &[u8; UUID_BYTES]) -> String {
    uuid.iter().map(|b| format!("{b:02x}")).collect()
}

struct Curios;

impl Mod for Curios {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let menus = inventory_menu::require_managed()?;
        inventory_menu::require_before_slots()?;
        let _ = INTERFACES.set(Interfaces {
            saved: saved_data::require()?,
            checked: saved_data::require_checked()?,
            menus,
            screens: native_screen::require().ok(),
            tags: tags::require()?,
            resources: resources::require()?,
            mobs: mobs::require()?,
            spawn: stacks::require_archive_spawn()?,
            actions: player_actions::require().ok(),
        });
        player_death::require_inventories()?;
        player_death::require_kept_inventory()?;
        services::require_host()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let interfaces = INTERFACES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let key = interfaces.saved.register(registry, "inventories")?;
        let menu = interfaces
            .menus
            .register(registry, changed, |_| {}, valid, accepts, route)?;
        player_death::require_inventories()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .provide::<WornInventory>(registry, key)?;
        player_death::require_kept_inventory()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .observe(registry, died_keeping_inventory)?;
        if let Some(actions) = interfaces.actions {
            actions.add(
                registry,
                OPEN_ACTION,
                "key.curios.open.desc",
                "key.keyboard.g",
                ACTION_PRESSED,
                open_key,
            )?;
        }
        services::curios::publish(registry, equipped, replace, slot_types)?;
        services::curios::storage::publish(registry, foreign_clear, exchange)?;
        let _ = RUNTIME.set(Runtime {
            saved: interfaces.saved,
            checked: interfaces.checked,
            key,
            menus: interfaces.menus,
            menu,
            screens: interfaces.screens,
            tags: interfaces.tags,
            resources: interfaces.resources,
            mobs: interfaces.mobs,
            spawn: interfaces.spawn,
        });
        Ok(())
    }
}

fn player_slots(runtime: Runtime) -> Vec<SlotType> {
    let generation = runtime.resources.generation();
    let mut cache = SLOT_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((cached, slots)) = cache.as_ref()
        && *cached == generation
    {
        return slots.clone();
    }
    let Some(files) = slots::read_files(runtime.resources) else {
        return Vec::new();
    };
    let slots = slots::player_slots(&files, |selector| {
        slots::selects_player(runtime.tags, selector)
    });
    *cache = Some((generation, slots.clone()));
    slots
}

fn archive<T>(
    runtime: Runtime,
    world: World<'_>,
    visit: impl FnOnce(&mut Archive) -> T,
) -> Option<T> {
    let _guard = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut current = match runtime.saved.read(&world, runtime.key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok()?,
        None => Archive::default(),
    };
    Some(visit(&mut current))
}

/// One container slot per worn slot, in screen order.
fn layout(slots: &[SlotType]) -> Vec<(&str, usize)> {
    slots
        .iter()
        .flat_map(|slot| (0..slot.size as usize).map(move |index| (slot.id.as_str(), index)))
        .collect()
}

/// The view context: owner UUID, then one `slot/index` line per container slot.
fn context(player: &[u8; UUID_BYTES], cells: &[(&str, usize)]) -> Vec<u8> {
    let mut bytes = player.to_vec();
    let lines: Vec<_> = cells
        .iter()
        .map(|(id, index)| format!("{id}/{index}"))
        .collect();
    bytes.extend_from_slice(lines.join("\n").as_bytes());
    bytes
}

type Cells = Vec<(String, usize)>;

fn parse_context(context: &[u8]) -> Option<([u8; UUID_BYTES], Cells)> {
    let (uuid, rest) = context.split_at_checked(UUID_BYTES)?;
    let cells = std::str::from_utf8(rest)
        .ok()?
        .lines()
        .map(|line| {
            let (id, index) = line.rsplit_once('/')?;
            Some((id.to_owned(), index.parse().ok()?))
        })
        .collect::<Option<_>>()?;
    Some((uuid.try_into().ok()?, cells))
}

fn open_key(world: World<'_>, entity: Entity<'_>, action: &str, phase: u8) {
    if action != OPEN_ACTION || phase != ACTION_PRESSED {
        return;
    }
    let (Some(&runtime), Some(player)) = (RUNTIME.get(), entity.as_player()) else {
        return;
    };
    if let Some(uuid) = runtime.mobs.uuid(entity) {
        open(runtime, world, &player, &uuid);
    }
}

fn open(runtime: Runtime, world: World<'_>, player: &Player<'_>, uuid: &[u8; UUID_BYTES]) -> bool {
    let slots = player_slots(runtime);
    let cells = layout(&slots);
    if cells.is_empty() {
        return false;
    }
    let rows = cells.len().div_ceil(COLUMNS);
    let access = vec![
        Access {
            take: true,
            insert: true,
        };
        rows * COLUMNS
    ];
    // Padding cells past the last worn slot stay closed.
    let access: Vec<_> = access
        .into_iter()
        .enumerate()
        .map(|(index, open)| {
            if index < cells.len() {
                open
            } else {
                Access {
                    take: false,
                    insert: false,
                }
            }
        })
        .collect();
    let inventory = u64::from_be_bytes(uuid[..8].try_into().unwrap_or_default());
    let opened = runtime.menus.open(
        player,
        runtime.menu,
        inventory,
        "Curios",
        ManagedSlots {
            world,
            access: &access,
            controls: &[],
            context: &context(uuid, &cells),
        },
        || {
            archive(runtime, world, |current| {
                let mut stacks: Vec<Option<Vec<u8>>> = cells
                    .iter()
                    .map(|(id, index)| {
                        current
                            .stacks(uuid, id)
                            .and_then(|stacks| stacks.get(*index))
                            .filter(|stack| !stack.is_empty())
                            .map(bytes_u8)
                    })
                    .collect();
                stacks.resize(rows * COLUMNS, None);
                stacks
            })
        },
    );
    if opened && let Some(screens) = runtime.screens {
        show(screens, player, runtime.menu, inventory, cells.len(), rows);
    }
    opened
}

fn show(
    screens: Screens,
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    count: usize,
    rows: usize,
) {
    let slots: Vec<_> = (0..count)
        .filter_map(|index| {
            Some(Slot {
                index: u8::try_from(index).ok()?,
                role: Role::Storage,
                x: 8 + u16::try_from(index % COLUMNS).ok()? * SLOT_SIZE,
                y: CONTAINER_TOP + u16::try_from(index / COLUMNS).ok()? * SLOT_SIZE,
            })
        })
        .collect();
    let Ok(rows) = u16::try_from(rows) else {
        return;
    };
    let inventory_y = CONTAINER_TOP + rows * SLOT_SIZE + INVENTORY_GAP;
    screens.show(
        player,
        kind,
        inventory,
        Layout {
            width: SCREEN_WIDTH,
            height: inventory_y + SCREEN_BOTTOM,
            inventory: [8, inventory_y, inventory_y + HOTBAR_OFFSET],
            slots: &slots,
        },
        State::default(),
    );
}

fn valid(_: Validity<'_>) -> bool {
    true
}

fn item_id(stack: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Stack {
        id: String,
    }
    fastnbt::from_bytes::<Stack>(stack)
        .ok()
        .map(|stack| stack.id)
}

fn slot_accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let (Some(&runtime), Some((_, cells)), Some(item)) =
        (RUNTIME.get(), parse_context(context), item_id(stack))
    else {
        return false;
    };
    let Some((id, _)) = cells.get(usize::from(slot)) else {
        return false;
    };
    player_slots(runtime)
        .iter()
        .find(|slot| &slot.id == id)
        .is_some_and(|slot| slots::accepts(runtime.tags, slot, &item))
}

fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    slot_accepts(context, slot, stack)
}

fn route(context: &[u8], stack: &[u8]) -> u64 {
    let count = parse_context(context).map_or(0, |(_, cells)| cells.len().min(64));
    (0..count)
        .filter_map(|slot| u8::try_from(slot).ok())
        .filter(|&slot| slot_accepts(context, slot, stack))
        .fold(0, |mask, slot| mask | 1 << slot)
}

// The menu reserializes stacks in canonical NBT order. A mod may have
// supplied the same compounds in a different order through the slot service.
fn same_stack(saved: Option<&[u8]>, menu: Option<&[u8]>) -> bool {
    saved == menu
        || saved.zip(menu).is_some_and(|(a, b)| {
            fastnbt::from_bytes::<Value>(a).is_ok_and(|value| {
                fastnbt::from_bytes::<Value>(b).is_ok_and(|other| value == other)
            })
        })
}

#[test]
fn menu_can_reorder_compounds_but_cannot_overwrite_a_new_identity()
-> Result<(), fastnbt::error::Error> {
    #[derive(Serialize)]
    struct Item {
        id: &'static str,
        components: BTreeMap<&'static str, i32>,
    }
    #[derive(Serialize)]
    struct MenuItem {
        components: BTreeMap<&'static str, i32>,
        id: &'static str,
    }
    let id = "demo:bag";
    let components = BTreeMap::from([("demo:identity", 17)]);
    let saved = fastnbt::to_bytes(&Item {
        id,
        components: components.clone(),
    })?;
    let mut slot = MenuItem { components, id };
    let before = fastnbt::to_bytes(&slot)?;
    assert_ne!(saved, before);
    assert!(same_stack(Some(&saved), Some(&before)));
    slot.components.insert("demo:identity", 18);
    let changed = fastnbt::to_bytes(&slot)?;
    assert!(!same_stack(Some(&changed), Some(&before)));
    assert!(!same_stack(None, Some(&before)));
    Ok(())
}

fn changed(mut event: ManagedChange<'_>) {
    let (Some(&runtime), Some((owner, cells))) = (RUNTIME.get(), parse_context(event.context))
    else {
        return;
    };
    if event.change.player_uuid != owner || event.change.overflow().len() != 0 {
        return;
    }
    let proposed: Vec<_> = event
        .change
        .slots()
        .map(|stack| stack.map(<[u8]>::to_vec))
        .collect();
    if proposed.iter().skip(cells.len()).any(Option::is_some) {
        return;
    }
    let world = event.change.world;
    let _guard = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let image = runtime.saved.read(&world, runtime.key);
    let mut current = match image.as_deref() {
        Some(bytes) => match fastnbt::from_bytes::<Archive>(bytes) {
            Ok(current) => current,
            Err(_) => return,
        },
        None => Archive::default(),
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    if before.len() < cells.len()
        || cells.iter().zip(before).any(|((id, index), slot)| {
            let saved = current
                .stacks(&owner, id)
                .and_then(|stacks| stacks.get(*index))
                .filter(|stack| !stack.is_empty())
                .map(bytes_u8);
            !same_stack(saved.as_deref(), slot)
        })
    {
        return;
    }
    for ((id, index), stack) in cells.iter().zip(&proposed) {
        current.set(&owner, id, *index, stack.as_deref());
    }
    if let Ok(record) = fastnbt::to_bytes(&current) {
        let _ = event.change.commit_checked(
            runtime.checked,
            ArchiveEdit {
                key: runtime.key,
                expected: image.as_deref(),
                replacement: &record,
            },
        );
    }
}

/// `EnchantmentEffectComponents.PREVENT_EQUIPMENT_DROP`; vanilla gives it only to Curse of Vanishing.
fn prevents_drop(stack: &[u8]) -> bool {
    const VANISHING: &str = "minecraft:vanishing_curse";
    let Ok(Value::Compound(root)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return false;
    };
    match components.get("minecraft:enchantments") {
        Some(Value::Compound(levels)) => {
            levels.contains_key(VANISHING)
                || matches!(levels.get("levels"), Some(Value::Compound(inner)) if inner.contains_key(VANISHING))
        }
        _ => false,
    }
}

struct WornInventory;

impl DeathInventory for WornInventory {
    fn plan(player: [u8; UUID_BYTES], archive: &[u8]) -> Option<InventoryPlan> {
        let mut current: Archive = fastnbt::from_bytes(archive).ok()?;
        let slots = player_slots(*RUNTIME.get()?);
        let mut drops = Vec::new();
        for worn in death_items(&current, &player, &slots, false) {
            current.set(&player, worn.slot, worn.index, None);
            if !worn.destroy {
                drops.push(worn.stack);
            }
        }
        if drops.is_empty() {
            return None;
        }
        Some(InventoryPlan {
            replacement: fastnbt::to_bytes(&current).ok()?,
            drops,
        })
    }

    fn unclaimed(world: World<'_>, player: [u8; UUID_BYTES], position: [f64; 3]) {
        drop_worn(world, player, position, false);
    }
}

fn died_keeping_inventory(death: DeathWithKeptInventory<'_>) {
    drop_worn(death.world, death.player_uuid, death.position, true);
}

struct WornItem<'a> {
    slot: &'a str,
    index: usize,
    stack: Vec<u8>,
    destroy: bool,
}

// CuriosCommonEvents.handleDrops: with keepInventory only ALWAYS_DROP and DESTROY slots empty.
fn death_items<'a>(
    current: &Archive,
    uuid: &[u8; UUID_BYTES],
    slots: &'a [SlotType],
    keep_inventory: bool,
) -> Vec<WornItem<'a>> {
    let mut items = Vec::new();
    for slot in slots {
        if slot.drop_rule == DropRule::AlwaysKeep
            || (keep_inventory && slot.drop_rule == DropRule::Default)
        {
            continue;
        }
        let Some(stacks) = current.stacks(uuid, &slot.id) else {
            continue;
        };
        for (index, bytes) in stacks.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
            let stack = bytes_u8(bytes);
            items.push(WornItem {
                slot: &slot.id,
                index,
                destroy: slot.drop_rule == DropRule::Destroy || prevents_drop(&stack),
                stack,
            });
        }
    }
    items
}

fn drop_worn(world: World<'_>, uuid: [u8; UUID_BYTES], position: [f64; 3], keep_inventory: bool) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let slots = player_slots(runtime);
    let origin = [
        position[0],
        position[1] - 0.3 + PLAYER_EYE_HEIGHT,
        position[2],
    ];
    let _guard = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut before) = runtime.saved.read(&world, runtime.key) else {
        return;
    };
    let Ok(mut current) = fastnbt::from_bytes::<Archive>(&before) else {
        return;
    };
    for worn in death_items(&current, &uuid, &slots, keep_inventory) {
        current.set(&uuid, worn.slot, worn.index, None);
        let Ok(after) = fastnbt::to_bytes(&current) else {
            return;
        };
        if worn.destroy {
            if runtime.checked.write(
                world,
                ArchiveEdit {
                    key: runtime.key,
                    expected: Some(&before),
                    replacement: &after,
                },
            ) {
                before = after;
                continue;
            }
            return;
        }
        let speed = f64::from(world.random_float().unwrap_or(0.0) * 0.5);
        let angle = f64::from(world.random_float().unwrap_or(0.0)) * std::f64::consts::TAU;
        let motion = [-angle.sin() * speed, 0.2, angle.cos() * speed];
        if !runtime.spawn.spawn(
            world,
            origin,
            motion,
            &worn.stack,
            runtime.key,
            &before,
            &after,
        ) {
            return;
        }
        before = after;
    }
}

/// `Player.getEyeHeight()` while standing.
const PLAYER_EYE_HEIGHT: f64 = 1.62;

fn equipped(
    world: World<'_>,
    player: &[u8; UUID_BYTES],
    slot: &str,
) -> Option<Vec<(u32, Vec<u8>)>> {
    let runtime = *RUNTIME.get()?;
    if !player_slots(runtime).iter().any(|s| s.id == slot) {
        return None;
    }
    archive(runtime, world, |current| {
        current
            .stacks(player, slot)
            .map(|stacks| {
                stacks
                    .iter()
                    .enumerate()
                    .filter(|(_, stack)| !stack.is_empty())
                    .filter_map(|(index, stack)| {
                        Some((u32::try_from(index).ok()?, bytes_u8(stack)))
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The service slot list: every slot type the player has, in screen order.
fn slot_types(_world: World<'_>, _player: &[u8; UUID_BYTES]) -> Option<Vec<String>> {
    let runtime = *RUNTIME.get()?;
    Some(
        player_slots(runtime)
            .into_iter()
            .map(|slot| slot.id)
            .collect(),
    )
}

fn foreign_clear(
    world: World<'_>,
    except: Option<&[u8; UUID_BYTES]>,
    conflicts: &mut dyn FnMut(&[u8]) -> bool,
) -> bool {
    let Some(&runtime) = RUNTIME.get() else {
        return false;
    };
    let except = except.map(hex);
    // Check saved slots even for offline players and slots hidden by a datapack update.
    let Ok(transfers) = moddedmc_api::player_transactions::require_archive_transfers() else {
        return false;
    };
    let Some(image) = transfers.read(world, runtime.key) else {
        return false;
    };
    let Some(image) = image else { return true };
    let Ok(current) = fastnbt::from_bytes::<Archive>(&image) else {
        return false;
    };
    current.players.iter().all(|(owner, slots)| {
        Some(owner) == except.as_ref()
            || slots
                .values()
                .flatten()
                .all(|raw| raw.is_empty() || !conflicts(&bytes_u8(raw)))
    })
}

fn exchange(world: World<'_>, edit: services::curios::storage::Exchange<'_>) -> bool {
    replace_checked(
        world,
        edit.player,
        edit.slot,
        edit.index,
        edit.expected,
        edit.replacement,
        Some(edit.archive),
    )
}

/// The service write: swap one worn stack only if it still holds `expected`, the way Java mods
/// edit the `ItemStack` that `findFirstCurio` returned (for example a remote's enabled flag).
fn replace(
    world: World<'_>,
    player: &[u8; UUID_BYTES],
    slot: &str,
    index: u32,
    expected: &[u8],
    replacement: &[u8],
) -> bool {
    replace_checked(world, player, slot, index, expected, replacement, None)
}

fn replace_checked(
    world: World<'_>,
    player: &[u8; UUID_BYTES],
    slot: &str,
    index: u32,
    expected: &[u8],
    replacement: &[u8],
    other: Option<(Key, &[u8], &[u8])>,
) -> bool {
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    let Ok(index) = usize::try_from(index) else {
        return false;
    };
    let Some(definition) = player_slots(runtime).into_iter().find(|s| s.id == slot) else {
        return false;
    };
    if index >= definition.size as usize || expected.is_empty() {
        return false;
    }
    if other.is_some()
        && !replacement.is_empty()
        && !item_id(replacement).is_some_and(|id| slots::accepts(runtime.tags, &definition, &id))
    {
        return false;
    }
    let _guard = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(image) = runtime.saved.read(&world, runtime.key) else {
        return false;
    };
    let Ok(mut current) = fastnbt::from_bytes::<Archive>(&image) else {
        return false;
    };
    let held = current
        .stacks(player, slot)
        .and_then(|stacks| stacks.get(index));
    if held.map(bytes_u8).as_deref() != Some(expected) {
        return false;
    }
    current.set(
        player,
        slot,
        index,
        (!replacement.is_empty()).then_some(replacement),
    );
    fastnbt::to_bytes(&current).is_ok_and(|record| {
        if let Some(other) = other {
            return runtime
                .saved
                .compare_transfer(&world, (runtime.key, &image, &record), other)
                == Some(true);
        }
        runtime.checked.write(
            world,
            ArchiveEdit {
                key: runtime.key,
                expected: Some(&image),
                replacement: &record,
            },
        )
    })
}

moddedmc_api::export_mod!(Curios);
