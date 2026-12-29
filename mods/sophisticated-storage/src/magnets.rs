use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, ContentEvent, World},
    effects::{self, Effects},
    entities::{self, Entities, Entity},
    player_transactions::BlockEntityEdit,
    saved_data::{self, Key, SavedData},
    stacks::{self, GroundEntities, GroundItemCells, JournaledGroundPlaced},
};

use crate::{
    API,
    blocks::{Storage, storage},
    compacting,
    double_chests::Container,
    filters::{self, Transfer},
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    pages, shulkers, stack_upgrades, tanks, voiding,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:magnet_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_magnet_upgrade";
pub(crate) const CONTACT: &str = "sophisticatedstorage:pickup_upgrade";
pub(crate) const ADVANCED_CONTACT: &str = "sophisticatedstorage:advanced_pickup_upgrade";
pub(crate) const PICKUP_ITEMS: &str = "pickup_items";
pub(crate) const PICKUP_XP: &str = "pickup_xp";

const COOLDOWN_TICKS: u64 = 10;
const FULL_COOLDOWN_TICKS: u64 = 40;
const CONTACT_EPSILON: f64 = 1.0e-4;

struct Interfaces {
    ground: GroundEntities,
    item_transfer: GroundItemCells,
    contact_transfer: GroundItemCells,
    ground_transfer: JournaledGroundPlaced,
    saved_data: SavedData,
    entities: Entities,
    effects: Effects,
}

static INTERFACES: OnceLock<Interfaces> = OnceLock::new();
static JOURNAL: OnceLock<Key> = OnceLock::new();
#[derive(Clone, Copy)]
struct MagnetEntry {
    next: u64,
    item_radius: Option<f64>,
}

#[derive(Default)]
struct Schedule {
    magnets: HashMap<Pos, MagnetEntry>,
    contacts: HashSet<Pos>,
}
static SCHEDULE: LazyLock<Mutex<HashMap<usize, Schedule>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SCHEDULE: AtomicBool = AtomicBool::new(false);
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);
static RANGE_CONFIG: OnceLock<RangeConfig> = OnceLock::new();

#[derive(Clone, Copy)]
struct RangeConfig {
    basic: u8,
    advanced: u8,
}

impl Default for RangeConfig {
    fn default() -> Self {
        Self {
            basic: crate::release_settings::MAGNET_UPGRADE.2,
            advanced: crate::release_settings::ADVANCED_MAGNET_UPGRADE.2,
        }
    }
}

impl RangeConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = value.as_object()?;
        let range = |key, default| match object.get(key) {
            None => Some(default),
            Some(value) => u8::try_from(value.as_u64()?)
                .ok()
                .filter(|range| (1..=20).contains(range)),
        };
        let defaults = Self::default();
        Some(Self {
            basic: range("magnetRange", defaults.basic)?,
            advanced: range("advancedMagnetRange", defaults.advanced)?,
        })
    }

    fn radius(self, id: &str) -> Option<f64> {
        match id {
            BASIC => Some(f64::from(self.basic)),
            ADVANCED => Some(f64::from(self.advanced)),
            _ => None,
        }
    }
}

fn configure_range() {
    RANGE_CONFIG.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("magnet.json")) {
            Ok(bytes) => RangeConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid magnet.json; using release range defaults");
                RangeConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => RangeConfig::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read magnet.json; using release range defaults",
                );
                RangeConfig::default()
            }
        }
    });
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    configure_range();
    let saved_data = saved_data::require()?;
    let entities = entities::require()?;
    entities.require_extension(entities::EntitiesExtension::Movement)?;
    entities.require_extension(entities::EntitiesExtension::ScoreboardTags)?;
    entities.require_extension(entities::EntitiesExtension::Data)?;
    let effects = effects::require()?;
    effects.require_orb_debit()?;
    let _ = INTERFACES.set(Interfaces {
        ground: stacks::require_ground_entities()?,
        item_transfer: stacks::require_ground_item_cells()?,
        contact_transfer: stacks::require_ground_item_contact()?,
        ground_transfer: stacks::require_journaled_ground_placed()?,
        saved_data,
        entities,
        effects,
    });
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let api = INTERFACES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let key = api.saved_data.register(registry, "magnet_transfers")?;
    JOURNAL.set(key).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn label(id: &str) -> Option<&'static str> {
    match id {
        BASIC => Some("Magnet Upgrade"),
        ADVANCED => Some("Advanced Magnet Upgrade"),
        _ => None,
    }
}

pub(crate) fn pickup_label(id: &str) -> Option<&'static str> {
    match id {
        CONTACT => Some("Pickup Upgrade"),
        ADVANCED_CONTACT => Some("Advanced Pickup Upgrade"),
        _ => None,
    }
}

fn active(data: &Compound) -> impl Iterator<Item = (f64, usize, &Compound)> {
    stack_upgrades::installed(data).iter().filter_map(|entry| {
        let Value::Compound(upgrade) = entry else {
            return None;
        };
        let id = filters::item_id(upgrade)?;
        let radius = RANGE_CONFIG.get().copied().unwrap_or_default().radius(id)?;
        let settings = filters::settings(upgrade).unwrap_or(&DEFAULTS);
        if settings.get("enabled") == Some(&Value::Byte(0)) {
            return None;
        }
        Some((
            radius,
            filters::item_slots(filters::slot_count(id)?, settings),
            settings,
        ))
    })
}

fn item_magnets_data(data: &Compound) -> impl Iterator<Item = (f64, usize, &Compound)> {
    active(data).filter(|(_, _, settings)| settings.get(PICKUP_ITEMS) != Some(&Value::Byte(0)))
}

fn item_magnets(inventory: &Inventory) -> impl Iterator<Item = (f64, usize, &Compound)> {
    item_magnets_data(inventory.entity_data())
}

fn contact_upgrades_data(data: &Compound) -> impl Iterator<Item = (usize, &Compound)> {
    stack_upgrades::installed(data).iter().filter_map(|entry| {
        let Value::Compound(upgrade) = entry else {
            return None;
        };
        let id = filters::item_id(upgrade)?;
        let settings = filters::settings(upgrade).unwrap_or(&DEFAULTS);
        // Magnet upgrades also respond to physical item contact. The
        // remote-movement restriction applies to the periodic scan,
        // not this pickup response. The host still rejects infinite
        // pickup delay in its journaled debit (platform request #2770).
        let accepts_contact = pickup_label(id).is_some()
            || (label(id).is_some() && settings.get(PICKUP_ITEMS) != Some(&Value::Byte(0)));
        (accepts_contact && settings.get("enabled") != Some(&Value::Byte(0))).then_some((
            filters::item_slots(filters::slot_count(id)?, settings),
            settings,
        ))
    })
}

fn contact_upgrades(inventory: &Inventory) -> impl Iterator<Item = (usize, &Compound)> {
    contact_upgrades_data(inventory.entity_data())
}

pub(crate) fn xp_radius(data: &Compound) -> Option<f64> {
    active(data)
        .filter(|(_, _, settings)| settings.get(PICKUP_XP) != Some(&Value::Byte(0)))
        .map(|(radius, ..)| radius)
        .reduce(f64::max)
}

fn remote_allowed(entity: Entity<'_>) -> bool {
    !(entity.has_scoreboard_tag("PreventRemoteMovement")
        || entity
            .data("sophisticatedcore:prevent_remote_movement")
            .is_some())
        || entity.has_scoreboard_tag("AllowMachineRemoteMovement")
        || entity
            .data("sophisticatedcore:allow_machine_remote_movement")
            .is_some()
}

pub(crate) fn linked_changed(world: World<'_>, position: Pos, owned: Option<&Compound>) {
    let active = owned.and_then(xp_radius).is_some();
    if !active && !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    let Ok(mut all) = SCHEDULE.lock() else {
        return;
    };
    if active {
        all.entry(world.id())
            .or_default()
            .magnets
            .entry(position)
            .and_modify(|entry| entry.item_radius = None)
            .or_insert(MagnetEntry {
                next: 0,
                item_radius: None,
            });
        HAS_SCHEDULE.store(true, Ordering::Release);
    } else if let Some(schedule) = all.get_mut(&world.id())
        && schedule.magnets.remove(&position).is_some()
    {
        HAS_SCHEDULE.store(
            all.values()
                .any(|s| !s.contacts.is_empty() || !s.magnets.is_empty()),
            Ordering::Release,
        );
    }
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    let container = Container::load(world, position);
    let data = container
        .as_ref()
        .filter(|c| c.is_tick_owner())
        .and_then(|c| fastnbt::from_bytes::<Compound>(c.data()).ok());
    reconcile_loaded(world, position, container.as_ref(), data.as_ref());
}

pub(crate) fn unload(world: World<'_>, position: Pos) {
    if !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut all) = SCHEDULE.lock() {
        if let Some(schedule) = all.get_mut(&world.id()) {
            schedule.magnets.remove(&position);
            schedule.contacts.remove(&position);
        }
        HAS_SCHEDULE.store(
            all.values()
                .any(|schedule| !schedule.magnets.is_empty() || !schedule.contacts.is_empty()),
            Ordering::Release,
        );
    }
}

pub(crate) fn reconcile_loaded(
    world: World<'_>,
    position: Pos,
    container: Option<&Container>,
    data: Option<&Compound>,
) {
    let Some(mut all) = SCHEDULE.lock().ok() else {
        return;
    };
    let schedule = all.entry(world.id()).or_default();
    schedule.contacts.remove(&position);
    if let Some(container) = container {
        if container.position != position {
            schedule.magnets.remove(&position);
        }
        let owner_data = container.is_tick_owner().then_some(data).flatten();
        if owner_data.is_some_and(|data| contact_upgrades_data(data).next().is_some()) {
            schedule.contacts.insert(position);
        }
        let max_radius =
            owner_data.and_then(|data| item_magnets_data(data).map(|(r, ..)| r).reduce(f64::max));
        if let Some(radius) = max_radius {
            schedule
                .magnets
                .entry(container.position)
                .and_modify(|entry| entry.item_radius = Some(radius))
                .or_insert(MagnetEntry {
                    next: 0,
                    item_radius: Some(radius),
                });
        } else {
            schedule.magnets.remove(&container.position);
        }
    } else if tanks::magnet_radius(world, position).is_some() {
        schedule
            .magnets
            .entry(position)
            .and_modify(|entry| entry.item_radius = None)
            .or_insert(MagnetEntry {
                next: 0,
                item_radius: None,
            });
    } else {
        schedule.magnets.remove(&position);
    }
    HAS_SCHEDULE.store(
        all.values()
            .any(|schedule| !schedule.magnets.is_empty() || !schedule.contacts.is_empty()),
        Ordering::Release,
    );
}

pub(crate) fn tick_scheduled(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if storage(event.state).is_some() || storage(event.previous).is_some() {
            continue;
        }
        if event.reason == content::UNLOADED {
            unload(world, event.position);
        } else if event.reason != content::NEIGHBOR_CHANGED
            && (tanks::is_state(event.state) || tanks::is_state(event.previous))
        {
            changed(world, event.position);
        }
    }
    if !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    let (due, contacts) = SCHEDULE
        .lock()
        .ok()
        .and_then(|mut all| {
            let schedule = all.get_mut(&world.id())?;
            let due = schedule
                .magnets
                .iter_mut()
                .filter_map(|(&position, entry)| {
                    if entry.next > now {
                        return None;
                    }
                    entry.next = now.saturating_add(COOLDOWN_TICKS);
                    Some((position, entry.item_radius))
                })
                .collect::<Vec<_>>();
            Some((due, schedule.contacts.iter().copied().collect::<Vec<_>>()))
        })
        .unwrap_or_default();
    for (position, item_radius) in due {
        if let Some(radius) = item_radius
            && let Some(api) = INTERFACES.get()
        {
            let origin = [
                f64::from(position.x),
                f64::from(position.y),
                f64::from(position.z),
            ];
            if api
                .ground
                .query(
                    world,
                    origin.map(|coord| coord - radius),
                    origin.map(|coord| coord + 1.0 + radius),
                    false,
                )
                .is_empty()
            {
                continue;
            }
        }
        let collected = match tanks::magnet_radius(world, position) {
            Some(radius) => collect_xp(world, position, radius),
            None => collect_items(world, position),
        };
        match collected {
            None => changed(world, position),
            Some(false) => {
                if let Ok(mut all) = SCHEDULE.lock()
                    && let Some(entry) = all
                        .get_mut(&world.id())
                        .and_then(|schedule| schedule.magnets.get_mut(&position))
                {
                    entry.next = now.saturating_add(FULL_COOLDOWN_TICKS);
                }
            }
            Some(true) => {}
        }
    }
    for position in contacts {
        collect_contacts(world, position);
    }
}

fn journal(world: World<'_>, api: &Interfaces, key: Key) -> Option<u64> {
    match api.saved_data.read(&world, key) {
        Some(bytes) => Some(u64::from_le_bytes(bytes.try_into().ok()?)),
        None => api
            .saved_data
            .commit(&world, key, &0u64.to_le_bytes())?
            .then_some(0),
    }
}

fn collect_xp(world: World<'_>, position: Pos, radius: f64) -> Option<bool> {
    let api = INTERFACES.get()?;
    let origin = [position.x, position.y, position.z].map(f64::from);
    let ids = api.ground.query(
        world,
        origin.map(|coord| coord - radius),
        origin.map(|coord| coord + 1.0 + radius),
        true,
    );
    if ids.is_empty() {
        return Some(true);
    }
    // In a linked Tank the bank is the physical destination for this debit.
    // Never substitute the ordinary counter / partitioned cells for it.
    let linked = crate::linked_storage::is_fluid_endpoint(&world.entity_snapshot(position)?.nbt);
    let mut moved = false;
    for id in ids {
        let collected = api
            .entities
            .with_entity(world, id, |entity| {
                let transfer = || {
                    if !remote_allowed(entity) {
                        return None;
                    }
                    if linked {
                        let orb = api.effects.experience_orb_snapshot(entity)?;
                        return tanks::linked_magnet_orb(
                            world,
                            position,
                            radius,
                            entity,
                            orb,
                            api.ground_transfer,
                        );
                    }
                    let key = *JOURNAL.get()?;
                    let mut before = journal(world, api, key)?;
                    let mut applied = false;
                    // One orb can span the available cells and then overflow.
                    for _ in 0..=tanks::MAX_COLUMN_HEIGHT {
                        let Some(orb) = api.effects.experience_orb_snapshot(entity) else {
                            break;
                        };
                        let Some(((target, expected, replacement), points)) =
                            tanks::xp_insertion(world, position, orb)
                        else {
                            break;
                        };
                        let Some(after) = before.checked_add(points) else {
                            break;
                        };
                        if !api.ground_transfer.compare_experience(
                            world,
                            entity,
                            BlockEntityEdit {
                                position: target,
                                expected: &expected,
                                replacement: &replacement,
                            },
                            key,
                            orb,
                            points,
                            &before.to_le_bytes(),
                            &after.to_le_bytes(),
                        ) {
                            break;
                        }
                        applied = true;
                        before = after;
                        if points == orb.total {
                            break;
                        }
                    }
                    Some(applied)
                };
                transfer()
            })
            .flatten();
        moved |= collected == Some(true);
        if collected == Some(false) {
            if moved {
                tanks::refresh_magnet(world, position);
            }
            return Some(false);
        }
    }
    if moved {
        tanks::refresh_magnet(world, position);
    }
    Some(true)
}

fn collect_items(world: World<'_>, position: Pos) -> Option<bool> {
    let api = INTERFACES.get()?;
    let container = Container::load(world, position)?;
    if !container.is_tick_owner() {
        return None;
    }
    let inventory = container.inventory()?;
    let mut radii = item_magnets(&inventory).map(|(radius, ..)| radius);
    let first = radii.next()?;
    let (near_radius, radius) = radii.fold((first, first), |(low, high), radius| {
        (low.min(radius), high.max(radius))
    });
    let origin = [
        f64::from(position.x),
        f64::from(position.y),
        f64::from(position.z),
    ];
    let query = |radius| {
        api.ground.query(
            world,
            origin.map(|coord| coord - radius),
            origin.map(|coord| coord + 1.0 + radius),
            false,
        )
    };
    let ids = query(radius);
    let empty = ids.is_empty();
    if empty {
        return Some(true);
    }
    // The two tiers may have equal or reversed configured ranges. Only a
    // filter with a radius covering this item may admit it.
    let near =
        (near_radius < radius).then(|| query(near_radius).into_iter().collect::<HashSet<_>>());
    let mut moved = false;
    for id in ids {
        moved |= api
            .entities
            .with_entity(world, id, |item| {
                if !remote_allowed(item)
                    || !api
                        .ground
                        .pickup_delay(item)
                        .is_some_and(|delay| delay != i32::from(i16::MAX))
                {
                    return false;
                }
                collect_item(
                    world,
                    position,
                    item,
                    api.item_transfer,
                    GroundRoute::Magnet,
                    |inventory, stack, stack_id| {
                        item_magnets(inventory).any(|(range, slots, settings)| {
                            (range == radius
                                || (range == near_radius
                                    && near.as_ref().is_some_and(|near| near.contains(&id))))
                                && filters::FilterKind::Contents
                                    .resolve(settings)
                                    .matches_filter(slots, settings, inventory, stack, stack_id)
                        })
                    },
                ) == Some(true)
            })
            .unwrap_or(false);
    }
    Some(empty || moved)
}

fn collect_contacts(world: World<'_>, position: Pos) {
    let Some(api) = INTERFACES.get() else { return };
    let min = [position.x, position.y, position.z].map(f64::from);
    let mut max = min.map(|coord| coord + 1.0);
    // The native inside callback misses item entities resting on the top face.
    max[1] += CONTACT_EPSILON;
    for id in api.ground.query(world, min, max, false) {
        api.entities.with_entity(world, id, |item| {
            collect_item(
                world,
                position,
                item,
                api.contact_transfer,
                GroundRoute::Contact,
                |inventory, stack, stack_id| {
                    contact_upgrades(inventory).any(|(slots, settings)| {
                        filters::FilterKind::Contents
                            .resolve(settings)
                            .matches_filter(slots, settings, inventory, stack, stack_id)
                    })
                },
            )
        });
    }
}

#[derive(Clone, Copy)]
enum GroundRoute {
    Magnet,
    Contact,
}

fn collect_item(
    world: World<'_>,
    position: Pos,
    item: Entity<'_>,
    transfer: GroundItemCells,
    route: GroundRoute,
    admits: impl FnOnce(&Inventory, &Compound, &str) -> bool,
) -> Option<bool> {
    let api = INTERFACES.get()?;
    let stacks = API.get()?.stacks;
    let raw = stacks.entity_stack(item)?;
    let current = Container::load(world, position)?;
    if !current.is_tick_owner() {
        return None;
    }
    let mut inventory = current.inventory()?;
    if crate::compression::has_mode(inventory.entity_data())
        && !crate::compression::admits_view(&current, &inventory)
    {
        return None;
    }
    let stack = decode_stack(&raw)?;
    if !admits(&inventory, &stack, filters::item_id(&stack)?) {
        return Some(false);
    }
    // Both upgrades insert through the main storage wrapper. Only split the
    // logical inventory after filters, stack limits and compaction have run.
    let template = crate::limited::remainder(&raw, 1)?;
    let count = stacks.info(&raw)?.count;
    let mut stored = false;
    let accepted = (0..count)
        .take_while(
            |_| match insert(world, current.storage, &mut inventory, &template) {
                Some(voiding::Insertion::Stored(_)) => {
                    stored = true;
                    true
                }
                Some(voiding::Insertion::Voided) => true,
                None => false,
            },
        )
        .count() as u32;
    if accepted == 0 {
        return Some(false);
    }
    if stored {
        compacting::on_insert(world, current.storage, &mut inventory, &template, false);
    }
    if let Some(bank) = current.shared_bank() {
        if !stored {
            let debit = match route {
                GroundRoute::Magnet => stacks::require_ground_archive_debit(),
                GroundRoute::Contact => stacks::require_ground_contact_archive_debit(),
            }
            .ok()?;
            return bank.commit_ground_void(world, &current, debit, (item, &raw, accepted));
        }
        let committed =
            bank.commit_ground_item(world, &current, inventory, transfer, (item, &raw, accepted))?;
        if committed && stored {
            current.update_comparators(world);
            pages::schedule_refresh(world, current.position);
        }
        return Some(committed);
    }
    let key = *JOURNAL.get()?;
    let journal = journal(world, api, key)?;
    let next = journal.checked_add(u64::from(accepted))?;
    let committed = current.commit_with(inventory, |cells| {
        transfer.compare(
            world,
            item,
            cells,
            key,
            &raw,
            accepted,
            &journal.to_le_bytes(),
            &next.to_le_bytes(),
        )
    });
    if committed {
        current.update_comparators(world);
        pages::schedule_refresh(world, current.position);
        if current.storage.is_limited() {
            crate::limited_visual::changed(world, current.position);
        }
    }
    Some(committed)
}

fn insert(
    world: World<'_>,
    storage: &Storage,
    inventory: &mut Inventory,
    bytes: &[u8],
) -> Option<voiding::Insertion> {
    let info = API.get()?.stacks.info(bytes)?;
    if info.count != 1
        || !shulkers::accepts(storage, bytes)
        || !filters::allows(inventory, bytes, Transfer::Input)
    {
        return None;
    }
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base, bytes, info.max_count);
    if crate::compression::has_mode(inventory.entity_data()) {
        if voiding::installed(inventory) {
            return crate::compression::insert_processed(world, storage, inventory, bytes);
        }
        // Quote the real denomination before trying an ordinary gap. Never
        // turn a displayed virtual stack into an extra physical item.
        return crate::compression::quote_offer(world, inventory, base, bytes)
            .map(|(slot, _)| slot)
            .or_else(|| crate::compression::insert_ordinary(inventory, bytes, limit))
            .map(voiding::Insertion::Stored);
    }
    voiding::insert(inventory, storage, bytes, limit)
}
