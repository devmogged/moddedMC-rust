//! The server-side port of Curios API 17.0.2+26.3: accessory slots for players.

mod admin;
mod attributes;
mod config;
mod menu;
mod release_settings;
mod slots;

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::{self, World},
    entities::Entity,
    inventory_menu::{self, Managed, MenuKind},
    mobs::{self, Mobs},
    native_screen::{self, Screens},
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

#[derive(Clone, Copy)]
struct Runtime {
    attributes: attributes::Effects,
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
    attributes: attributes::Effects,
    content: content::Content,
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

type Inventories = BTreeMap<String, BTreeMap<String, Vec<ByteArray>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Layer {
    Equipped,
    Cosmetic,
}

const LAYERS: [Layer; 2] = [Layer::Equipped, Layer::Cosmetic];

/// Stacks per player (hex UUID), slot type and index. Empty bytes are empty slots.
#[derive(Default, Serialize, Deserialize)]
struct Archive {
    #[serde(default)]
    players: Inventories,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    cosmetics: Inventories,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    returns: BTreeMap<String, Vec<ByteArray>>,
    /// Permanent additive modifiers owned by the released `curios:command` key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    command_slots: BTreeMap<String, BTreeMap<String, i64>>,
}

impl Archive {
    /// Move displaced accessories into the same durable edit as the provider
    /// change. A later player credit or ground drop consumes each entry once.
    fn resize(
        &mut self,
        player: &[u8; UUID_BYTES],
        base: &[SlotType],
        before: &[SlotType],
    ) -> bool {
        let after = attributes::worn(self, player, base).slots;
        if before == after {
            return false;
        }
        let owner = hex(player);
        for (old, new) in before.iter().zip(after) {
            if old.size <= new.size {
                continue;
            }
            for inventories in [&mut self.players, &mut self.cosmetics] {
                let Some(cells) = inventories
                    .get_mut(&owner)
                    .and_then(|slots| slots.get_mut(&new.id))
                else {
                    continue;
                };
                for cell in cells
                    .iter_mut()
                    .take(old.size as usize)
                    .skip(new.size as usize)
                {
                    if !cell.is_empty() {
                        let stack = std::mem::replace(cell, ByteArray::new(Vec::new()));
                        self.returns.entry(owner.clone()).or_default().push(stack);
                    }
                }
            }
        }
        true
    }

    fn inventories(&self, layer: Layer) -> &Inventories {
        match layer {
            Layer::Equipped => &self.players,
            Layer::Cosmetic => &self.cosmetics,
        }
    }

    fn stacks(
        &self,
        player: &[u8; UUID_BYTES],
        slot: &str,
        layer: Layer,
    ) -> Option<&Vec<ByteArray>> {
        self.inventories(layer).get(&hex(player))?.get(slot)
    }

    fn set(
        &mut self,
        player: &[u8; UUID_BYTES],
        slot: &str,
        index: usize,
        layer: Layer,
        stack: Option<&[u8]>,
    ) {
        let inventories = match layer {
            Layer::Equipped => &mut self.players,
            Layer::Cosmetic => &mut self.cosmetics,
        };
        let slots = inventories.entry(hex(player)).or_default();
        let stacks = slots.entry(slot.to_owned()).or_default();
        if stacks.len() <= index {
            stacks.resize_with(index + 1, || ByteArray::new(Vec::new()));
        }
        stacks[index] = ByteArray::new(stack.map(bytes_i8).unwrap_or_default());
        if stacks.iter().all(|stack| stack.is_empty()) {
            slots.remove(slot);
        }
        if slots.is_empty() {
            inventories.remove(&hex(player));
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
        config::get();
        let menus = inventory_menu::require_managed()?;
        inventory_menu::require_before_slots()?;
        let _ = INTERFACES.set(Interfaces {
            attributes: attributes::Effects::require()?,
            content: content::require()?,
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
        admin::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let interfaces = INTERFACES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let key = interfaces.saved.register(registry, "inventories")?;
        let menu = interfaces.menus.register(
            registry,
            menu::changed,
            menu::action,
            menu::valid,
            menu::accepts,
            menu::route,
        )?;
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
        services::curios::storage::publish_cells(registry, exchange_cells)?;
        admin::register(registry)?;
        interfaces.content.on_tick(registry, attributes::tick)?;
        let _ = RUNTIME.set(Runtime {
            attributes: interfaces.attributes,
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

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        admin::command(tag, &command)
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
    let slots = slots::player_slots(&files, config::get(), |selector| {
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

fn open_key(world: World<'_>, entity: Entity<'_>, action: &str, phase: u8) {
    if action != OPEN_ACTION || phase != ACTION_PRESSED {
        return;
    }
    let (Some(&runtime), Some(player)) = (RUNTIME.get(), entity.as_player()) else {
        return;
    };
    if let Some(uuid) = runtime.mobs.uuid(entity) {
        menu::open(runtime, world, &player, uuid, 0, false);
    }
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
        let before = attributes::worn(&current, &player, &slots).slots;
        let mut drops = Vec::new();
        for worn in death_items(&current, &player, &slots, false) {
            current.set(&player, worn.slot, worn.index, worn.layer, None);
            if !worn.destroy {
                drops.push(worn.stack);
            }
        }
        if drops.is_empty() {
            return None;
        }
        current.resize(&player, &slots, &before);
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
    layer: Layer,
    stack: Vec<u8>,
    destroy: bool,
}

// CuriosCommonEvents.handleDrops overrides the gamerule before applying per-slot rules.
fn death_items<'a>(
    current: &Archive,
    uuid: &[u8; UUID_BYTES],
    slots: &'a [SlotType],
    keep_inventory: bool,
) -> Vec<WornItem<'a>> {
    let keep_inventory = config::get().keep(keep_inventory);
    let mut items = Vec::new();
    for slot in slots {
        if slot.drop_rule == DropRule::AlwaysKeep
            || (keep_inventory && slot.drop_rule == DropRule::Default)
        {
            continue;
        }
        for layer in LAYERS {
            let Some(stacks) = current.stacks(uuid, &slot.id, layer) else {
                continue;
            };
            for (index, bytes) in stacks.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                let stack = bytes_u8(bytes);
                items.push(WornItem {
                    slot: &slot.id,
                    index,
                    layer,
                    destroy: slot.drop_rule == DropRule::Destroy || prevents_drop(&stack),
                    stack,
                });
            }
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
    let original = attributes::worn(&current, &uuid, &slots).slots;
    let mut to_drop = death_items(&current, &uuid, &slots, keep_inventory).into_iter();
    while let Some(worn) = to_drop.next() {
        current.set(&uuid, worn.slot, worn.index, worn.layer, None);
        if to_drop.len() == 0 {
            // Only kept stacks are eligible for a return, never a queued death drop.
            current.resize(&uuid, &slots, &original);
        }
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
    let slots = player_slots(runtime);
    let index = slots.iter().position(|s| s.id == slot)?;
    archive(runtime, world, |current| {
        let size = attributes::worn(current, player, &slots).slots[index].size;
        current
            .stacks(player, slot, Layer::Equipped)
            .map(|stacks| {
                stacks
                    .iter()
                    .take(size as usize)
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
    // The caller accounts for its own equipped bags. Cosmetics are never
    // exposed by equipped(), so even the caller's cosmetic bags must be checked.
    current
        .returns
        .values()
        .flatten()
        .all(|raw| !conflicts(&bytes_u8(raw)))
        && current
            .players
            .iter()
            .filter(|(owner, _)| Some(*owner) != except.as_ref())
            .map(|(_, slots)| slots)
            .chain(current.cosmetics.values())
            .all(|slots| {
                slots
                    .values()
                    .flatten()
                    .all(|raw| raw.is_empty() || !conflicts(&bytes_u8(raw)))
            })
}

use services::curios::storage;

type ArchivePair<'a> = (Key, &'a [u8], &'a [u8]);

enum ExchangeMode<'a> {
    Alone,
    Archive(ArchivePair<'a>),
    Cells {
        actor: Entity<'a>,
        targets: storage::CellTargets<'a>,
        owner: ArchivePair<'a>,
    },
}

impl ExchangeMode<'_> {
    fn commit(self, world: World<'_>, runtime: Runtime, before: &[u8], after: &[u8]) -> bool {
        let worn = ArchiveEdit {
            key: runtime.key,
            expected: Some(before),
            replacement: after,
        };
        match self {
            Self::Alone => runtime.checked.write(world, worn),
            Self::Archive(owner) => {
                runtime
                    .saved
                    .compare_transfer(&world, (runtime.key, before, after), owner)
                    == Some(true)
            }
            Self::Cells {
                actor,
                targets,
                owner: (key, before, after),
            } => targets.compare(
                world,
                actor,
                worn,
                ArchiveEdit {
                    key,
                    expected: Some(before),
                    replacement: after,
                },
            ),
        }
    }
}

fn exchange_cells<'a>(
    world: World<'a>,
    actor: Entity<'a>,
    edit: storage::Exchange<'a>,
    targets: storage::CellTargets<'a>,
) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    if runtime.mobs.uuid(actor).as_ref() != Some(edit.player)
        || actor.as_player().is_none()
        || if targets.placing() {
            edit.expected.is_empty() || !edit.replacement.is_empty()
        } else {
            !edit.expected.is_empty() || edit.replacement.is_empty()
        }
    {
        return false;
    }
    let payment = if targets.placing() {
        edit.expected
    } else {
        edit.replacement
    };
    if !stacks::require()
        .ok()
        .and_then(|stacks| stacks.info(payment))
        .is_some_and(|stack| stack.count == 1)
    {
        return false;
    }
    replace_checked(
        world,
        edit.player,
        edit.slot,
        edit.index,
        edit.expected,
        edit.replacement,
        ExchangeMode::Cells {
            actor,
            targets,
            owner: edit.archive,
        },
    )
}

fn exchange(world: World<'_>, edit: services::curios::storage::Exchange<'_>) -> bool {
    replace_checked(
        world,
        edit.player,
        edit.slot,
        edit.index,
        edit.expected,
        edit.replacement,
        ExchangeMode::Archive(edit.archive),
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
    replace_checked(
        world,
        player,
        slot,
        index,
        expected,
        replacement,
        ExchangeMode::Alone,
    )
}

fn replace_checked(
    world: World<'_>,
    player: &[u8; UUID_BYTES],
    slot: &str,
    index: u32,
    expected: &[u8],
    replacement: &[u8],
    mode: ExchangeMode<'_>,
) -> bool {
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    let Ok(index) = usize::try_from(index) else {
        return false;
    };
    let slots = player_slots(runtime);
    let Some((slot_index, definition)) = slots.iter().enumerate().find(|(_, s)| s.id == slot)
    else {
        return false;
    };
    let coupled = !matches!(mode, ExchangeMode::Alone);
    // Only a two-archive transaction may restore an item to a vacant slot.
    if expected.is_empty()
        && (!coupled
            || index >= moddedmc_api::abi::MAX_SAVED_DATA_BYTES / size_of::<i32>()
            || !stacks::require()
                .ok()
                .and_then(|api| api.info(replacement))
                .is_some_and(|info| info.count > 0 && info.count <= info.max_count))
    {
        return false;
    }
    if coupled
        && !replacement.is_empty()
        && !item_id(replacement).is_some_and(|id| slots::accepts(runtime.tags, definition, &id))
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
    let before = attributes::worn(&current, player, &slots).slots;
    if index >= before[slot_index].size as usize {
        return false;
    }
    let held = current
        .stacks(player, slot, Layer::Equipped)
        .and_then(|stacks| stacks.get(index));
    if held.map(bytes_u8).as_deref().unwrap_or_default() != expected {
        return false;
    }
    current.set(
        player,
        slot,
        index,
        Layer::Equipped,
        (!replacement.is_empty()).then_some(replacement),
    );
    current.resize(player, &slots, &before);
    fastnbt::to_bytes(&current).is_ok_and(|record| mode.commit(world, runtime, &image, &record))
}

moddedmc_api::export_mod!(Curios);
