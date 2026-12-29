//! Paid, reversible compression ranges in the physical slots of Storage.
//! The removal view exposes read-only physical stock, not overlapping calculated amounts.
use std::{collections::BTreeMap, sync::OnceLock};

pub(super) mod floor;
mod partitions;
pub(crate) mod passive_shulker;

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    crafting::{self, Crafting},
};

use crate::{
    compression_ledger::{self, Direction},
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    stack_upgrades,
};

const STORAGE_UPGRADE: &str = "sophisticatedstorage:compression_upgrade";
const PHYSICAL_MODE: &str = "sophisticatedstorage:compression_physical_v1";
const BANK_SIZE: &str = "sophisticatedstorage:compression_bank_size";
const DOUBLE: &str = "sophisticatedstorage:compression_joined_primary";
const PAIRED_CAPACITY: &str = "sophisticatedstorage:compression_joined_capacity";
const MIN_BANK: usize = 3;
pub(crate) const MAX_BANK: usize = 9;
const DEFAULT_MAX: usize = 5;
#[derive(Debug, PartialEq, Eq)]
struct Reverse {
    fine: String,
    count: u32,
}

struct Config {
    width: usize,
    // Absence selects the released fallback list. An explicit empty list
    // selects no configured reverses, leaving ordinary crafting intact.
    additional: Option<BTreeMap<String, Reverse>>,
}

static CONFIG: OnceLock<Config> = OnceLock::new();
const DEFAULT: Config = Config {
    width: DEFAULT_MAX,
    additional: None,
};

fn config() -> &'static Config {
    CONFIG.get().unwrap_or(&DEFAULT)
}

fn valid_width(width: usize) -> Option<usize> {
    (MIN_BANK..=MAX_BANK).contains(&width).then_some(width)
}

impl Config {
    fn parse(input: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(input).ok()?;
        let fields = json.as_object()?;
        let width = match fields.get("maxNumberOfSlots") {
            None => DEFAULT_MAX,
            Some(value) => valid_width(usize::try_from(value.as_u64()?).ok()?)?,
        };
        let additional = match fields.get("additionalDecompressibleItems") {
            None => None,
            Some(list) => {
                let mut rules = BTreeMap::new();
                for entry in list.as_array()? {
                    let (coarse, result) = entry.as_str()?.split_once('=')?;
                    let (count, fine) = result.split_once('x')?;
                    if count.is_empty()
                        || !count.bytes().all(|c| c.is_ascii_digit())
                        || !crate::resource_id(coarse)
                        || !crate::resource_id(fine)
                    {
                        return None;
                    }
                    // The chain settles only real 2x2/3x3 recipes in this
                    // implementation. Never mint stock for an unmatched ratio.
                    let count: u32 = count.parse().ok()?;
                    if coarse != fine
                        && coarse != "minecraft:air"
                        && fine != "minecraft:air"
                        && matches!(count, 4 | 9)
                    {
                        rules.insert(
                            coarse.into(),
                            Reverse {
                                fine: fine.into(),
                                count,
                            },
                        );
                    }
                }
                Some(rules)
            }
        };
        Some(Self { width, additional })
    }

    fn reverse(&self, coarse: &str) -> Option<(Compound, u32)> {
        if let Some(rules) = &self.additional {
            let rule = rules.get(coarse)?;
            return Some((template(&rule.fine, 1), rule.count));
        }
        let path = coarse.strip_prefix("minecraft:")?;
        let (_, count, fine) = DEFAULT_REVERSES.iter().find(|(item, _, _)| *item == path)?;
        Some((template(fine, 1), *count))
    }
}

pub(crate) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("compression.json")) {
            Ok(bytes) => Config::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid compression.json; using release defaults");
                DEFAULT
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => DEFAULT,
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read compression.json; using release defaults");
                DEFAULT
            }
        },
    );
}

pub(crate) fn width(data: &Compound) -> Option<usize> {
    match data.get(BANK_SIZE) {
        None => Some(DEFAULT_MAX), // Existing V1 saves are always five slots.
        Some(Value::Byte(width)) => valid_saved_width(usize::try_from(*width).ok()?),
        Some(_) => None,
    }
}

/// A separate persisted mode prevents old/catalog-only upgrade items from
/// silently acquiring a new storage interpretation.
pub(crate) fn blocks_fallback(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(bytes)
        .ok()
        .is_some_and(|data| has_mode(&data))
}

pub(crate) fn has_mode(data: &Compound) -> bool {
    data.contains_key(PHYSICAL_MODE) || data.contains_key(floor::PARTS)
}

/// Moving physical owned stock into a linked bank leaves no slot-mode
/// metadata on its placed shell. The encoded bank retains the full layout.
pub(crate) fn clear_shell_mode(data: &mut Compound) {
    for key in [
        PHYSICAL_MODE,
        BANK_SIZE,
        floor::PARTS,
        DOUBLE,
        PAIRED_CAPACITY,
    ] {
        data.remove(key);
    }
}

/// Unrecognized forward ranges never become ordinary slots.
pub(crate) fn has_ranges(data: &Compound) -> bool {
    data.get(PHYSICAL_MODE) == Some(&Value::Byte(2)) || data.contains_key(floor::PARTS)
}

pub(super) fn valid_saved_width(width: usize) -> Option<usize> {
    (1..=MAX_BANK).contains(&width).then_some(width)
}

fn mark_joined(data: &mut Compound, capacity: usize) {
    if has_ranges(data) {
        data.insert(DOUBLE.into(), Value::Byte(1));
        data.insert(PAIRED_CAPACITY.into(), Value::Int(capacity as i32));
    } else {
        data.remove(DOUBLE);
        data.remove(PAIRED_CAPACITY);
    }
}

/// A real join or a paid second installation marks the canonical half. An older
/// out-of-profile pair has no such owner and remains closed; never guess from try order.
pub(crate) fn joined_ranges(
    storage: &crate::blocks::Storage,
    main: &Compound,
    side: &Compound,
) -> bool {
    let capacity = crate::upgrade_slots::inventory_count(storage, main)
        + crate::upgrade_slots::inventory_count(storage, side);
    main.get(DOUBLE) == Some(&Value::Byte(1))
        && floor::access_for_capacity(storage, main, capacity) == floor::Access::ReadOnly
        && !has_mode(side)
        && !stack_upgrades::has_installed(side)
        && !crate::linked_storage::is_marked(side)
        && !crate::linked_storage::is_pair_primary(side)
        && !crate::linked_storage::belongs_to_pair(side)
}

fn layout(data: &Compound, ordinary_auxiliaries: bool) -> Option<partitions::Layout> {
    let ordinary_auxiliaries = ordinary_auxiliaries && ordinary_auxiliary_data(data);
    let slots = stack_upgrades::read_slots(data, 10)?;
    if slots.iter().flatten().any(|item| {
        item.get("count") != Some(&Value::Int(1))
            || !layout_compatible_upgrade(item, ordinary_auxiliaries)
    }) {
        return None;
    }
    partitions::Layout::load(
        data,
        &slots,
        2 * crate::upgrade_slots::MAX_INVENTORY,
        ordinary_auxiliaries,
    )
}

fn live_layout(inventory: &Inventory) -> Option<partitions::Layout> {
    Some(
        layout(
            inventory.entity_data(),
            inventory.ordinary_auxiliary_layout(),
        )?
        .within(inventory.capacity()),
    )
}

pub(crate) fn page_mask(data: &Compound, range: std::ops::Range<usize>) -> u64 {
    page_mask_for_view(data, range, false)
}

pub(crate) fn page_mask_for_view(
    data: &Compound,
    range: std::ops::Range<usize>,
    ordinary_auxiliaries: bool,
) -> u64 {
    layout(data, ordinary_auxiliaries).map_or(u64::MAX, |parts| parts.mask(range))
}

pub(crate) fn protected(inventory: &Inventory, slot: usize) -> bool {
    layout(
        inventory.entity_data(),
        inventory.ordinary_auxiliary_layout(),
    )
    .is_none_or(|parts| parts.0.iter().any(|p| p.range().contains(&slot)))
}

pub(crate) fn active(storage: &crate::blocks::Storage, data: &Compound) -> bool {
    active_for_capacity(
        storage,
        data,
        crate::upgrade_slots::inventory_count(storage, data),
    )
}

pub(crate) fn active_for_capacity(
    storage: &crate::blocks::Storage,
    data: &Compound,
    capacity: usize,
) -> bool {
    active_for_capacity_in(storage, data, capacity, false)
}

pub(crate) fn active_inventory(storage: &crate::blocks::Storage, inventory: &Inventory) -> bool {
    active_for_capacity_in(
        storage,
        inventory.entity_data(),
        inventory.capacity(),
        inventory.ordinary_auxiliary_layout(),
    )
}

fn active_for_capacity_in(
    storage: &crate::blocks::Storage,
    data: &Compound,
    capacity: usize,
    ordinary_auxiliaries: bool,
) -> bool {
    let ordinary_auxiliaries = ordinary_auxiliaries && ordinary_auxiliary_holder(storage, data);
    if has_ranges(data) {
        let capacity = floor::historical_capacity(storage, data).max(capacity);
        return floor::access_for_capacity_in(storage, data, capacity, ordinary_auxiliaries)
            == floor::Access::ReadOnly;
    }
    !storage.is_limited()
        && layout(data, ordinary_auxiliaries)
            .is_some_and(|parts| parts.0.iter().all(|p| p.range().end <= capacity))
}

pub(crate) fn is_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack) == Some(STORAGE_UPGRADE)
}

pub(crate) fn accepts(view: crate::View, stack: &Compound) -> bool {
    is_upgrade(stack)
        && view.upgrade_slots != 0
        && view.kind != crate::upgrade_limits::Kind::Limited
        && view.primary_slots > 0
}

pub(crate) fn routes(view: crate::View, stack: &Compound) -> Option<u64> {
    (accepts(view, stack)
        || view.compression && accepts_beside_partition(stack)
        || accepts_placed_auxiliary(view, stack))
    .then(|| {
        view.upgrade_range()
            .fold(0, |mask, slot| mask | (1 << slot))
    })
}

fn io_filter(stack: &Compound) -> bool {
    matches!(
        crate::filters::item_id(stack),
        Some(crate::filters::FILTER | crate::filters::ADVANCED_FILTER)
    )
}

fn ground_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack).is_some_and(|id| {
        crate::magnets::label(id).is_some() || crate::magnets::pickup_label(id).is_some()
    })
}

fn void_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack)
        .and_then(crate::voiding::label)
        .is_some()
}

fn cooking_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack).is_some_and(|id| crate::cooking::kind(id).is_some())
}

pub(crate) fn accepts_beside_partition(stack: &Compound) -> bool {
    stack_upgrades::factor(stack).is_some()
        || io_filter(stack)
        || ground_upgrade(stack)
        || crate::hopper_upgrades::is_upgrade(stack)
        || void_upgrade(stack)
        || cooking_upgrade(stack)
}

fn compatible_upgrade(stack: &Compound) -> bool {
    is_upgrade(stack) || accepts_beside_partition(stack)
}

// These auxiliaries retain their own paid wrapper state and do not own a
// compression range. Unlike general compatible upgrades, they require the
// actual ordinary placed nonlimited Barrel authority below.
fn feeding_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack).is_some_and(|id| crate::feeding::label(id).is_some())
}

fn alchemy_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack).is_some_and(|id| crate::alchemy::label(id).is_some())
}

fn placed_auxiliary_upgrade(stack: &Compound) -> bool {
    crate::filters::item_id(stack).is_some_and(|id| {
        crate::workstation::Kind::of(id).is_some()
            || crate::jukebox::Tier::of(id).is_some()
            || crate::feeding::label(id).is_some()
            || crate::alchemy::label(id).is_some()
    })
}

fn consumable_pair<'a>(
    upgrades: impl Iterator<Item = &'a Compound>,
    companion: fn(&Compound) -> bool,
) -> (usize, usize, usize) {
    upgrades.fold((0, 0, 0), |(total, compression, matched), upgrade| {
        (
            total + 1,
            compression + usize::from(is_upgrade(upgrade)),
            matched + usize::from(companion(upgrade)),
        )
    })
}

fn feeding_pair<'a>(upgrades: impl Iterator<Item = &'a Compound>) -> (usize, usize, usize) {
    consumable_pair(upgrades, feeding_upgrade)
}

fn alchemy_pair<'a>(upgrades: impl Iterator<Item = &'a Compound>) -> (usize, usize, usize) {
    consumable_pair(upgrades, alchemy_upgrade)
}

// Each independently admitted Compression consumable family is precisely
// one paid wrapper of each type. No third or combined consumable wrapper.
fn consumable_pair_allowed((total, compression, matched): (usize, usize, usize)) -> bool {
    compression == 0 || matched == 0 || (total, compression, matched) == (2, 1, 1)
}

pub(crate) fn feeding_pair_allowed<'a>(upgrades: impl Iterator<Item = &'a Compound>) -> bool {
    consumable_pair_allowed(feeding_pair(upgrades))
}

pub(crate) fn alchemy_pair_allowed<'a>(upgrades: impl Iterator<Item = &'a Compound>) -> bool {
    consumable_pair_allowed(alchemy_pair(upgrades))
}

fn saved_upgrades(data: &Compound) -> impl Iterator<Item = &Compound> {
    stack_upgrades::installed(data).iter().filter_map(|entry| {
        if let Value::Compound(upgrade) = entry {
            Some(upgrade)
        } else {
            None
        }
    })
}

// Each newly admitted consumable pair requires both complete paid raw
// wrappers. Preserve historical single-compression and other auxiliaries.
fn paid_consumable_pair(
    data: &Compound,
    (total, compression, matched): (usize, usize, usize),
) -> bool {
    if compression == 0 || matched == 0 {
        return true;
    }
    (total, compression, matched) == (2, 1, 1)
        && saved_upgrades(data).all(|upgrade| {
            matches!(upgrade.get("Slot"), Some(Value::Byte(_)))
                && upgrade.get("count") == Some(&Value::Int(1))
        })
}

fn paid_feeding_pair(data: &Compound) -> bool {
    paid_consumable_pair(data, feeding_pair(saved_upgrades(data)))
}

fn paid_alchemy_pair(data: &Compound) -> bool {
    paid_consumable_pair(data, alchemy_pair(saved_upgrades(data)))
}

pub(crate) fn has_placed_auxiliary_upgrades(data: &Compound) -> bool {
    stack_upgrades::installed(data)
        .iter()
        .any(|entry| matches!(entry, Value::Compound(stack) if placed_auxiliary_upgrade(stack)))
}

/// Ordinary auxiliary upgrades require this additional raw physical ownership
/// check. Generic legacy upgrade-list decoding remains unchanged.
pub(crate) fn paid_auxiliary_slots(data: &Compound, bound: usize) -> bool {
    stack_upgrades::installed(data).iter().all(|entry| {
        let Value::Compound(stack) = entry else {
            return true;
        };
        !placed_auxiliary_upgrade(stack)
            || matches!(
                (stack.get("Slot"), stack.get("count")),
                (Some(Value::Byte(slot)), Some(Value::Int(1)))
                    if usize::from(slot.cast_unsigned()) < bound
            )
    })
}

// Do not change the general partition compatibility rule used by paired or
// portable carriers. A provisional menu route still needs the live cell check.
pub(crate) fn accepts_placed_auxiliary(view: crate::View, stack: &Compound) -> bool {
    view.compression
        && view.partner == 0
        && (view.kind == crate::upgrade_limits::Kind::Barrel && placed_auxiliary_upgrade(stack)
            || passive_shulker::provisional_menu(view, stack))
}

// This predicate describes a live, ordinary cell's data, not authorization to
// reconstruct a portable or linked bank. Inventory carries that separate live
// authority only while operating on the actual, unpaired holder.
pub(crate) fn ordinary_auxiliary_data(data: &Compound) -> bool {
    matches!(
        data.get(crate::packing::PACKED),
        None | Some(Value::Byte(0))
    ) && !crate::infinity::has(data)
        && !crate::linked_storage::is_marked(data)
        && !crate::linked_storage::is_pair_primary(data)
        && !crate::linked_storage::belongs_to_pair(data)
        && !data.contains_key(DOUBLE)
        && !data.contains_key(PAIRED_CAPACITY)
        && paid_auxiliary_slots(data, 10)
        && paid_feeding_pair(data)
        && paid_alchemy_pair(data)
}

pub(crate) fn ordinary_auxiliary_slot_bound(
    storage: &crate::blocks::Storage,
    data: &Compound,
) -> Option<usize> {
    if passive_shulker::is_holder(storage) {
        return passive_shulker::slot_bound(storage, data);
    }
    if storage.family != crate::blocks::Family::Barrel
        || storage.is_limited()
        || !ordinary_auxiliary_data(data)
    {
        return None;
    }
    let bound = crate::upgrade_slots::declared_upgrade_count(storage, data)?;
    (paid_auxiliary_slots(data, bound) && stack_upgrades::read_slots(data, bound).is_some())
        .then_some(bound)
}

pub(crate) fn ordinary_auxiliary_holder(storage: &crate::blocks::Storage, data: &Compound) -> bool {
    ordinary_auxiliary_slot_bound(storage, data).is_some()
}

pub(crate) fn ordinary_auxiliaries(container: &crate::double_chests::Container) -> bool {
    container.storage.family == crate::blocks::Family::Barrel
        && !container.storage.is_limited()
        && container.other.is_none()
        && container.shared_bank_id().is_none()
}

// Ordinary Iron Shulker custody gets only compression layout authority here.
// Each placed workstation must pass its exact paid-pair editor gate below.
// Existing Barrel-specific ticking and other workstation admission stays unchanged.
pub(crate) fn ordinary_layout_authority(container: &crate::double_chests::Container) -> bool {
    ordinary_auxiliaries(container)
        || passive_shulker::is_holder(container.storage)
            && container.other.is_none()
            && container.shared_bank_id().is_none()
}

/// Only an actual live ordinary default Iron Shulker with the exact paid
/// Compression + Crafting pair may use its existing placed crafting journal.
/// Any carried/linked/paired bank gets no editor grant.
pub(crate) fn admits_ordinary_shulker_crafting(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    passive_shulker::is_holder(container.storage)
        && container.other.is_none()
        && container.shared_bank_id().is_none()
        && inventory.ordinary_auxiliary_layout()
        && passive_shulker::paid_crafting_pair(container.storage, inventory.entity_data())
        && admits_view(container, inventory)
}

/// The exact live ordinary Compression + Stonecutter pair may use the
/// existing placed result/refill journal only with valid local owned state.
/// Passive custody and carried or shared-bank behavior are unchanged.
pub(crate) fn admits_ordinary_shulker_stonecutter(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    passive_shulker::is_holder(container.storage)
        && container.other.is_none()
        && container.shared_bank_id().is_none()
        && inventory.ordinary_auxiliary_layout()
        && passive_shulker::paid_stonecutter_pair(container.storage, inventory.entity_data())
        && admits_view(container, inventory)
}

/// A live ordinary placed holder with the exact bounded two-wrapper
/// combination can quote its edible denominations for the paid food journal.
pub(crate) fn admits_ordinary_feeding(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    ordinary_auxiliaries(container)
        && inventory.ordinary_auxiliary_layout()
        && has_mode(inventory.entity_data())
        && feeding_pair(saved_upgrades(inventory.entity_data())) == (2, 1, 1)
        && admits_view(container, inventory)
}

/// Only the actual ordinary, finite, two-wrapper placed holder can offer a
/// physical potion to the existing native Alchemy transaction.
pub(crate) fn admits_ordinary_alchemy(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    ordinary_auxiliaries(container)
        && inventory.ordinary_auxiliary_layout()
        && has_mode(inventory.entity_data())
        && alchemy_pair(saved_upgrades(inventory.entity_data())) == (2, 1, 1)
        && admits_view(container, inventory)
}

fn layout_compatible_upgrade(stack: &Compound, ordinary_auxiliaries: bool) -> bool {
    compatible_upgrade(stack) || ordinary_auxiliaries && placed_auxiliary_upgrade(stack)
}

fn compatible_menu_upgrade(stack: &Compound) -> bool {
    layout_compatible_upgrade(stack, true)
}

/// The physical stack in each upgrade slot owns its range until removed.
fn prepare(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    before: &[Option<Compound>],
    after: &[Option<Compound>],
    allow_auxiliaries: bool,
) -> Option<()> {
    let had_mode = has_mode(inventory.entity_data());
    let auxiliary_slots = allow_auxiliaries
        .then(|| inventory.ordinary_auxiliary_slots())
        .flatten();
    let allow_auxiliaries = auxiliary_slots.is_some();
    if passive_shulker::is_holder(storage)
        && after.iter().flatten().any(placed_auxiliary_upgrade)
        && (!allow_auxiliaries
            || !passive_shulker::allows_slots(after.iter().flatten())
            || !had_mode && config().width != DEFAULT_MAX)
    {
        return None;
    }
    let invalid_auxiliary = |(index, slot): (usize, &Option<Compound>)| {
        slot.as_ref().is_some_and(|s| {
            placed_auxiliary_upgrade(s)
                && (auxiliary_slots.is_none_or(|bound| index >= bound)
                    || s.get("count") != Some(&Value::Int(1)))
        })
    };
    if storage.is_limited()
        || before.len() != after.len()
        || before.iter().enumerate().any(invalid_auxiliary)
        || after.iter().enumerate().any(invalid_auxiliary)
        || !feeding_pair_allowed(after.iter().flatten())
        || !alchemy_pair_allowed(after.iter().flatten())
        || after.iter().flatten().any(|s| {
            s.get("count") != Some(&Value::Int(1))
                || !layout_compatible_upgrade(s, allow_auxiliaries)
        })
        || !crate::upgrade_limits::allows_transition(
            crate::upgrade_limits::Kind::of(storage).name(),
            before,
            after,
        )
    {
        return None;
    }
    let prior_extent = floor::historical_capacity(storage, inventory.entity_data());
    let mut parts = if had_mode {
        partitions::Layout::load(
            inventory.entity_data(),
            before,
            prior_extent.max(inventory.capacity()),
            allow_auxiliaries,
        )?
    } else {
        if before.iter().flatten().any(|s| {
            !(accepts_beside_partition(s) || allow_auxiliaries && placed_auxiliary_upgrade(s))
        }) {
            return None;
        }
        partitions::Layout::default()
    };
    // Removing an upgrade only releases its range; ordinary physical stock stays.
    parts.0.retain(|p| before[p.owner] == after[p.owner]);
    let limit = stack_upgrades::proposed_limit(storage, after);
    if limit < stack_upgrades::base_limit(storage, inventory.entity_data())
        && !stack_upgrades::fits(inventory, limit)
    {
        return None;
    }
    let capacity = inventory.capacity();
    for (owner, stack) in after.iter().enumerate() {
        if !stack.as_ref().is_some_and(is_upgrade) || parts.0.iter().any(|p| p.owner == owner) {
            continue;
        }
        if crate::locking::is_locked(inventory.entity_data()) {
            return None;
        }
        let part = parts.first_space(owner, config().width, capacity)?;
        if part
            .range()
            .any(|i| crate::locking::reserved(inventory.entity_data(), i).is_some())
        {
            return None;
        }
        let craft = crafting::require().ok()?;
        craft.require_match_placement().ok()?;
        let bank = inventory.page_stacks(part.range())?;
        if let Some(anchor) = bank_anchor(inventory, part.start, &bank)? {
            let chain = resolve(craft, world, anchor)?.within(part.len);
            validate_memory(inventory, &chain, part.start, part.len)?;
            projected(&chain, &bank, limit)?;
        }
        parts.0.push(part);
        parts.0.sort_unstable_by_key(|p| p.start);
    }
    let above_live_capacity = parts.0.iter().any(|part| part.range().end > capacity);
    parts.save(inventory.entity_data_mut());
    if above_live_capacity {
        // Keep the paid wrappers when splitting clips part of their range.
        mark_joined(inventory.entity_data_mut(), prior_extent);
    }
    Some(())
}

/// The released join leaves each half's physical cargo in its own slot range.
/// An upgrade moved from the left runs its add lifecycle on the new primary.
pub(crate) fn rebind_on_join(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    left: &mut Compound,
    right: &mut Compound,
) -> Option<bool> {
    let (left_mode, right_mode) = (has_mode(left), has_mode(right));
    if !left_mode && !right_mode {
        return Some(false);
    }
    if left_mode && right_mode
        || crate::links::controller_in(left).is_some()
        || crate::links::controller_in(right).is_some()
    {
        return None;
    }
    let installed_owner = if left_mode { &*left } else { &*right };
    if !active(storage, installed_owner) {
        return None;
    }
    if !left_mode {
        // The existing primary keeps its actual ranges, including a hole left
        // by a removed wrapper. Do not run its add lifecycle a second time.
        if has_ranges(right) {
            let capacity = crate::upgrade_slots::inventory_count(storage, left)
                + crate::upgrade_slots::inventory_count(storage, right);
            mark_joined(right, capacity);
            return Some(true);
        }
        return Some(false);
    }
    // The released secondary moves each physical upgrade to the same upgrade
    // slot on the primary. Its old cargo remains in the secondary's physical
    // tail. Re-running each wrapper's onAdded allocates against the actual main.
    let count = crate::upgrade_slots::count(storage, right);
    let before = stack_upgrades::read_slots(right, count)?;
    let after = stack_upgrades::read_slots(left, count)?;
    let mut destination = Inventory::read_storage(&fastnbt::to_bytes(&*right).ok()?, storage)?;
    destination.append(Inventory::read_storage(
        &fastnbt::to_bytes(&*left).ok()?,
        storage,
    )?);
    prepare(world, storage, &mut destination, &before, &after, false)?;
    let capacity = destination.capacity();
    mark_joined(destination.entity_data_mut(), capacity);
    for key in [
        PHYSICAL_MODE,
        BANK_SIZE,
        floor::PARTS,
        DOUBLE,
        PAIRED_CAPACITY,
    ] {
        left.remove(key);
        if let Some(value) = destination.entity_data().get(key) {
            right.insert(key.into(), value.clone());
        } else {
            right.remove(key);
        }
    }
    Some(true)
}

/// The paid wrapper lives on an ordinary primary, but its inventory view spans both halves.
fn owns_partition(container: &crate::double_chests::Container, width: usize) -> bool {
    container.slots() >= width
        && match &container.other {
            Some((side, other)) => {
                !blocks_fallback(&other.nbt)
                    && if let Some(bank) = container.shared_bank() {
                        // Container::load already verifies that both empty shells
                        // carry the same member. Check its enrolled geometry too.
                        bank.owns_pair(container.position, *side)
                    } else {
                        !crate::linked_storage::has_marker(&other.nbt)
                            && crate::links::controller_of(&other.nbt).is_none()
                    }
            }
            None => !crate::double_chests::is_double(container.snapshot.state),
        }
}

pub(crate) fn admits_view(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    admits_view_in(
        container,
        inventory,
        ordinary_layout_authority(container) && inventory.ordinary_auxiliary_layout(),
    )
}

/// A live workstation-bearing cell is not by that fact admitted as a portable
/// or canonical linked compression bank. Keep those transitions on the old
/// strict partition decoder until their own released behavior is implemented.
pub(crate) fn admits_transfer(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    admits_view_in(container, inventory, false)
}

fn admits_view_in(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
    ordinary_auxiliaries: bool,
) -> bool {
    active_for_capacity_in(
        container.storage,
        inventory.entity_data(),
        inventory.capacity(),
        ordinary_auxiliaries,
    ) && layout(inventory.entity_data(), ordinary_auxiliaries)
        .map(|parts| parts.within(inventory.capacity()))
        .is_some_and(|parts| {
            parts
                .0
                .iter()
                .all(|p| owns_partition(container, p.range().end))
        })
}

pub(crate) fn install_menu(
    world: World<'_>,
    container: &crate::double_chests::Container,
    inventory: &mut Inventory,
    before: &[Option<Compound>],
    after: &[Option<Compound>],
) -> Option<()> {
    if !owns_partition(container, 1) {
        return None;
    }
    prepare(
        world,
        container.storage,
        inventory,
        before,
        after,
        ordinary_layout_authority(container),
    )?;
    if container.other.is_some() && container.shared_bank().is_none() {
        mark_joined(inventory.entity_data_mut(), container.slots());
    }
    Some(())
}

pub(crate) fn install(
    event: &moddedmc_api::interaction::UseBlock<'_>,
    storage: &crate::blocks::Storage,
    snapshot: &moddedmc_api::content::EntitySnapshot,
) -> Option<moddedmc_api::interaction::BlockUseResult> {
    use moddedmc_api::interaction::BlockUseResult;
    if !event.with_item || storage.family != crate::blocks::Family::Barrel {
        return None;
    }
    let hand = event.stack.read()?;
    let mut upgrade = decode_stack(&hand)?;
    let ground = ground_upgrade(&upgrade);
    let hopper = crate::hopper_upgrades::is_upgrade(&upgrade);
    let cooking = cooking_upgrade(&upgrade);
    let feeding = feeding_upgrade(&upgrade);
    let alchemy = alchemy_upgrade(&upgrade) || is_upgrade(&upgrade);
    let auxiliary = placed_auxiliary_upgrade(&upgrade);
    if !(is_upgrade(&upgrade)
        || (io_filter(&upgrade)
            || ground
            || hopper
            || void_upgrade(&upgrade)
            || cooking
            || auxiliary)
            && blocks_fallback(&snapshot.nbt))
    {
        return None;
    }
    let install = || {
        if event.creative
            || !event.main_hand
            || !event.player?.may_build()
            || !crate::within_storage_reach(&event.player?.as_player()?, event.position)
            || event.face != crate::limited::Direction::read(event.state)?.front
            || snapshot.state != event.state
        {
            return None;
        }
        let Value::Int(count) = upgrade.insert("count".into(), Value::Int(1))? else {
            return None;
        };
        if count <= 0 {
            return None;
        }
        let mut inventory = Inventory::read_storage(&snapshot.nbt, storage)?;
        // This snapshot is the actual live ordinary block used by this paid hand
        // transaction, not a carried or linked bank.
        inventory.admit_ordinary_auxiliary_layout(storage, &snapshot.nbt);
        let configured = crate::upgrade_slots::count(storage, inventory.entity_data());
        if configured == 0 || crate::links::controller_of(&snapshot.nbt).is_some() {
            return None;
        }
        let before = crate::stack_upgrades::read_slots(inventory.entity_data(), configured)?;
        let mut slots = before.clone();
        *slots.iter_mut().find(|slot| slot.is_none())? = Some(upgrade);
        prepare(event.world, storage, &mut inventory, &before, &slots, true)?;
        crate::stack_upgrades::write_slots(inventory.entity_data_mut(), slots);
        let remainder = crate::limited::remainder(&hand, count - 1)?;
        Some(event.compare_hand_block(&hand, &remainder, snapshot, &inventory.encode()?))
    };
    Some(if install().unwrap_or(false) {
        if ground {
            crate::magnets::changed(event.world, event.position);
        }
        if hopper {
            crate::hopper_upgrades::changed(event.world, event.position);
        }
        if cooking {
            crate::cooking::changed(event.world, event.position);
        }
        if feeding {
            crate::feeding::changed(event.world, event.position);
        }
        if alchemy {
            crate::alchemy::changed(event.world, event.position);
        }
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

/// Apply an ordinary-slot edit without treating a compressed quote as stock.
/// Supported compatible upgrades and cargo remain one paid edit.
pub(crate) struct MenuChange {
    pub(crate) view: bool,
    pub(crate) ground: bool,
    pub(crate) hopper: bool,
    pub(crate) cooking: bool,
    pub(crate) feeding: bool,
    pub(crate) alchemy: bool,
    pub(crate) voided: bool,
}

pub(crate) fn change(
    event: &mut moddedmc_api::inventory_menu::ManagedChange<'_>,
    container: &crate::double_chests::Container,
    page: crate::pages::Page,
    view: crate::View,
    mut inventory: Inventory,
) -> Option<MenuChange> {
    if !admits_view(container, &inventory) || event.change.slots().len() != page.menu_slots() {
        return None;
    }
    let expected = event.change.before_slots()?.collect::<Vec<_>>();
    let actual = event.change.slots().collect::<Vec<_>>();
    let projected = view.menu_stacks(Some(event.change.world), page, &inventory)?;
    let matches = |slot: usize, actual: Option<&[u8]>| match (
        projected.get(slot).and_then(Option::as_deref),
        actual,
    ) {
        (Some(old), Some(new)) => decode_stack(old) == decode_stack(new),
        (None, None) => true,
        _ => false,
    };
    for (local, absolute) in page.range().enumerate() {
        if view.compression_mask & (1 << local) != 0 {
            if !matches(local, expected[local]) || !matches(local, actual[local]) {
                return None;
            }
        } else {
            inventory.replace_exact_page(
                absolute..absolute + 1,
                [expected[local]].into_iter(),
                [actual[local]].into_iter(),
            )?;
        }
    }
    let slots = usize::from(view.upgrade_slots);
    let saved = stack_upgrades::read_slots(inventory.entity_data(), slots)?;
    let after = stack_upgrades::checked_slots(
        view.kind.name(),
        &saved,
        expected
            .iter()
            .copied()
            .skip(usize::from(view.upgrade_start))
            .take(slots),
        event
            .change
            .slots()
            .skip(usize::from(view.upgrade_start))
            .take(slots),
        compatible_menu_upgrade,
    )?;
    let world = event.change.world;
    let changed = |kind: fn(&Compound) -> bool| {
        saved.iter().zip(&after).any(|(old, new)| {
            old != new && (old.as_ref().is_some_and(kind) || new.as_ref().is_some_and(kind))
        })
    };
    let mut change = MenuChange {
        view: false,
        ground: changed(ground_upgrade),
        hopper: changed(crate::hopper_upgrades::is_upgrade),
        cooking: changed(cooking_upgrade),
        feeding: changed(feeding_upgrade),
        alchemy: changed(alchemy_upgrade) || changed(is_upgrade),
        voided: false,
    };
    if after != saved {
        if !alchemy_pair_allowed(after.iter().flatten()) {
            return None;
        }
        let old = layout(
            inventory.entity_data(),
            inventory.ordinary_auxiliary_layout(),
        )?;
        let limit = stack_upgrades::proposed_limit(container.storage, &after);
        // Resize only the partitions already installed using their own physical items.
        resize(world, &mut inventory, view.base_limit, limit)?;
        prepare(
            world,
            container.storage,
            &mut inventory,
            &saved,
            &after,
            ordinary_layout_authority(container),
        )?;
        change.view = view.base_limit != limit
            || old.0.iter().any(|p| saved[p.owner] != after[p.owner])
            || after
                .iter()
                .enumerate()
                .any(|(i, s)| s.as_ref().is_some_and(is_upgrade) && s != &saved[i]);
        if container.other.is_some() && container.shared_bank().is_none() {
            mark_joined(inventory.entity_data_mut(), container.slots());
        }
        stack_upgrades::write_slots(inventory.entity_data_mut(), after);
    }
    for (local, absolute) in page.range().enumerate() {
        if view.compression_mask & (1 << local) == 0
            && let Some(new) = actual[local].filter(|new| Some(*new) != expected[local])
            && crate::voiding::gui(&inventory, container.storage, new)
        {
            change.voided |= inventory.clear_slot(absolute);
        }
    }
    event
        .commit_external(|| container.commit(world, inventory))
        .then_some(change)
}

/// The released partition updates its physical denomination counts on a base
/// slot limit change. Refuse a shrink that would strand actual saved stacks.
pub(crate) fn resize(
    world: World<'_>,
    inventory: &mut Inventory,
    old_limit: u32,
    limit: u32,
) -> Option<()> {
    if limit == old_limit {
        return Some(());
    }
    if limit < old_limit && !stack_upgrades::fits(inventory, limit) {
        return None;
    }
    for part in live_layout(inventory)?.0 {
        let bank = inventory.page_stacks(part.range())?;
        let Some(anchor) = bank_anchor(inventory, part.start, &bank)? else {
            continue;
        };
        let chain = resolve(crafting::require().ok()?, world, anchor)?.within(part.len);
        validate_memory(inventory, &chain, part.start, part.len)?;
        let (_, rungs) = projected(&chain, &bank, limit)?;
        let next = compression_ledger::repack(&rungs)?;
        let replacement = chain
            .items
            .into_iter()
            .zip(next)
            .map(|(mut item, count)| {
                if count == 0 {
                    return Some(None);
                }
                item.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
                Some(Some(fastnbt::to_bytes(&item).ok()?))
            })
            .collect::<Option<Vec<_>>>()?;
        let len = replacement.len();
        inventory.replace_exact_page(
            part.start..part.start + len,
            bank[..len].iter().map(Option::as_deref),
            replacement.iter().map(Option::as_deref),
        )?;
    }
    Some(())
}

// Match position candidates against the open incarnation, as page controls do.
pub(crate) fn action_mask(slot: usize) -> u64 {
    ((slot as u64) + 1) << 58
}

pub(crate) fn controls(
    pos: moddedmc_api::Pos,
    mask: u64,
) -> Vec<moddedmc_api::inventory_menu::Control> {
    (0..crate::pages::MAX_MENU_SLOTS)
        .filter(|slot| mask & (1 << slot) != 0)
        .map(|slot| moddedmc_api::inventory_menu::Control {
            slot: slot as u8,
            tag: crate::pages::pack_position(pos) ^ action_mask(slot),
        })
        .collect()
}

/// A GUI-reported change may update several equivalent views of one real
/// partition. Void rechecks only those changed denominations, and each debit
/// is quoted again after the previous one so aliases cannot spend twice.
fn void_changed_denominations(
    world: World<'_>,
    inventory: &mut Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    part: partitions::Part,
    before: &[Option<Vec<u8>>],
) -> Option<()> {
    if !crate::voiding::installed(inventory) {
        return Some(());
    }
    let after = inventory.page_stacks(part.range())?;
    let Some(anchor) = bank_anchor(inventory, part.start, &after)? else {
        return Some(());
    };
    let chain = resolve(crafting::require().ok()?, world, anchor)?.within(part.len);
    validate_memory(inventory, &chain, part.start, part.len)?;
    let (old_counts, _) = projected(&chain, before, base)?;
    let (new_counts, _) = projected(&chain, &after, base)?;
    for (slot, (&old, &new)) in old_counts.iter().zip(&new_counts).enumerate() {
        if old == new
            || new == 0
            || !crate::voiding::gui(inventory, storage, &chain.templates[slot])
        {
            continue;
        }
        let live = inventory.page_stacks(part.range())?;
        let (counts, _) = projected(&chain, &live, base)?;
        let amount = counts[slot];
        if amount != 0 {
            let mut quote = chain.items[slot].clone();
            quote.insert("count".into(), Value::Int(i32::try_from(amount).ok()?));
            let raw = fastnbt::to_bytes(&quote).ok()?;
            let removed = apply_chain(
                inventory,
                part.start,
                &chain,
                &live,
                base,
                (slot, &raw),
                Direction::Extract,
            )?;
            if plain(&removed)?.1 != amount {
                return None;
            }
        }
    }
    Some(())
}

/// The release checks a matching item anywhere in the storage for an empty
/// target before it tries to exchange or insert. A projected denomination is
/// an available sample, not another payout or a second source of stock.
fn slot_overflow_match(
    world: World<'_>,
    inventory: &Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    resource: &Compound,
    gui: bool,
) -> bool {
    crate::voiding::slot_overflow_match_with(inventory, storage, resource, gui, |settings, id| {
        projected_overflow_match(world, inventory, base, resource, settings, id)
    })
}

fn projected_overflow_match(
    world: World<'_>,
    inventory: &Inventory,
    base: u32,
    resource: &Compound,
    settings: &Compound,
    id: &str,
) -> bool {
    live_layout(inventory).is_some_and(|parts| {
        parts.0.into_iter().any(|part| {
            projection(world, inventory, base, part.range(), false).is_some_and(|stacks| {
                stacks
                    .into_iter()
                    .flatten()
                    .filter_map(|raw| decode_stack(&raw))
                    .any(|sample| {
                        crate::filters::item_id(&sample) == Some(id)
                            && crate::filters::matches_sample(settings, resource, id, &sample)
                    })
            })
        })
    })
}

fn offer_projected_cursor(
    world: World<'_>,
    inventory: &mut Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    target: (partitions::Part, usize),
    raw: &[u8],
    ordinary_cursor: bool,
) -> Option<Vec<u8>> {
    let (part, selected) = target;
    let (input, amount) = plain(raw)?;
    let bank = inventory.page_stacks(part.range())?;
    let anchor = bank_anchor(inventory, part.start, &bank)?;
    if anchor.is_none() && selected != 0 {
        return None;
    }
    let occupied = anchor.is_some();
    let chain = resolve(
        crafting::require().ok()?,
        world,
        anchor.unwrap_or_else(|| input.clone()),
    )?
    .within(part.len);
    validate_memory(inventory, &chain, part.start, part.len)?;
    let slot = chain.items.iter().position(|item| *item == input)?;
    if occupied && slot != selected {
        return None;
    }
    let (counts, rungs) = projected(&chain, &bank, base)?;
    if counts[slot] == 0 {
        let discard = if ordinary_cursor {
            // The same released GUI empty-target tracker applies to this
            // real cursor payer. Both strict flags require actual fullness.
            let info = crate::API.get()?.stacks.info(raw)?;
            let limit = stack_limit(base, raw, info.max_count);
            empty_hotbar_overflow_match(world, inventory, storage, base, limit, raw, &input)
        } else {
            slot_overflow_match(world, inventory, storage, base, &input, true)
        };
        if discard {
            return Some(Vec::new());
        }
    }
    let accepted = compression_ledger::insert(&rungs, slot, amount).map_or(0, |quote| quote.moved);
    let discard_remainder = counts[slot] != 0
        && crate::voiding::matches(
            inventory,
            storage,
            &input,
            crate::filters::VoidMode::SlotOverflow,
            true,
        );
    if accepted == 0 && !discard_remainder {
        return None;
    }
    if accepted != 0
        && plain(&apply_chain(
            inventory,
            part.start,
            &chain,
            &bank,
            base,
            (slot, raw),
            Direction::Insert,
        )?)?
        .1 != accepted
    {
        return None;
    }
    let remaining = if discard_remainder {
        0
    } else {
        amount - accepted
    };
    crate::limited::remainder(raw, i32::try_from(remaining).ok()?)
}

fn rung_offer(chain: &Chain, slot: usize, amount: u32) -> Option<Vec<u8>> {
    let mut stack = chain.items.get(slot)?.clone();
    stack.insert("count".into(), Value::Int(i32::try_from(amount).ok()?));
    fastnbt::to_bytes(&stack).ok()
}

/// An unformed range has no calculated ItemResource at any of its reserved
/// rungs. Core checks mayPlace first, then the GUI Slot Overflow response
/// before ever trying to form a compression family. This only authorizes a
/// complete discard, never storage of a marked resource in a plain bank.
fn undefined_hotbar_rung(
    inventory: &Inventory,
    part: partitions::Part,
    slot: usize,
    resource: &Compound,
) -> bool {
    let Some(absolute) = part.start.checked_add(slot) else {
        return false;
    };
    if slot >= part.len
        || crate::locking::is_locked(inventory.entity_data())
        || part
            .range()
            .any(|index| crate::locking::reserved(inventory.entity_data(), index).is_some())
        || !crate::memory::allows(inventory.entity_data(), absolute, resource)
    {
        return false;
    }
    inventory
        .page_stacks(part.range())
        .is_some_and(|bank| bank_anchor(inventory, part.start, &bank) == Some(None))
}

fn undefined_hotbar_overflow(
    world: World<'_>,
    inventory: &Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    part: partitions::Part,
    slot: usize,
    source: &[u8],
) -> bool {
    let Some(resource) = decode_stack(source) else {
        return false;
    };
    let Some(id) = crate::filters::item_id(&resource) else {
        return false;
    };
    let Some(Value::Int(count)) = resource.get("count") else {
        return false;
    };
    let Some(info) = crate::API.get().and_then(|api| api.stacks.info(source)) else {
        return false;
    };
    if id == "minecraft:air"
        || !crate::resource_id(id)
        || u32::try_from(*count).ok() != Some(info.count)
        || info.count == 0
        || info.count > info.max_count
        || !crate::shulkers::accepts(storage, source)
        || !undefined_hotbar_rung(inventory, part, slot, &resource)
    {
        return false;
    }
    // Both matching flags select the released exact full-stack tracker.
    // Never use a clipped projected display or a partial ordinary reserve
    // as proof of fullness. The existing cumulative typed quote is exact.
    let limit = stack_limit(base, source, info.max_count);
    empty_hotbar_overflow_match(world, inventory, storage, base, limit, source, &resource)
}

/// Share Core's one-wrapper empty-target tracker for undefined and defined
/// rungs, using the true native physical/projected capacity for strict flags.
fn empty_hotbar_overflow_match(
    world: World<'_>,
    inventory: &Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    limit: u32,
    source: &[u8],
    resource: &Compound,
) -> bool {
    crate::voiding::empty_hotbar_slot_overflow(
        inventory,
        storage,
        resource,
        || full_variant(world, inventory, base, limit, source, resource).unwrap_or(false),
        |settings, id| projected_overflow_match(world, inventory, base, resource, settings, id),
    )
}

fn offer_projected_hotbar(
    world: World<'_>,
    inventory: &mut Inventory,
    storage: &crate::blocks::Storage,
    base: u32,
    target: (partitions::Part, usize),
    source: &[u8],
    ordinary_number_key: bool,
) -> Option<Vec<u8>> {
    let (part, slot) = target;
    let (item, amount) = plain(source)?;
    let bank = inventory.page_stacks(part.range())?;
    let anchor = bank_anchor(inventory, part.start, &bank)?;
    if anchor.is_none() && slot != 0 {
        return None;
    }
    let occupied = anchor.is_some();
    let chain = resolve(
        crafting::require().ok()?,
        world,
        anchor.unwrap_or_else(|| item.clone()),
    )?
    .within(part.len);
    validate_memory(inventory, &chain, part.start, part.len)?;
    let rung = chain.items.iter().position(|entry| *entry == item)?;
    if occupied && rung != slot {
        return None;
    }
    let slot = rung;
    let (counts, rungs) = projected(&chain, &bank, base)?;
    let count = *counts.get(slot)?;
    if count == 0 {
        let discard = if ordinary_number_key {
            let resource = decode_stack(source)?;
            let info = crate::API.get()?.stacks.info(source)?;
            if info.count != amount || info.count == 0 || info.count > info.max_count {
                return None;
            }
            let limit = stack_limit(base, source, info.max_count);
            empty_hotbar_overflow_match(world, inventory, storage, base, limit, source, &resource)
        } else {
            // Offhand, paired and linked routes retain their existing tracker.
            slot_overflow_match(world, inventory, storage, base, &item, true)
        };
        if discard {
            return Some(Vec::new());
        }
        let inserted = apply_chain(
            inventory,
            part.start,
            &chain,
            &bank,
            base,
            (slot, source),
            Direction::Insert,
        )?;
        let remaining = amount.checked_sub(plain(&inserted)?.1)?;
        return crate::limited::remainder(source, i32::try_from(remaining).ok()?);
    }
    let capacity = *compression_ledger::projected_capacity(&rungs)?.get(slot)?;
    let retained = if crate::voiding::matches(
        inventory,
        storage,
        &item,
        crate::filters::VoidMode::SlotOverflow,
        true,
    ) {
        amount.min(capacity.saturating_sub(count))
    } else {
        amount
    };
    if retained == 0 {
        return Some(Vec::new());
    }
    let native = crate::API
        .get()?
        .stacks
        .info(chain.templates.get(slot)?)?
        .max_count;
    if count > native {
        // The released menu checks overflow before refusing to swap an oversized payout.
        return (retained < amount).then(|| rung_offer(&chain, slot, retained))?;
    }
    if retained > capacity {
        // The split case would also have to settle a different player slot or ground drop.
        return None;
    }
    let old = rung_offer(&chain, slot, count)?;
    let removed = apply_chain(
        inventory,
        part.start,
        &chain,
        &bank,
        base,
        (slot, &old),
        Direction::Extract,
    )?;
    if plain(&removed)?.1 != count {
        return None;
    }
    let bank = inventory.page_stacks(part.range())?;
    let incoming = rung_offer(&chain, slot, retained)?;
    let stored = apply_chain(
        inventory,
        part.start,
        &chain,
        &bank,
        base,
        (slot, &incoming),
        Direction::Insert,
    )?;
    (plain(&stored)?.1 == retained).then_some(removed)
}

pub(crate) enum Gesture<'a> {
    Cursor(Option<moddedmc_api::inventory_menu::CursorDebitTicket>),
    Hotbar {
        press: moddedmc_api::inventory_menu::HotbarPress<'a>,
        ticket: Option<moddedmc_api::inventory_menu::HotbarDebitTicket>,
    },
}

pub(crate) fn exchange(
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    actor: moddedmc_api::entities::Entity<'_>,
    container: &crate::double_chests::Container,
    page: crate::pages::Page,
    slot: usize,
    gesture: Gesture<'_>,
) -> Option<()> {
    use moddedmc_api::{inventory_menu, mobs, multi_entity_cas, player_transactions};
    let view = container.view(page);
    if !view.compression
        || container.lid_blocked(world)
        || !view.reachable(player)
        || slot >= page.item_count()
        || view.compression_mask & (1 << slot) == 0
        || mobs::require().ok()?.game_mode(actor)? != 0
    {
        return None;
    }
    let menu = *crate::MENU.get()?;
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, view.menu_id())?;
    let before = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(actor)?;
    if before.cursor != cursor {
        return None;
    }
    let (hotbar, cursor_ticket) = match gesture {
        Gesture::Cursor(ticket) => (None, ticket),
        Gesture::Hotbar { press, ticket }
            if cursor.is_empty()
                && before.slots.get(usize::from(press.slot))?.as_slice() == press.stack =>
        {
            (Some((press, ticket)), None)
        }
        Gesture::Hotbar { .. } => return None,
    };
    let source = hotbar.map_or(cursor.as_slice(), |(press, _)| press.stack);
    let mut inventory = container.inventory()?;
    if !admits_view(container, &inventory) {
        return None;
    }
    let absolute = page.range().start + slot;
    let part = live_layout(&inventory)?
        .0
        .into_iter()
        .find(|p| p.range().contains(&absolute))?;
    let slot = absolute - part.start;
    let bank = inventory.page_stacks(part.range())?;
    let after = if source.is_empty() {
        let chain = resolve(
            crafting::require().ok()?,
            world,
            plain(bank.iter().find_map(Option::as_deref)?)?.0,
        )?
        .within(part.len);
        validate_memory(&inventory, &chain, part.start, part.len)?;
        let (counts, _) = projected(&chain, &bank, view.base_limit)?;
        let native = crate::API
            .get()?
            .stacks
            .info(chain.templates.get(slot)?)?
            .max_count;
        let amount = (*counts.get(slot)?).min(native);
        let exact = rung_offer(&chain, slot, amount)?;
        apply_chain(
            &mut inventory,
            part.start,
            &chain,
            &bank,
            view.base_limit,
            (slot, &exact),
            Direction::Extract,
        )?
    } else if let Some((press, _)) = hotbar {
        let ordinary_number_key =
            press.slot < 9 && container.other.is_none() && container.shared_bank().is_none();
        if ordinary_number_key
            && undefined_hotbar_overflow(
                world,
                &inventory,
                container.storage,
                view.base_limit,
                part,
                slot,
                source,
            )
        {
            // Only the already admitted physical hotbar offer is consumed.
            // No chain, memory slot or backing item is created.
            Vec::new()
        } else {
            offer_projected_hotbar(
                world,
                &mut inventory,
                container.storage,
                view.base_limit,
                (part, slot),
                source,
                ordinary_number_key,
            )?
        }
    } else {
        offer_projected_cursor(
            world,
            &mut inventory,
            container.storage,
            view.base_limit,
            (part, slot),
            source,
            container.other.is_none() && container.shared_bank().is_none(),
        )?
    };
    void_changed_denominations(
        world,
        &mut inventory,
        container.storage,
        view.base_limit,
        part,
        &bank,
    )?;
    let selected = before.slots.get(usize::from(before.selected))?;
    let mut slots = vec![player_transactions::SlotEdit {
        slot: u32::from(before.selected),
        expected: selected,
        replacement: selected,
    }];
    let mut debit = cursor_ticket.map(|ticket| crate::linked_storage::MenuDebitOffer::Cursor {
        ticket,
        selected_stack: selected,
    });
    if let Some((press, ticket)) = hotbar {
        let payer = || player_transactions::SlotEdit {
            slot: u32::from(press.slot),
            expected: press.stack,
            replacement: &after,
        };
        debit = ticket.map(|ticket| crate::linked_storage::MenuDebitOffer::Hotbar {
            ticket,
            payer: payer(),
            selected_stack: selected,
        });
        if press.slot == before.selected {
            slots[0] = payer();
        } else {
            slots.push(payer());
        }
    }
    let edit = multi_entity_cas::MenuEdit {
        menu: (menu, view.menu_id()),
        selected: before.selected,
        cursor: player_transactions::StackEdit {
            expected: &cursor,
            replacement: if hotbar.is_some() { &cursor } else { &after },
        },
        slots: &slots,
        cells: &[],
        archive: None,
        drops: &[],
    };
    let committed = if let Some(bank) = container.shared_bank() {
        bank.commit_menu_cursor(world, actor, container, inventory, edit, debit)?
    } else {
        let cas = multi_entity_cas::require_menu().ok()?;
        container.commit_with(inventory, |cells| {
            cas.compare(world, actor, multi_entity_cas::MenuEdit { cells, ..edit })
        })
    };
    if !committed {
        return None;
    }
    container.update_comparators(world);
    crate::pages::schedule_refresh(world, container.position);
    Some(())
}

const DEFAULT_REVERSES: [(&str, u32, &str); 10] = [
    ("glowstone", 4, "glowstone_dust"),
    ("quartz_block", 4, "quartz"),
    ("clay", 4, "clay_ball"),
    ("snow_block", 4, "snowball"),
    ("bricks", 4, "brick"),
    ("nether_bricks", 4, "nether_brick"),
    ("nether_wart_block", 9, "nether_wart"),
    ("melon", 9, "melon_slice"),
    ("packed_ice", 9, "ice"),
    ("blue_ice", 9, "packed_ice"),
];

struct Chain {
    templates: Vec<Vec<u8>>,
    ratios: Vec<u32>,
    items: Vec<Compound>,
}

impl Chain {
    fn within(mut self, width: usize) -> Self {
        self.templates.truncate(width);
        self.ratios.truncate(width);
        self.items.truncate(width);
        self
    }
}

fn plain(raw: &[u8]) -> Option<(Compound, u32)> {
    let mut item = decode_stack(raw)?;
    let Value::Int(count) = item.insert("count".into(), Value::Int(1))? else {
        return None;
    };
    let Value::String(id) = item.get("id")? else {
        return None;
    };
    if item.len() != 2 || id == "minecraft:air" || !crate::resource_id(id) {
        return None;
    }
    Some((item, u32::try_from(count).ok().filter(|&n| n > 0)?))
}

fn template(id: &str, count: u32) -> Compound {
    let name = if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    };
    Compound::from([
        ("id".into(), Value::String(name)),
        ("count".into(), Value::Int(count as i32)),
    ])
}

fn craft_exact(
    craft: Crafting,
    world: World<'_>,
    size: u8,
    item: &Compound,
) -> Option<(Compound, u32)> {
    let raw = fastnbt::to_bytes(item).ok()?;
    let cells = usize::from(size).pow(2);
    let recipe = craft.match_placement(world, size, size, &vec![raw; cells])?;
    if recipe.cells.len() != cells || recipe.cells.iter().any(|cell| cell.remainder.is_some()) {
        return None;
    }
    plain(&recipe.recipe.result)
}

// The released chain resolver prefers live bidirectional recipes over
// configured fallback definitions, even if the latter use a larger grid.
fn reverse_definition(
    craft: Crafting,
    world: World<'_>,
    coarse: &Compound,
) -> Option<(Compound, u32, bool)> {
    if let Some((fine, ratio)) = craft_exact(craft, world, 1, coarse)
        .filter(|(fine, ratio)| fine != coarse && matches!(ratio, 4 | 9))
    {
        let size = if ratio == 9 { 3 } else { 2 };
        if craft_exact(craft, world, size, &fine) == Some((coarse.clone(), 1)) {
            return Some((fine, ratio, true));
        }
    }
    let id = crate::filters::item_id(coarse)?;
    let (fine, ratio) = config().reverse(id)?;
    let size = if ratio == 9 { 3 } else { 2 };
    // A configured reverse is admitted only if its live forward recipe
    // takes exactly that many identical inputs and yields this one item.
    (craft_exact(craft, world, size, &fine)? == (coarse.clone(), 1)).then_some((fine, ratio, false))
}

fn downward(craft: Crafting, world: World<'_>, coarse: &Compound) -> Option<(Compound, u32)> {
    reverse_definition(craft, world, coarse).map(|(fine, ratio, _)| (fine, ratio))
}

fn upward(craft: Crafting, world: World<'_>, fine: &Compound) -> Option<Compound> {
    let mut fallback = None;
    for size in [3, 2] {
        let Some((coarse, 1)) = craft_exact(craft, world, size, fine) else {
            continue;
        };
        if &coarse == fine {
            continue;
        }
        let Some((reverse, ratio, live)) = reverse_definition(craft, world, &coarse) else {
            continue;
        };
        if &reverse != fine || ratio != u32::from(size).pow(2) {
            continue;
        }
        if live {
            return Some(coarse);
        }
        fallback.get_or_insert(coarse);
    }
    fallback
}

fn resolve(craft: Crafting, world: World<'_>, anchor: Compound) -> Option<Chain> {
    resolve_with(
        anchor,
        |item| upward(craft, world, item),
        |item| downward(craft, world, item),
    )
}

fn resolve_with(
    anchor: Compound,
    mut up: impl FnMut(&Compound) -> Option<Compound>,
    mut down: impl FnMut(&Compound) -> Option<(Compound, u32)>,
) -> Option<Chain> {
    let mut visited = vec![anchor.clone()];
    let mut coarse = anchor.clone();
    while let Some(next) = up(&coarse) {
        if visited.len() == MAX_BANK || visited.contains(&next) {
            return None;
        }
        visited.push(next.clone());
        coarse = next;
    }
    let mut items = vec![coarse];
    let mut ratios = vec![1];
    while let Some((next, ratio)) = down(items.last()?) {
        if items.len() == MAX_BANK || items.contains(&next) || !matches!(ratio, 4 | 9) {
            return None;
        }
        items.push(next);
        ratios.push(ratio);
    }
    if items.len() < 2
        || !items.contains(&anchor)
        || visited
            .iter()
            .rev()
            .zip(&items)
            .any(|(expected, found)| expected != found)
    {
        return None;
    }
    let templates = items
        .iter()
        .map(|t| fastnbt::to_bytes(t).ok())
        .collect::<Option<_>>()?;
    Some(Chain {
        templates,
        ratios,
        items,
    })
}

fn memory_template(inventory: &Inventory, slot: usize) -> Option<Option<Compound>> {
    let data = inventory.entity_data();
    if !crate::memory::reserved(data, slot) {
        return Some(None);
    }
    let sample = crate::memory::sample(data, slot)?;
    let raw = fastnbt::to_bytes(&sample).ok()?;
    plain(&raw).map(|(template, _)| Some(template))
}

/// Use only one validated recipe chain, even if the last actual item is taken.
/// An authored memory is an admission key and contributes zero inventory mass.
fn bank_anchor(
    inventory: &Inventory,
    start: usize,
    bank: &[Option<Vec<u8>>],
) -> Option<Option<Compound>> {
    if let Some(saved) = bank.iter().find_map(Option::as_deref) {
        return plain(saved).map(|(template, _)| Some(template));
    }
    for slot in 0..bank.len() {
        if let Some(sample) = memory_template(inventory, start + slot)? {
            return Some(Some(sample));
        }
    }
    Some(None)
}

fn validate_memory(inventory: &Inventory, chain: &Chain, start: usize, width: usize) -> Option<()> {
    if chain.items.len() > width {
        return None;
    }
    for slot in 0..width {
        if let Some(sample) = memory_template(inventory, start + slot)?
            && chain.items.get(slot) != Some(&sample)
        {
            return None;
        }
    }
    Some(())
}

/// Released Compression filters name each accessible rung even when its
/// calculated amount is zero. These names are memory samples, not stock.
pub(crate) fn memory_templates(
    world: World<'_>,
    inventory: &Inventory,
) -> Option<std::collections::BTreeMap<usize, Compound>> {
    let mut templates = std::collections::BTreeMap::new();
    let recipes = crafting::require().ok()?;
    for part in live_layout(inventory)?.0 {
        let bank = inventory.page_stacks(part.range())?;
        let Some(anchor) = bank_anchor(inventory, part.start, &bank)? else {
            continue;
        };
        let chain = resolve(recipes, world, anchor)?.within(part.len);
        validate_memory(inventory, &chain, part.start, part.len)?;
        templates.extend(
            chain
                .items
                .into_iter()
                .enumerate()
                .map(|(i, item)| (part.start + i, item)),
        );
    }
    Some(templates)
}

pub(crate) struct TemplateAdmission {
    pub(crate) samples: std::collections::BTreeMap<usize, Compound>,
    pub(crate) inaccessible: std::collections::BTreeSet<usize>,
}

/// A funded or already remembered family owns its live denominations even when
/// a rung's current calculated count is zero. A padded inaccessible slot is
/// not an empty ordinary inventory cell. An unformed bank can learn a family.
pub(crate) fn template_admission(
    world: World<'_>,
    inventory: &Inventory,
) -> Option<TemplateAdmission> {
    let samples = memory_templates(world, inventory)?;
    let mut inaccessible = std::collections::BTreeSet::new();
    for part in live_layout(inventory)?.0 {
        if samples.range(part.range()).next().is_some() {
            inaccessible.extend(part.range().filter(|slot| !samples.contains_key(slot)));
        }
    }
    Some(TemplateAdmission {
        samples,
        inaccessible,
    })
}

/// Render bounded stacks from the same physical bank and the same current recipe
/// chain as a transaction. Overlapping forms are quotations, never separate stock.
pub(crate) fn projection(
    world: World<'_>,
    inventory: &Inventory,
    base_limit: u32,
    range: std::ops::Range<usize>,
    lore: bool,
) -> Option<Vec<Option<Vec<u8>>>> {
    let mut output = inventory.page_stacks(range.clone())?;
    for part in live_layout(inventory)?.0 {
        let start = range.start.max(part.start);
        let end = range.end.min(part.range().end);
        if start >= end {
            continue;
        }
        let quotes = projected_partition(world, inventory, base_limit, part, lore)?;
        output[start - range.start..end - range.start]
            .clone_from_slice(&quotes[start - part.start..end - part.start]);
    }
    Some(output)
}

fn projected_partition(
    world: World<'_>,
    inventory: &Inventory,
    base_limit: u32,
    part: partitions::Part,
    display_lore: bool,
) -> Option<Vec<Option<Vec<u8>>>> {
    let width = part.len;
    let bank = inventory.page_stacks(part.range())?;
    let Some(anchor) = bank_anchor(inventory, part.start, &bank)? else {
        return Some(bank);
    };
    let chain = resolve(crafting::require().ok()?, world, anchor)?.within(width);
    validate_memory(inventory, &chain, part.start, width)?;
    let (counts, _) = projected(&chain, &bank, base_limit)?;
    let api = crate::API.get()?;
    let mut slots = vec![None; width];
    for (i, (template, count)) in chain.items.into_iter().zip(counts).enumerate() {
        if count != 0 {
            let mut view = template;
            // The stored piles may be larger than a real Java item stack.
            let visible = count.min(api.stacks.info(&chain.templates[i])?.max_count);
            view.insert("count".into(), Value::Int(i32::try_from(visible).ok()?));
            if display_lore && count != visible {
                view.insert(
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:lore".into(),
                        Value::List(vec![Value::String(format!(
                            "{count} equivalent items (shared bank)"
                        ))]),
                    )])),
                );
            }
            slots[i] = Some(fastnbt::to_bytes(&view).ok()?);
        }
    }
    Some(slots)
}

fn projected(
    chain: &Chain,
    bank: &[Option<Vec<u8>>],
    base_limit: u32,
) -> Option<(Vec<u32>, Vec<compression_ledger::Rung>)> {
    if bank.get(chain.items.len()..)?.iter().any(Option::is_some) {
        return None;
    }
    let api = crate::API.get()?;
    let rungs = chain
        .items
        .iter()
        .zip(&chain.templates)
        .zip(&chain.ratios)
        .zip(bank)
        .map(|(((template, raw), ratio), saved)| {
            let count = match saved {
                Some(saved) => {
                    let (item, qty) = plain(saved)?;
                    if &item != template {
                        return None;
                    }
                    qty
                }
                None => 0,
            };
            Some(compression_ledger::Rung {
                count,
                capacity: stack_limit(base_limit, raw, api.stacks.info(raw)?.max_count),
                ratio: *ratio,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let counts = compression_ledger::projected(&rungs)?;
    Some((counts, rungs))
}

/// Run against a private Inventory candidate only. The caller must commit the
/// block snapshot with the existing native hopper/external transfer journal.
pub(crate) fn quote_offer(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    incoming: &[u8],
) -> Option<(usize, Vec<u8>)> {
    quote_input(world, inventory, base_limit, incoming, true)
}

/// A Controller pays one real stack remainder instead of repeating a
/// transaction for every denomination unit.
pub(crate) fn quote_controller_offer(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    incoming: &[u8],
) -> Option<(usize, Vec<u8>)> {
    let (slot, paid) = quote_transfer_offer(world, inventory, base_limit, incoming)?;
    let (_, original) = plain(incoming)?;
    let (_, stored) = plain(&paid)?;
    let remaining = i32::try_from(original.checked_sub(stored)?).ok()?;
    Some((slot, crate::limited::remainder(incoming, remaining)?))
}

/// Draft a bounded native move and return exactly the denomination stack paid.
pub(crate) fn quote_transfer_offer(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    incoming: &[u8],
) -> Option<(usize, Vec<u8>)> {
    quote_input(world, inventory, base_limit, incoming, false)
}

/// The direct hand Controller route can promote the zero denomination of a
/// single paid Compression range on the primary of a loaded reciprocal pair.
/// The existing Container decoder owns reciprocal identity and the caller
/// pays both physical preimages with its existing player CAS.
pub(crate) fn admits_paired_intrinsic(
    container: &crate::double_chests::Container,
    inventory: &Inventory,
) -> bool {
    let Some((_, secondary)) = &container.other else {
        return false;
    };
    container.shared_bank().is_none()
        && container.snapshot.incarnation != 0
        && secondary.incarnation != 0
        && fastnbt::from_bytes::<Compound>(&secondary.nbt)
            .ok()
            .is_some_and(|side| {
                paired_intrinsic_layout(
                    container.storage,
                    inventory,
                    container.primary_slots(),
                    &side,
                )
            })
}

fn paired_intrinsic_layout(
    storage: &crate::blocks::Storage,
    inventory: &Inventory,
    primary_slots: usize,
    secondary: &Compound,
) -> bool {
    let primary = inventory.entity_data();
    let ordinary = |data: &Compound| {
        !crate::packing::is_packed(data)
            && !crate::linked_storage::is_marked(data)
            && !crate::linked_storage::is_pair_primary(data)
            && !crate::linked_storage::belongs_to_pair(data)
            && !data.contains_key("controllerPos")
            && matches!(data.get("locked"), None | Some(Value::Byte(0)))
            && !data.contains_key("lockedSlots")
    };
    if storage.family != crate::blocks::Family::Chest
        || storage.is_limited()
        || !ordinary(primary)
        || !ordinary(secondary)
        || has_mode(secondary)
        || primary_slots != crate::upgrade_slots::inventory_count(storage, primary)
        || inventory.capacity()
            != primary_slots + crate::upgrade_slots::inventory_count(storage, secondary)
    {
        return false;
    }
    let Some(Value::List(raw)) = primary.get("UpgradeItems") else {
        return false;
    };
    let [Value::Compound(paid_raw)] = raw.as_slice() else {
        return false;
    };
    // Unlike the ordinary legacy decoder, this new narrow route needs the
    // actual saved singleton and its explicit paid physical upgrade slot.
    if paid_raw.get("count") != Some(&Value::Int(1))
        || !matches!(paid_raw.get("Slot"), Some(Value::Byte(slot)) if *slot >= 0)
        || !is_upgrade(paid_raw)
        || !match secondary.get("UpgradeItems") {
            None => true,
            Some(Value::List(upgrades)) => upgrades.is_empty(),
            _ => false,
        }
    {
        return false;
    }
    let Some(primary_upgrades) =
        stack_upgrades::movable_slots(primary, crate::upgrade_slots::count(storage, primary))
    else {
        return false;
    };
    let Some(secondary_upgrades) =
        stack_upgrades::movable_slots(secondary, crate::upgrade_slots::count(storage, secondary))
    else {
        return false;
    };
    let mut paid = primary_upgrades.iter().flatten();
    if !paid.next().is_some_and(is_upgrade)
        || paid.next().is_some()
        || secondary_upgrades.iter().any(Option::is_some)
    {
        return false;
    }
    live_layout(inventory).is_some_and(|layout| {
        let [part] = layout.0.as_slice() else {
            return false;
        };
        part.start == 0
            && part.range().end <= primary_slots
            && inventory
                .page_stacks(part.range())
                .is_some_and(|bank| bank.iter().any(Option::is_some))
    })
}

/// An established compression family contributes intrinsic item filters even
/// when an accessible denomination has a zero calculated amount. Quote only
/// that exact anchored rung, never an unrelated empty range or ordinary slot.
pub(crate) fn quote_intrinsic_offer(
    world: World<'_>,
    inventory: &Inventory,
    base_limit: u32,
    incoming: &[u8],
) -> Option<(Inventory, usize, Vec<u8>)> {
    let (wanted, amount) = plain(incoming)?;
    let recipes = crafting::require().ok()?;
    for part in live_layout(inventory)?.0 {
        let bank = inventory.page_stacks(part.range())?;
        let Some(anchor) = bank_anchor(inventory, part.start, &bank)? else {
            continue;
        };
        let Some(chain) = resolve(recipes, world, anchor).map(|chain| chain.within(part.len))
        else {
            continue;
        };
        let Some(rung) = chain.items.iter().position(|item| item == &wanted) else {
            continue;
        };
        validate_memory(inventory, &chain, part.start, part.len)?;
        let (counts, _) = projected(&chain, &bank, base_limit)?;
        // Positive stock already belongs to the earlier Controller ranks.
        if counts[rung] != 0 {
            continue;
        }
        let mut trial = inventory.clone();
        let Some(paid) = apply_chain(
            &mut trial,
            part.start,
            &chain,
            &bank,
            base_limit,
            (rung, incoming),
            Direction::Insert,
        ) else {
            continue;
        };
        let (_, stored) = plain(&paid)?;
        let remainder =
            crate::limited::remainder(incoming, i32::try_from(amount.checked_sub(stored)?).ok()?)?;
        return Some((trial, part.start + rung, remainder));
    }
    None
}

pub(crate) fn has_projected_stock(
    world: World<'_>,
    inventory: &Inventory,
    base_limit: u32,
    incoming: &[u8],
) -> bool {
    let (Some((wanted, _)), Some(parts)) = (plain(incoming), live_layout(inventory)) else {
        return false;
    };
    parts.0.into_iter().any(|part| {
        projection(world, inventory, base_limit, part.range(), false).is_some_and(|stacks| {
            stacks
                .iter()
                .flatten()
                .any(|stack| plain(stack).is_some_and(|(item, _)| item == wanted))
        })
    })
}

fn quote_input(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    incoming: &[u8],
    single: bool,
) -> Option<(usize, Vec<u8>)> {
    let parts = live_layout(inventory)?;
    // Offer matching and remembered ranges before trying an empty range.
    for empty in [false, true] {
        for &part in &parts.0 {
            let bank = inventory.page_stacks(part.range())?;
            if bank_anchor(inventory, part.start, &bank)?.is_none() == empty
                && let Some(result) = quote_bank(
                    world,
                    inventory,
                    base_limit,
                    part,
                    None,
                    incoming,
                    Direction::Insert,
                    single,
                )
            {
                return Some(result);
            }
        }
    }
    None
}

/// Fullness of an actual typed variant across ordinary physical slots and
/// live projected denominations. Never compare a compression pile's raw
/// count with a plain item limit; the same physical reserve services several
/// displays and only its own cumulative capacity can be full.
fn full_variant(
    world: World<'_>,
    inventory: &Inventory,
    base_limit: u32,
    ordinary_limit: u32,
    offer: &[u8],
    resource: &Compound,
) -> Option<bool> {
    let parts = live_layout(inventory)?;
    if inventory.contains_full_in(resource, ordinary_limit, |slot| {
        parts.0.iter().all(|part| !part.range().contains(&slot))
    }) {
        return Some(true);
    }
    let Some((wanted, _)) = plain(offer) else {
        return Some(false);
    };
    for part in parts.0 {
        let bank = inventory.page_stacks(part.range())?;
        let Some(anchor) = bank_anchor(inventory, part.start, &bank)? else {
            continue;
        };
        let chain = resolve(crafting::require().ok()?, world, anchor)?.within(part.len);
        let Some(index) = chain.items.iter().position(|item| item == &wanted) else {
            continue;
        };
        validate_memory(inventory, &chain, part.start, part.len)?;
        let (counts, rungs) = projected(&chain, &bank, base_limit)?;
        let limits = compression_ledger::projected_capacity(&rungs)?;
        if counts.get(index)? >= limits.get(index)? {
            return Some(true);
        }
    }
    Some(false)
}

#[derive(Clone, Copy)]
enum Destination {
    Ordinary(usize),
    Denomination(partitions::Part, usize),
}

impl Destination {
    fn index(self) -> usize {
        match self {
            Self::Ordinary(slot) => slot,
            Self::Denomination(part, rung) => part.start + rung,
        }
    }

    fn pay(
        self,
        world: World<'_>,
        inventory: &mut Inventory,
        base: u32,
        limit: u32,
        incoming: &[u8],
        count: i32,
    ) -> Option<i32> {
        match self {
            Self::Ordinary(slot) => inventory.insert_slot(slot, incoming, limit, false),
            Self::Denomination(part, rung) => {
                let (_, paid) = quote_bank(
                    world,
                    inventory,
                    base,
                    part,
                    Some(rung),
                    incoming,
                    Direction::Insert,
                    false,
                )?;
                count.checked_sub(i32::try_from(plain(&paid)?.1).ok()?)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Admission {
    Stock,
    Memory,
    Empty,
}

/// Enumerate live denominations, not physical backing piles. Both kinds of
/// slots participate in tracked partial -> remembered -> eligible empty order.
fn insertion_slots(
    world: World<'_>,
    inventory: &Inventory,
    base: u32,
    incoming: &[u8],
    resource: &Compound,
) -> Option<Vec<(Admission, Destination)>> {
    use crate::{locking, memory};
    let parts = live_layout(inventory)?;
    let id = crate::filters::item_id(resource)?;
    if locking::is_locked(inventory.entity_data())
        && !inventory.has_item(id)
        && !has_projected_stock(world, inventory, base, incoming)
    {
        return Some(Vec::new());
    }

    let mut slots = Vec::new();
    let data = inventory.entity_data();
    for index in 0..inventory.capacity() {
        if parts.0.iter().any(|part| part.range().contains(&index))
            || !memory::allows(data, index, resource)
            || locking::reserves_slots(data) && !locking::matches_reserved(data, index, resource)
        {
            continue;
        }
        let admission = if inventory.stack_matches(index, resource) {
            Admission::Stock
        } else if inventory.empty_slot(index) {
            if memory::reserved(data, index) || locking::reserved(data, index).is_some() {
                Admission::Memory
            } else {
                Admission::Empty
            }
        } else {
            continue;
        };
        slots.push((admission, Destination::Ordinary(index)));
    }

    if let Some((wanted, _)) = plain(incoming) {
        let recipes = crafting::require().ok()?;
        for part in parts.0 {
            let bank = inventory.page_stacks(part.range())?;
            let anchor = bank_anchor(inventory, part.start, &bank)?;
            let Some(chain) = resolve(recipes, world, anchor.unwrap_or_else(|| wanted.clone()))
                .map(|chain| chain.within(part.len))
            else {
                continue;
            };
            let Some(rung) = chain.items.iter().position(|item| item == &wanted) else {
                continue;
            };
            validate_memory(inventory, &chain, part.start, part.len)?;
            let (counts, _) = projected(&chain, &bank, base)?;
            let admission = if counts[rung] > 0 {
                Admission::Stock
            } else if memory::reserved(data, part.start + rung) {
                Admission::Memory
            } else {
                Admission::Empty
            };
            slots.push((admission, Destination::Denomination(part, rung)));
        }
    }
    slots.sort_unstable_by_key(|(admission, target)| (*admission, target.index()));
    Some(slots)
}

pub(crate) struct ProcessedOffer {
    pub(crate) stored: Option<usize>,
    pub(crate) remainder: Vec<u8>,
}

pub(crate) fn insert_processed(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    incoming: &[u8],
) -> Option<crate::voiding::Insertion> {
    use crate::voiding::Insertion;
    let result = offer_processed(world, storage, inventory, incoming, |_| true)?;
    result
        .remainder
        .is_empty()
        .then(|| result.stored.map_or(Insertion::Voided, Insertion::Stored))
}

/// The shared draft for Compression + Void: do not alter the owning account
/// until the caller can pay exactly the stored and discarded input together.
/// Reuse the physical item image for the unpaid remainder on every path.
pub(crate) fn offer_processed(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    incoming: &[u8],
    ordinary: impl Fn(usize) -> bool,
) -> Option<ProcessedOffer> {
    use crate::{filters::VoidMode, voiding};
    let resource = decode_stack(incoming)?;
    let Value::Int(original) = *resource.get("count")? else {
        return None;
    };
    if original <= 0 {
        return None;
    }
    let info = crate::API.get()?.stacks.info(incoming)?;
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base, incoming, info.max_count);
    let voids =
        |inventory: &Inventory, mode| voiding::matches(inventory, storage, &resource, mode, false);
    let full = |inventory: &Inventory| {
        full_variant(world, inventory, base, limit, incoming, &resource).unwrap_or(false)
    };
    let mut result = ProcessedOffer {
        stored: None,
        remainder: Vec::new(),
    };
    if voids(inventory, VoidMode::Always)
        || (voids(inventory, VoidMode::SlotOverflow) && full(inventory))
    {
        return Some(result);
    }

    let mut remaining = original;
    let mut rest = incoming.to_vec();
    for (admission, target) in insertion_slots(world, inventory, base, incoming, &resource)? {
        if matches!(target, Destination::Ordinary(slot) if !ordinary(slot)) {
            continue;
        }
        let void_empty = admission != Admission::Stock
            && slot_overflow_match(world, inventory, storage, base, &resource, false);
        let left = if void_empty {
            let mut candidate = inventory.clone();
            if target
                .pay(world, &mut candidate, base, limit, &rest, remaining)
                .is_some()
            {
                return Some(result);
            }
            continue;
        } else {
            target.pay(world, inventory, base, limit, &rest, remaining)
        };
        let Some(left) = left else { continue };
        result.stored = Some(target.index());
        if left == 0 {
            return Some(result);
        }
        remaining = left;
        rest = crate::limited::remainder(incoming, remaining)?;
    }

    if full(inventory) {
        if voids(inventory, VoidMode::SlotOverflow) {
            return Some(result);
        }
        if voids(inventory, VoidMode::StorageOverflow) {
            let mut check = inventory.clone();
            let has_space = insertion_slots(world, inventory, base, &rest, &resource)?
                .into_iter()
                .any(|(_, target)| {
                    target
                        .pay(world, &mut check, base, limit, &rest, remaining)
                        .is_some()
                });
            if !has_space {
                return Some(result);
            }
        }
    }
    result.remainder = rest;
    Some(result)
}

/// Insert a paid workstation result by its logical GUI slots. The caller owns a
/// private result transaction. A nonzero return is the exact undelivered
/// remainder of the first successful general empty slot. Crafting may drop
/// it through the same paid result journal; other callers must pay it all.
/// Unlike an automated offer, only GUI-enabled overflow may apply.
pub(crate) fn insert_workstation_result(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    incoming: &[u8],
    native: u32,
) -> Option<u32> {
    use crate::{filters::VoidMode, voiding};
    let resource = decode_stack(incoming)?;
    let Value::Int(mut remaining) = *resource.get("count")? else {
        return None;
    };
    if remaining <= 0 || u32::try_from(remaining).ok()? > native {
        return None;
    }
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base, incoming, native);
    let mut rest = incoming.to_vec();
    for (admission, target) in insertion_slots(world, inventory, base, incoming, &resource)? {
        // An empty destination must actually accept this exact result before
        // its existing same-wrapper tracker can dispose of the incoming copy.
        if admission == Admission::Empty
            && empty_hotbar_overflow_match(world, inventory, storage, base, limit, &rest, &resource)
        {
            let mut trial = inventory.clone();
            if target
                .pay(world, &mut trial, base, limit, &rest, remaining)
                .is_some_and(|left| left >= 0 && left < remaining)
            {
                return Some(0);
            }
            continue;
        }
        let paid = target.pay(world, inventory, base, limit, &rest, remaining);
        if let Some(left) = paid {
            if !(0..remaining).contains(&left) {
                return None;
            }
            if left == 0 {
                return Some(0);
            }
            // Core's general empty-slot pass stops after its first
            // successful destination, even when it did not fit the result.
            if admission == Admission::Empty {
                return u32::try_from(left).ok();
            }
            remaining = left;
            rest = crate::limited::remainder(incoming, remaining)?;
        }
        // Core's GUI merge invokes onSlotOverflow only after visiting an
        // exact occupied destination, even when that destination is full.
        if admission == Admission::Stock
            && (paid.is_some() || full_variant(world, inventory, base, limit, &rest, &resource)?)
            && voiding::matches(inventory, storage, &resource, VoidMode::SlotOverflow, true)
        {
            return Some(0);
        }
    }
    None
}

/// Offer one physical cursor stack to the live banks and then to ordinary gaps.
/// Every successfully changed range reduces the exact same original variant.
pub(crate) fn quote_stash_offer(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    base_limit: u32,
    ordinary_limit: u32,
    incoming: &[u8],
) -> Option<Vec<u8>> {
    if crate::voiding::installed(inventory) {
        return Some(offer_processed(world, storage, inventory, incoming, |_| true)?.remainder);
    }
    let parts = live_layout(inventory)?;
    let count = |raw: &[u8]| match decode_stack(raw)?.get("count")? {
        Value::Int(n) if *n > 0 => Some(*n),
        _ => None,
    };
    let mut remaining = count(incoming)?;
    let mut rest = incoming.to_vec();
    while let Some((_, next)) = quote_controller_offer(world, inventory, base_limit, &rest) {
        if next.is_empty() {
            return Some(next);
        }
        let left = count(&next)?;
        if left >= remaining {
            return None;
        }
        remaining = left;
        rest = next;
    }

    // A component-bearing offer cannot become virtual recipe stock. It may
    // still fit outside the partition and keeps the same components there.
    let capacity = inventory.capacity();
    let mut start = 0;
    for part in parts
        .0
        .into_iter()
        .map(|part| part.range())
        .chain(std::iter::once(capacity..capacity))
    {
        if start < part.start
            && let Some((_, left)) =
                inventory.offer_ordinary_range(start..part.start, &rest, ordinary_limit)
        {
            if left == 0 {
                return Some(Vec::new());
            }
            rest = crate::limited::remainder(incoming, left)?;
        }
        start = part.end;
    }
    Some(rest)
}

/// Try only physical gaps, never an item represented by a neighboring bank's quote.
pub(crate) fn insert_ordinary(inventory: &mut Inventory, item: &[u8], limit: u32) -> Option<usize> {
    let parts = live_layout(inventory)?;
    let mut start = 0;
    for part in parts.0 {
        if start < part.start
            && let Some(slot) = inventory.insert_ordinary_range(start..part.start, item, limit)
        {
            return Some(slot);
        }
        start = part.range().end;
    }
    inventory.insert_ordinary_range(start..inventory.capacity(), item, limit)
}

pub(crate) fn quote_take(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    slot: usize,
    expected: &[u8],
) -> Option<Vec<u8>> {
    quote_output(world, inventory, base_limit, slot, expected, true)
}

pub(crate) fn quote_transfer_take(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    slot: usize,
    expected: &[u8],
) -> Option<Vec<u8>> {
    quote_output(world, inventory, base_limit, slot, expected, false)
}

fn quote_output(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    slot: usize,
    expected: &[u8],
    single: bool,
) -> Option<Vec<u8>> {
    let part = live_layout(inventory)?
        .0
        .into_iter()
        .find(|p| p.range().contains(&slot))?;
    quote_bank(
        world,
        inventory,
        base_limit,
        part,
        Some(slot - part.start),
        expected,
        Direction::Extract,
        single,
    )
    .map(|(_, paid)| paid)
}

#[allow(clippy::too_many_arguments)]
fn quote_bank(
    world: World<'_>,
    inventory: &mut Inventory,
    base_limit: u32,
    part: partitions::Part,
    selected: Option<usize>,
    raw: &[u8],
    direction: Direction,
    single: bool,
) -> Option<(usize, Vec<u8>)> {
    let (input, qty) = plain(raw)?;
    let width = part.len;
    if (single && qty != 1) || inventory.capacity() < part.range().end {
        return None;
    }
    let bank = inventory.page_stacks(part.range())?;
    let anchor = bank_anchor(inventory, part.start, &bank)?.unwrap_or_else(|| input.clone());
    let chain = resolve(crafting::require().ok()?, world, anchor)?.within(width);
    validate_memory(inventory, &chain, part.start, width)?;
    let slot = chain.items.iter().position(|item| *item == input)?;
    if selected.is_some_and(|wanted| wanted != slot)
        || bank.get(chain.items.len()..)?.iter().any(Option::is_some)
    {
        return None;
    }
    let paid = apply_chain(
        inventory,
        part.start,
        &chain,
        &bank,
        base_limit,
        (slot, raw),
        direction,
    )?;
    Some((part.start + slot, paid))
}

fn apply_chain(
    inventory: &mut Inventory,
    start: usize,
    chain: &Chain,
    bank: &[Option<Vec<u8>>],
    base_limit: u32,
    (slot, raw): (usize, &[u8]),
    direction: Direction,
) -> Option<Vec<u8>> {
    let api = crate::API.get()?;
    let limits = chain
        .templates
        .iter()
        .zip(&chain.ratios)
        .map(|(stack, ratio)| {
            Some((
                stack_limit(base_limit, stack, api.stacks.info(stack)?.max_count),
                *ratio,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    compression_ledger::apply_physical_quote(
        inventory,
        start..start + chain.items.len(),
        &chain.templates,
        &bank[..chain.items.len()],
        &limits,
        slot,
        raw,
        direction,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_width(input: &[u8]) -> Option<usize> {
        Config::parse(input).map(|config| config.width)
    }

    #[test]
    fn paired_intrinsic_admission_needs_one_owned_primary_compression_range() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:copper_chest")
            .unwrap();
        let mut primary = Compound::new();
        let mut upgrade = template(STORAGE_UPGRADE, 1);
        upgrade.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:custom_data": {"PairedIntrinsic": 1i32}}),
        );
        let mut upgrades = vec![None; crate::upgrade_slots::count(storage, &primary)];
        upgrades[0] = Some(upgrade);
        stack_upgrades::write_slots(&mut primary, upgrades);
        partitions::Layout(vec![partitions::Part {
            owner: 0,
            start: 0,
            len: 5,
        }])
        .save(&mut primary);
        let mut anchor = template("minecraft:ice", 1);
        anchor.insert("Slot".into(), Value::Byte(2));
        primary.insert("Items".into(), Value::List(vec![Value::Compound(anchor)]));
        let secondary = Compound::new();
        let read = |data: &Compound| {
            Inventory::read_storage(&fastnbt::to_bytes(data).unwrap(), storage).unwrap()
        };
        let primary_slots = read(&primary).capacity();
        let paired = |main: &Compound, side: &Compound| {
            let mut inventory = read(main);
            inventory.append(read(side));
            inventory
        };
        let live = paired(&primary, &secondary);
        assert!(paired_intrinsic_layout(
            storage,
            &live,
            primary_slots,
            &secondary
        ));
        assert!(!paired_intrinsic_layout(
            storage,
            &read(&primary),
            primary_slots,
            &secondary
        ));
        assert!(!paired_intrinsic_layout(
            storage,
            &live,
            primary_slots - 1,
            &secondary
        ));
        let mut unformed = primary.clone();
        unformed.remove("Items");
        assert!(!paired_intrinsic_layout(
            storage,
            &paired(&unformed, &secondary),
            primary_slots,
            &secondary,
        ));
        for marker in [
            "locked",
            "lockedSlots",
            "controllerPos",
            "sophisticatedstorage:shared_bank",
        ] {
            let mut other = secondary.clone();
            other.insert(marker.into(), Value::Byte(1));
            assert!(!paired_intrinsic_layout(
                storage,
                &paired(&primary, &other),
                primary_slots,
                &other
            ));
            let mut main = primary.clone();
            main.insert(marker.into(), Value::Byte(1));
            assert!(!paired_intrinsic_layout(
                storage,
                &paired(&main, &secondary),
                primary_slots,
                &secondary
            ));
        }
        for field in ["Slot", "count"] {
            let mut malformed = primary.clone();
            let Some(Value::List(upgrades)) = malformed.get_mut("UpgradeItems") else {
                panic!("test must contain the physically paid wrapper");
            };
            let Value::Compound(paid) = &mut upgrades[0] else {
                panic!("test must contain a singleton wrapper");
            };
            paid.remove(field);
            assert!(!paired_intrinsic_layout(
                storage,
                &paired(&malformed, &secondary),
                primary_slots,
                &secondary,
            ));
        }
        let mut other = secondary.clone();
        other.insert("UpgradeItems".into(), Value::Byte(1));
        assert!(!paired_intrinsic_layout(
            storage,
            &paired(&primary, &other),
            primary_slots,
            &other
        ));
        let mut other = secondary.clone();
        stack_upgrades::write_slots(&mut other, vec![Some(template(STORAGE_UPGRADE, 1))]);
        assert!(!paired_intrinsic_layout(
            storage,
            &paired(&primary, &other),
            primary_slots,
            &other
        ));
    }

    #[test]
    fn ordinary_workstation_layout_decodes_paid_ranges_without_portable_authority() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:gold_barrel")
            .unwrap();
        let item = |slot, id| {
            let mut stack = template(id, 1);
            stack.insert("Slot".into(), Value::Byte(slot));
            Value::Compound(stack)
        };
        let paid = |wide| {
            let mut data = Compound::from([
                (PHYSICAL_MODE.into(), Value::Byte(if wide { 2 } else { 1 })),
                (
                    "UpgradeItems".into(),
                    Value::List(vec![
                        item(0, STORAGE_UPGRADE),
                        item(1, "sophisticatedstorage:crafting_upgrade"),
                        if wide {
                            item(2, STORAGE_UPGRADE)
                        } else {
                            item(2, "sophisticatedstorage:stonecutter_upgrade")
                        },
                    ]),
                ),
            ]);
            if wide {
                let range =
                    |owner, first| fastnbt::nbt!({"Upgrade":owner,"FirstSlot":first,"Size":3i32});
                data.insert(
                    floor::PARTS.into(),
                    Value::List(vec![range(0i32, 0i32), range(2i32, 3i32)]),
                );
            } else {
                data.insert(BANK_SIZE.into(), Value::Byte(3));
            }
            data
        };
        for wide in [false, true] {
            let data = paid(wide);
            let bytes = fastnbt::to_bytes(&data).unwrap();
            let mut live = Inventory::read_storage(&bytes, storage).unwrap();
            // Generic and carried/archive reads have no actual placed owner.
            assert!(!live.ordinary_auxiliary_layout());
            assert!(live_layout(&live).is_none());
            assert!(!active_inventory(storage, &live));
            assert!(!active_for_capacity(storage, &data, live.capacity()));
            assert!(
                !Inventory::read_bank(&bytes, storage)
                    .unwrap()
                    .ordinary_auxiliary_layout()
            );
            assert_eq!(page_mask(&data, 0..9), u64::MAX);

            // An actual ordinary holder grants the same authority used by
            // Container::inventory and the direct paid hand path.
            live.admit_ordinary_auxiliary_layout(storage, &bytes);
            assert_eq!(live.ordinary_auxiliary_slots(), Some(3));
            assert!(live.ordinary_auxiliary_layout());
            assert!(active_inventory(storage, &live));
            let ranges = live_layout(&live).unwrap().0;
            assert_eq!(ranges.len(), if wide { 2 } else { 1 });
            assert_eq!(
                ranges[0],
                partitions::Part {
                    owner: 0,
                    start: 0,
                    len: 3
                }
            );
            if wide {
                assert_eq!(
                    ranges[1],
                    partitions::Part {
                        owner: 2,
                        start: 3,
                        len: 3
                    }
                );
                assert_eq!(
                    floor::access_for_capacity(storage, &data, live.capacity()),
                    floor::Access::Invalid
                );
            }
            let width = if wide { 6 } else { 3 };
            assert_eq!(page_mask_for_view(&data, 0..9, true), (1u64 << width) - 1);
            assert!(protected(&live, 0));
            assert!(!protected(&live, width));
            // Structural authority is non-persistent and cannot migrate to a
            // pair, packed image, or canonical linked bank.
            let mut joined = live.clone();
            joined.append(Inventory::read_storage(&bytes, storage).unwrap());
            assert!(!joined.ordinary_auxiliary_layout());
            assert!(live_layout(&joined).is_none());
            for marker in [
                crate::packing::PACKED,
                "sophisticatedstorage:shared_bank",
                "sophisticatedstorage:paired_bank",
                "sophisticatedstorage:paired_bank_side",
                DOUBLE,
                PAIRED_CAPACITY,
            ] {
                let mut marked = live.clone();
                marked
                    .entity_data_mut()
                    .insert(marker.into(), Value::Byte(1));
                assert!(!marked.ordinary_auxiliary_layout());
                assert!(live_layout(&marked).is_none());
            }

            // A known workstation never becomes a range owner, nor makes an
            // unknown upgrade or non-singleton paid wrapper valid.
            for replacement in [
                item(1, "minecraft:diamond"),
                Value::Compound({
                    let mut invalid = template("sophisticatedstorage:crafting_upgrade", 2);
                    invalid.insert("Slot".into(), Value::Byte(1));
                    invalid
                }),
            ] {
                let mut malformed = data.clone();
                let Some(Value::List(upgrades)) = malformed.get_mut("UpgradeItems") else {
                    panic!("test fixture must have real upgrade entries");
                };
                upgrades[1] = replacement;
                assert!(layout(&malformed, true).is_none());
            }

            // The old read_slots compatibility path synthesizes a missing
            // Slot or count, and the old remember path recovers occupied
            // width. None can establish this newly admitted paid capability.
            for invalid in ["Slot", "count", "bound", "packed", "declared", "other"] {
                let mut malformed = data.clone();
                let Some(Value::List(upgrades)) = malformed.get_mut("UpgradeItems") else {
                    panic!("test fixture must have real upgrade entries");
                };
                let Value::Compound(workstation) = &mut upgrades[1] else {
                    panic!("test fixture must have a real workstation");
                };
                match invalid {
                    "Slot" | "count" => {
                        workstation.remove(invalid);
                    }
                    "bound" => {
                        workstation.insert("Slot".into(), Value::Byte(9));
                    }
                    "packed" => {
                        malformed
                            .insert(crate::packing::PACKED.into(), Value::String("bad".into()));
                    }
                    "declared" => {
                        malformed.insert("storageUpgradeSlots".into(), Value::Int(10));
                    }
                    "other" => {
                        upgrades.push(item(9, "sophisticatedstorage:stack_upgrade_tier_1"));
                    }
                    _ => unreachable!(),
                }
                assert!(has_placed_auxiliary_upgrades(&malformed));
                if invalid == "other" {
                    assert!(paid_auxiliary_slots(&malformed, 3));
                    assert!(stack_upgrades::read_slots(&malformed, 3).is_none());
                }
                assert!(!ordinary_auxiliary_holder(storage, &malformed));
                let raw = fastnbt::to_bytes(&malformed).unwrap();
                let mut observed = Inventory::read_storage(&raw, storage).unwrap();
                observed.admit_ordinary_auxiliary_layout(storage, &raw);
                assert_eq!(observed.ordinary_auxiliary_slots(), None);
                assert!(live_layout(&observed).is_none());
                assert!(!active_inventory(storage, &observed));
                if matches!(invalid, "bound" | "declared" | "other") {
                    assert_eq!(
                        observed.entity_data().get("storageUpgradeSlots"),
                        malformed.get("storageUpgradeSlots")
                    );
                }
            }
        }
    }

    #[test]
    fn workstation_admission_does_not_widen_other_partition_carriers() {
        let craft = template("sophisticatedstorage:crafting_upgrade", 1);
        let stone = template("sophisticatedstorage:stonecutter_upgrade", 1);
        let view = crate::View {
            position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
            incarnation: 1,
            partner: 0,
            page: 0,
            kind: crate::upgrade_limits::Kind::Barrel,
            base_limit: 64,
            upgrade_start: 45,
            upgrade_slots: 3,
            primary_slots: 81,
            secondary_slots: 0,
            compression: true,
            compression_mask: 7,
        };
        for upgrade in [craft, stone] {
            assert!(!accepts_beside_partition(&upgrade));
            assert!(!compatible_upgrade(&upgrade));
            assert!(compatible_menu_upgrade(&upgrade));
            assert!(accepts_placed_auxiliary(view, &upgrade));
            assert!(!accepts_placed_auxiliary(
                crate::View { partner: 2, ..view },
                &upgrade,
            ));
            assert!(!accepts_placed_auxiliary(
                crate::View {
                    compression: false,
                    ..view
                },
                &upgrade,
            ));
            assert!(!accepts_placed_auxiliary(
                crate::View {
                    kind: crate::upgrade_limits::Kind::Chest,
                    ..view
                },
                &upgrade,
            ));
        }
    }

    #[test]
    fn jukebox_partition_admission_needs_the_real_paid_ordinary_holder() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:gold_barrel")
            .unwrap();
        let with_slot = |slot, id| {
            let mut stack = template(id, 1);
            stack.insert("Slot".into(), Value::Byte(slot));
            Value::Compound(stack)
        };
        let view = crate::View {
            position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
            incarnation: 1,
            partner: 0,
            page: 0,
            kind: crate::upgrade_limits::Kind::Barrel,
            base_limit: 64,
            upgrade_start: 45,
            upgrade_slots: 3,
            primary_slots: 81,
            secondary_slots: 0,
            compression: true,
            compression_mask: 7,
        };
        for id in [
            "sophisticatedstorage:jukebox_upgrade",
            "sophisticatedstorage:advanced_jukebox_upgrade",
        ] {
            let upgrade = template(id, 1);
            assert!(!accepts_beside_partition(&upgrade));
            assert!(!compatible_upgrade(&upgrade));
            assert!(compatible_menu_upgrade(&upgrade));
            assert!(accepts_placed_auxiliary(view, &upgrade));
            for excluded in [
                crate::View { partner: 2, ..view },
                crate::View {
                    compression: false,
                    ..view
                },
                crate::View {
                    kind: crate::upgrade_limits::Kind::Chest,
                    ..view
                },
                crate::View {
                    kind: crate::upgrade_limits::Kind::Shulker,
                    ..view
                },
                crate::View {
                    kind: crate::upgrade_limits::Kind::Limited,
                    ..view
                },
                crate::View {
                    kind: crate::upgrade_limits::Kind::Tank,
                    ..view
                },
            ] {
                assert!(!accepts_placed_auxiliary(excluded, &upgrade));
            }
            let data = Compound::from([
                (PHYSICAL_MODE.into(), Value::Byte(1)),
                (BANK_SIZE.into(), Value::Byte(3)),
                (
                    "UpgradeItems".into(),
                    Value::List(vec![with_slot(0, STORAGE_UPGRADE), with_slot(1, id)]),
                ),
            ]);
            assert!(has_placed_auxiliary_upgrades(&data));
            let bytes = fastnbt::to_bytes(&data).unwrap();
            let mut live = Inventory::read_storage(&bytes, storage).unwrap();
            assert!(!active_inventory(storage, &live));
            assert!(!active_for_capacity(storage, &data, live.capacity()));
            assert!(
                !Inventory::read_bank(&bytes, storage)
                    .unwrap()
                    .ordinary_auxiliary_layout()
            );
            live.admit_ordinary_auxiliary_layout(storage, &bytes);
            assert_eq!(live.ordinary_auxiliary_slots(), Some(3));
            assert!(active_inventory(storage, &live));
            assert_eq!(
                live_layout(&live).unwrap().0,
                [partitions::Part {
                    owner: 0,
                    start: 0,
                    len: 3,
                }]
            );
            for marker in [
                crate::packing::PACKED,
                "sophisticatedstorage:shared_bank",
                "sophisticatedstorage:paired_bank",
                "sophisticatedstorage:paired_bank_side",
                DOUBLE,
                PAIRED_CAPACITY,
            ] {
                let mut marked = live.clone();
                marked
                    .entity_data_mut()
                    .insert(marker.into(), Value::Byte(1));
                assert!(!marked.ordinary_auxiliary_layout());
                assert!(live_layout(&marked).is_none());
            }
            for invalid in ["Slot", "count", "overcount", "bound", "declared"] {
                let mut malformed = data.clone();
                let Some(Value::List(upgrades)) = malformed.get_mut("UpgradeItems") else {
                    panic!("test requires installed wrappers");
                };
                let Value::Compound(saved) = &mut upgrades[1] else {
                    panic!("test requires installed Jukebox");
                };
                match invalid {
                    "Slot" | "count" => {
                        saved.remove(invalid);
                    }
                    "overcount" => {
                        saved.insert("count".into(), Value::Int(2));
                    }
                    "bound" => {
                        saved.insert("Slot".into(), Value::Byte(9));
                    }
                    "declared" => {
                        malformed.insert("storageUpgradeSlots".into(), Value::Int(10));
                    }
                    _ => unreachable!(),
                }
                assert!(!ordinary_auxiliary_holder(storage, &malformed));
                let raw = fastnbt::to_bytes(&malformed).unwrap();
                let mut observed = Inventory::read_storage(&raw, storage).unwrap();
                observed.admit_ordinary_auxiliary_layout(storage, &raw);
                assert!(!active_inventory(storage, &observed));
                if invalid == "declared" {
                    assert_eq!(
                        observed.entity_data().get("storageUpgradeSlots"),
                        malformed.get("storageUpgradeSlots")
                    );
                }
            }
        }
    }

    #[test]
    fn ordinary_alchemy_pair_never_admits_other_compression_combinations() {
        let compression = template(STORAGE_UPGRADE, 1);
        let alchemy = template("sophisticatedstorage:alchemy_upgrade", 1);
        let advanced = template("sophisticatedstorage:advanced_alchemy_upgrade", 1);
        let feeding = template(crate::feeding::BASIC, 1);
        let unrelated = template("sophisticatedstorage:stack_upgrade_tier_1", 1);
        assert!(alchemy_pair_allowed([&compression, &alchemy].into_iter()));
        assert!(alchemy_pair_allowed([&advanced, &compression].into_iter()));
        assert!(alchemy_pair_allowed([&alchemy, &unrelated].into_iter()));
        assert!(alchemy_pair_allowed([&compression, &unrelated].into_iter()));
        for invalid in [
            [&compression, &alchemy, &unrelated],
            [&compression, &alchemy, &advanced],
            [&compression, &alchemy, &compression],
            [&compression, &alchemy, &feeding],
        ] {
            assert!(!alchemy_pair_allowed(invalid.into_iter()));
        }
        assert!(!feeding_pair_allowed(
            [&compression, &alchemy, &feeding].into_iter()
        ));
        let mut physical = [compression, advanced];
        for (slot, upgrade) in physical.iter_mut().enumerate() {
            upgrade.insert("Slot".into(), Value::Byte(slot as i8));
        }
        let saved = |upgrades: &[Compound]| {
            Compound::from([(
                "UpgradeItems".into(),
                Value::List(upgrades.iter().cloned().map(Value::Compound).collect()),
            )])
        };
        assert!(paid_alchemy_pair(&saved(&physical)));
        assert!(!accepts_beside_partition(&physical[1]));
        assert!(compatible_menu_upgrade(&physical[1]));
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:gold_barrel")
            .unwrap();
        let mut data = saved(&physical);
        data.insert(PHYSICAL_MODE.into(), Value::Byte(1));
        data.insert(BANK_SIZE.into(), Value::Byte(5));
        let raw = fastnbt::to_bytes(&data).unwrap();
        let mut ordinary = Inventory::read_storage(&raw, storage).unwrap();
        assert!(!active_inventory(storage, &ordinary));
        ordinary.admit_ordinary_auxiliary_layout(storage, &raw);
        assert!(active_inventory(storage, &ordinary));
        assert!(ordinary_auxiliary_holder(storage, &data));
        let mut malformed = physical.clone();
        malformed[0].remove("Slot");
        assert!(!paid_alchemy_pair(&saved(&malformed)));
        malformed = physical.clone();
        malformed[1].insert("count".into(), Value::Int(2));
        assert!(!paid_alchemy_pair(&saved(&malformed)));
        malformed = physical.clone();
        malformed[1].insert("Slot".into(), Value::Byte(0));
        let mut duplicate = saved(&malformed);
        duplicate.insert(PHYSICAL_MODE.into(), Value::Byte(1));
        duplicate.insert(BANK_SIZE.into(), Value::Byte(5));
        assert!(!ordinary_auxiliary_holder(storage, &duplicate));
        let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
            panic!("test requires a real paid pair");
        };
        let mut third = unrelated;
        third.insert("Slot".into(), Value::Byte(2));
        upgrades.push(Value::Compound(third));
        assert!(!ordinary_auxiliary_holder(storage, &data));
    }

    #[test]
    fn ordinary_feeding_pair_never_admits_other_compression_combinations() {
        let compression = template(STORAGE_UPGRADE, 1);
        let another_compression = compression.clone();
        let feeding = template(crate::feeding::BASIC, 1);
        let advanced = template(crate::feeding::ADVANCED, 1);
        let unrelated = template("sophisticatedstorage:jukebox_upgrade", 1);
        assert!(feeding_pair_allowed([&compression, &feeding].into_iter()));
        assert!(feeding_pair_allowed([&advanced, &compression].into_iter()));
        assert!(feeding_pair_allowed([&feeding, &unrelated].into_iter()));
        assert!(feeding_pair_allowed([&compression, &unrelated].into_iter()));
        for invalid in [
            [&compression, &feeding, &unrelated],
            [&another_compression, &compression, &feeding],
            [&advanced, &compression, &feeding],
        ] {
            assert!(!feeding_pair_allowed(invalid.into_iter()));
        }
        assert!(!accepts_beside_partition(&feeding));
        assert!(compatible_menu_upgrade(&feeding));

        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:gold_barrel")
            .unwrap();
        let with_slot = |slot, mut stack: Compound| {
            stack.insert("Slot".into(), Value::Byte(slot));
            Value::Compound(stack)
        };
        let mut data = Compound::from([
            (PHYSICAL_MODE.into(), Value::Byte(1)),
            (BANK_SIZE.into(), Value::Byte(5)),
            (
                "UpgradeItems".into(),
                Value::List(vec![with_slot(0, compression), with_slot(1, feeding)]),
            ),
        ]);
        let raw = fastnbt::to_bytes(&data).unwrap();
        let mut ordinary = Inventory::read_storage(&raw, storage).unwrap();
        assert!(!active_inventory(storage, &ordinary));
        ordinary.admit_ordinary_auxiliary_layout(storage, &raw);
        assert!(active_inventory(storage, &ordinary));
        assert!(ordinary_auxiliary_holder(storage, &data));
        for field in ["Slot", "count"] {
            let mut malformed = data.clone();
            let Some(Value::List(upgrades)) = malformed.get_mut("UpgradeItems") else {
                panic!("test requires a real paid pair");
            };
            let Value::Compound(compression) = &mut upgrades[0] else {
                panic!("test requires the paid compression wrapper");
            };
            compression.remove(field);
            assert!(!ordinary_auxiliary_holder(storage, &malformed));
        }
        let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
            panic!("test requires a real paid pair");
        };
        upgrades.push(with_slot(2, unrelated));
        assert!(!ordinary_auxiliary_holder(storage, &data));
        let raw = fastnbt::to_bytes(&data).unwrap();
        let mut ordinary = Inventory::read_storage(&raw, storage).unwrap();
        ordinary.admit_ordinary_auxiliary_layout(storage, &raw);
        assert!(!active_inventory(storage, &ordinary));
    }

    #[test]
    fn released_width_bounds_and_legacy_bank_do_not_read_live_config() {
        assert_eq!(config_width(br#"{}"#), Some(5));
        assert_eq!(config_width(br#"{"maxNumberOfSlots":3}"#), Some(3));
        assert_eq!(config_width(br#"{"maxNumberOfSlots":9}"#), Some(9));
        for invalid in [
            br#"{"maxNumberOfSlots":2}"#.as_slice(),
            br#"{"maxNumberOfSlots":10}"#,
            br#"{"maxNumberOfSlots":"9"}"#,
        ] {
            assert_eq!(config_width(invalid), None);
        }
        assert_eq!(width(&Compound::new()), Some(5));
        assert_eq!(
            width(&Compound::from([(BANK_SIZE.into(), Value::Byte(9))])),
            Some(9)
        );
        assert_eq!(
            width(&Compound::from([(BANK_SIZE.into(), Value::Byte(10))])),
            None
        );
        let masks = (0..MAX_BANK)
            .map(action_mask)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(masks.len(), MAX_BANK);
    }

    #[test]
    fn additional_reverses_replace_defaults_without_changing_saved_width() {
        let defaults = Config::parse(br#"{}"#).unwrap();
        assert_eq!(
            defaults.reverse("minecraft:packed_ice"),
            Some((template("ice", 1), 9))
        );
        let empty =
            Config::parse(br#"{"maxNumberOfSlots":3,"additionalDecompressibleItems":[]}"#).unwrap();
        assert_eq!(empty.width, 3);
        assert_eq!(empty.reverse("minecraft:packed_ice"), None);
        assert_eq!(width(&Compound::new()), Some(DEFAULT_MAX));
        let custom = Config::parse(br#"{"additionalDecompressibleItems":["pack-mod:storage/block=9xpack-mod:parts/base","pack-mod:storage/block=4xpack-mod:parts/base","minecraft:air=4xminecraft:honeycomb","minecraft:glass=6xminecraft:glass_pane"]}"#).unwrap();
        let fine = template("pack-mod:parts/base", 1);
        assert_eq!(
            custom.reverse("pack-mod:storage/block"),
            Some((fine.clone(), 4))
        );
        assert_eq!(plain(&fastnbt::to_bytes(&fine).unwrap()), Some((fine, 1)));
        assert!(custom.reverse("minecraft:glass").is_none());
        assert!(custom.reverse("minecraft:air").is_none());
        assert!(
            Config::parse(
                br#"{"additionalDecompressibleItems":["Minecraft:foo=4xminecraft:honeycomb"]}"#
            )
            .is_none()
        );
        assert!(
            Config::parse(
                br#"{"additionalDecompressibleItems":["minecraft:foo=+4xminecraft:honeycomb"]}"#
            )
            .is_none()
        );
    }

    #[test]
    fn remembered_rung_pins_drained_bank_without_becoming_stock() {
        let ice = template("ice", 1);
        let chain = Chain {
            items: vec![
                template("blue_ice", 1),
                template("packed_ice", 1),
                ice.clone(),
            ],
            ratios: vec![1, 9, 9],
            templates: Vec::new(),
        };
        let samples = |slot: &str, value| {
            let data = Compound::from([(
                "sophisticatedstorage:memorySlots".into(),
                Value::Compound(Compound::from([(slot.into(), value)])),
            )]);
            Inventory::read(&fastnbt::to_bytes(&data).unwrap(), 5).unwrap()
        };
        let inv = samples("2", Value::String("minecraft:ice".into()));
        let empty = inv.page_stacks(0..5).unwrap();
        assert_eq!(bank_anchor(&inv, 0, &empty), Some(Some(ice.clone())));
        assert!(validate_memory(&inv, &chain, 0, 5).is_some());
        assert!(empty.iter().all(Option::is_none));
        let wrong = samples("1", Value::String("minecraft:ice".into()));
        assert!(validate_memory(&wrong, &chain, 0, 5).is_none());
        let mut opaque = ice;
        opaque.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("marker".into(), Value::Int(1))])),
            )])),
        );
        let bad = samples("2", Value::Compound(opaque));
        assert_eq!(bank_anchor(&bad, 0, &empty), None);
        assert!(validate_memory(&bad, &chain, 0, 5).is_none());
    }

    #[test]
    fn interior_ice_anchor_resolves_the_exact_two_edges() {
        let ice = template("ice", 1);
        let packed = template("packed_ice", 1);
        let blue = template("blue_ice", 1);
        let up = |at: &Compound| {
            if at == &ice {
                Some(packed.clone())
            } else if at == &packed {
                Some(blue.clone())
            } else {
                None
            }
        };
        let down = |at: &Compound| {
            if at == &blue {
                Some((packed.clone(), 9))
            } else if at == &packed {
                Some((ice.clone(), 9))
            } else {
                None
            }
        };
        let chain = resolve_with(packed.clone(), up, down).unwrap();
        assert_eq!(chain.items, [blue.clone(), packed, ice]);
        assert_eq!(chain.ratios, [1, 9, 9]);
        assert!(resolve_with(blue.clone(), |_| Some(blue.clone()), |_| None).is_none());
    }

    #[test]
    fn only_completely_undefined_rungs_admit_preinsert_overflow() {
        let mut marked = template("honeycomb", 5);
        marked.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("marker".into(), Value::Int(1501))])),
            )])),
        );
        let part = partitions::Part {
            owner: 0,
            start: 3,
            len: 3,
        };
        let empty = Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 9).unwrap();
        assert!(plain(&fastnbt::to_bytes(&marked).unwrap()).is_none());
        for slot in 0..3 {
            assert!(undefined_hotbar_rung(&empty, part, slot, &marked));
        }
        assert!(!undefined_hotbar_rung(&empty, part, 3, &marked));
        let mut defined = empty.clone();
        let plain = fastnbt::to_bytes(&template("honeycomb_block", 1)).unwrap();
        defined
            .replace_page(3..4, std::iter::once(Some(plain.as_slice())))
            .unwrap();
        assert!(!undefined_hotbar_rung(&defined, part, 2, &marked));
        let memory = Compound::from([(
            "sophisticatedstorage:memorySlots".into(),
            Value::Compound(Compound::from([(
                "4".into(),
                Value::String("minecraft:honeycomb".into()),
            )])),
        )]);
        let remembered = Inventory::read(&fastnbt::to_bytes(&memory).unwrap(), 9).unwrap();
        assert!(!undefined_hotbar_rung(&remembered, part, 0, &marked));
        assert!(!undefined_hotbar_rung(&remembered, part, 2, &marked));
    }

    #[test]
    fn unsupported_or_opaque_materials_never_enter_a_chain() {
        let mut item = template("iron_ingot", 2);
        assert_eq!(plain(&fastnbt::to_bytes(&item).unwrap()).unwrap().1, 2);
        item.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("Marker".into(), Value::Int(1))])),
            )])),
        );
        assert!(plain(&fastnbt::to_bytes(&item).unwrap()).is_none());
        let one = template("stone", 1);
        assert!(resolve_with(one, |_| None, |_| None).is_none());
    }
}
