use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, ContentEvent, World},
    entities::{self, Entities},
    player_transactions::BlockEntityEdit,
    saved_data::{self, Key, SavedData},
    stacks::{self, GroundEntities, JournaledGroundPlaced},
};

use crate::{
    API,
    blocks::{Storage, storage},
    compacting,
    double_chests::Container,
    filters::{self, Transfer},
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    pages, shulkers, stack_upgrades, voiding,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:magnet_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_magnet_upgrade";
pub(crate) const PICKUP_ITEMS: &str = "pickup_items";

const COOLDOWN_TICKS: u64 = 10;
const FULL_COOLDOWN_TICKS: u64 = 40;

struct Interfaces {
    ground: GroundEntities,
    ground_transfer: JournaledGroundPlaced,
    saved_data: SavedData,
    entities: Entities,
}

static INTERFACES: OnceLock<Interfaces> = OnceLock::new();
static JOURNAL: OnceLock<Key> = OnceLock::new();
type Schedule = HashMap<usize, HashMap<Pos, u64>>;
static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let saved_data = saved_data::require()?;
    let entities = entities::require()?;
    entities.require_extension(entities::EntitiesExtension::Movement)?;
    entities.require_extension(entities::EntitiesExtension::ScoreboardTags)?;
    entities.require_extension(entities::EntitiesExtension::Data)?;
    let _ = INTERFACES.set(Interfaces {
        ground: stacks::require_ground_entities()?,
        ground_transfer: stacks::require_journaled_ground_placed()?,
        saved_data,
        entities,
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

fn active(inventory: &Inventory) -> impl Iterator<Item = (f64, usize, &Compound)> {
    stack_upgrades::installed(inventory.entity_data())
        .iter()
        .filter_map(|entry| {
            let Value::Compound(upgrade) = entry else {
                return None;
            };
            let id = filters::item_id(upgrade)?;
            let radius = match id {
                BASIC => 3.0,
                ADVANCED => 5.0,
                _ => return None,
            };
            let settings = filters::settings(upgrade).unwrap_or(&DEFAULTS);
            if settings.get("enabled") == Some(&Value::Byte(0))
                || settings.get(PICKUP_ITEMS) == Some(&Value::Byte(0))
            {
                return None;
            }
            Some((radius, filters::slot_count(id)?, settings))
        })
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    let container = Container::load(world, position);
    let Some(mut all) = SCHEDULE.lock().ok() else {
        return;
    };
    let schedule = all.entry(world.id()).or_default();
    if let Some(container) = container {
        if container.position != position {
            schedule.remove(&position);
        }
        if container
            .inventory()
            .is_some_and(|inventory| active(&inventory).next().is_some())
        {
            schedule.entry(container.position).or_insert(0);
        } else {
            schedule.remove(&container.position);
        }
    } else {
        schedule.remove(&position);
    }
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if let Ok(mut all) = SCHEDULE.lock()
                && let Some(schedule) = all.get_mut(&world.id())
            {
                schedule.remove(&event.position);
            }
        } else if storage(event.state).is_some() {
            changed(world, event.position);
        }
    }
    let due: Vec<_> = SCHEDULE
        .lock()
        .ok()
        .and_then(|mut all| {
            let schedule = all.get_mut(&world.id())?;
            Some(
                schedule
                    .iter_mut()
                    .filter_map(|(&position, next)| {
                        if *next > now {
                            return None;
                        }
                        *next = now.saturating_add(COOLDOWN_TICKS);
                        Some(position)
                    })
                    .collect(),
            )
        })
        .unwrap_or_default();
    for position in due {
        match collect(world, position) {
            None => changed(world, position),
            Some(false) => {
                if let Ok(mut all) = SCHEDULE.lock()
                    && let Some(next) = all
                        .get_mut(&world.id())
                        .and_then(|schedule| schedule.get_mut(&position))
                {
                    *next = now.saturating_add(FULL_COOLDOWN_TICKS);
                }
            }
            Some(true) => {}
        }
    }
}

fn collect(world: World<'_>, position: Pos) -> Option<bool> {
    let api = INTERFACES.get()?;
    let container = Container::load(world, position)?;
    let inventory = container.inventory()?;
    let radius = active(&inventory)
        .map(|(radius, ..)| radius)
        .reduce(f64::max)?;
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
    let near = (radius == 5.0).then(|| {
        query(3.0)
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
    });
    let empty = ids.is_empty();
    if empty {
        return Some(true);
    }
    let key = *JOURNAL.get()?;
    let mut journal = match api.saved_data.read(&world, key) {
        Some(bytes) => u64::from_le_bytes(bytes.try_into().ok()?),
        None => api
            .saved_data
            .commit(&world, key, &0u64.to_le_bytes())?
            .then_some(0)?,
    };
    let mut moved = false;
    for id in ids {
        moved |= api
            .entities
            .with_entity(world, id, |item| {
                let mut result = || {
                    let current = Container::load(world, position)?;
                    let inventory = current.inventory()?;
                    let stacks = API.get()?.stacks;
                    let raw = stacks.entity_stack(item)?;
                    let stack = decode_stack(&raw)?;
                    let stack_id = filters::item_id(&stack)?;
                    let info = stacks.info(&raw)?;
                    let prevented = item.has_scoreboard_tag("PreventRemoteMovement")
                        || item
                            .data("sophisticatedcore:prevent_remote_movement")
                            .is_some();
                    let allowed = item.has_scoreboard_tag("AllowMachineRemoteMovement")
                        || item
                            .data("sophisticatedcore:allow_machine_remote_movement")
                            .is_some();
                    if prevented && !allowed
                        || api.ground.pickup_delay(item)? == i32::from(i16::MAX)
                    {
                        return None;
                    }
                    if !active(&inventory).any(|(range, slots, settings)| {
                        (range == radius || near.as_ref().is_some_and(|near| near.contains(&id)))
                            && filters::matches_filter(
                                slots, settings, &inventory, &stack, stack_id,
                            )
                    }) {
                        return None;
                    }
                    let template = crate::limited::remainder(&raw, 1)?;
                    for (target, saved) in std::iter::once((current.position, &current.snapshot))
                        .chain(
                            current
                                .other
                                .iter()
                                .map(|(position, saved)| (*position, saved)),
                        )
                    {
                        let mut destination = Inventory::read(&saved.nbt, current.storage.slots)?;
                        let mut stored = false;
                        let accepted = (0..info.count)
                            .take_while(|_| {
                                match insert(current.storage, &mut destination, &template) {
                                    Some(voiding::Insertion::Stored(_)) => {
                                        stored = true;
                                        true
                                    }
                                    Some(voiding::Insertion::Voided) => true,
                                    None => false,
                                }
                            })
                            .count() as u32;
                        if accepted == 0 {
                            continue;
                        }
                        if stored {
                            compacting::on_insert(
                                world,
                                current.storage,
                                &mut destination,
                                &template,
                                false,
                            );
                        }
                        let replacement = destination.encode()?;
                        // The placed-item journal requires an archive transition with the ground and block edits.
                        let next = journal.checked_add(u64::from(accepted))?;
                        if api.ground_transfer.compare_item(
                            world,
                            item,
                            BlockEntityEdit {
                                position: target,
                                expected: saved,
                                replacement: &replacement,
                            },
                            key,
                            &raw,
                            accepted,
                            &journal.to_le_bytes(),
                            &next.to_le_bytes(),
                        ) {
                            journal = next;
                            current.update_comparators(world);
                            pages::schedule_refresh(world, current.position);
                            if current.storage.is_limited() {
                                crate::limited_visual::changed(world, current.position);
                            }
                            return Some(true);
                        }
                    }
                    Some(false)
                };
                result().unwrap_or(false)
            })
            .unwrap_or(false);
    }
    Some(empty || moved)
}

fn insert(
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
    voiding::insert(inventory, storage, bytes, limit)
}
