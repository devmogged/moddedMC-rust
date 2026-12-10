//! Automatic transfers are planned against a coherent physical inventory and
//! an exact archive preimage. No local mutation escapes a rejected commit.
use super::*;
use moddedmc_api::Pos;
use moddedmc_api::player_transactions::{
    ArchiveEdit, BlockEntityEdit, BlockPickTransaction, CellEdit, DroppedItemEdit,
    InventorySnapshot, StackEdit,
};

fn amount(raw: &[u8]) -> Option<u32> {
    u32::try_from(stack_count(raw)?).ok()
}

fn counted(raw: &[u8], count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let mut fields = stack_fields(raw)?;
    fields.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&fields).ok()
}

fn equal_resource(a: &[u8], b: &[u8], native: &impl filters::Native) -> bool {
    item_id(a).is_some_and(|id| Some(id) == item_id(b))
        && counted(a, 1)
            .zip(counted(b, 1))
            .is_some_and(|(a, b)| native.components(&a, &b, true, true) == Some(true))
}

fn ordinary(raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| tier(&id).is_none())
}

fn admissible(raw: &[u8]) -> bool {
    ordinary(raw) && item_id(raw).is_some_and(|id| storage_config::allows(&id, raw))
}

pub(super) fn insert(
    bag: &mut Bag,
    raw: &[u8],
    remaining: u32,
    limit: u32,
    native: &impl filters::Native,
) -> Option<u32> {
    insert_with_void(bag, raw, remaining, limit, native, true)
}

fn insert_with_void(
    bag: &mut Bag,
    raw: &[u8],
    mut remaining: u32,
    limit: u32,
    native: &impl filters::Native,
    allow_void: bool,
) -> Option<u32> {
    use filters::VoidMode;
    if limit == 0 || !admissible(raw) || bag.infinity() != 0 {
        return Some(remaining);
    }
    if allow_void && processing::void_matches(bag, raw, VoidMode::Always, false, native) {
        return Some(0);
    }
    let limit = stack_effects::limit(
        &item_id(raw)?,
        limit,
        stack_effects::base_limit(&bag.upgrades),
    );
    let has_full = |bag: &Bag| {
        bag.items.iter().flatten().any(|existing| {
            equal_resource(existing, raw, native) && amount(existing).is_some_and(|n| n >= limit)
        })
    };
    let slot_void =
        allow_void && processing::void_matches(bag, raw, VoidMode::SlotOverflow, false, native);
    let storage_void =
        allow_void && processing::void_matches(bag, raw, VoidMode::StorageOverflow, false, native);
    // InventoryHandler handles exact full-stack overflow before inserting.
    if slot_void && has_full(bag) {
        return Some(0);
    }
    // Existing stacks first, then remembered empty slots, then ordinary slots.
    for (empty, remembered) in [(false, false), (true, true), (true, false)] {
        let blocked: Vec<_> = (0..bag.items.len())
            .map(|i| mob_catcher::blocked(bag, i))
            .collect();
        for (index, blocked) in blocked.into_iter().enumerate() {
            if remaining == 0 {
                return Some(0);
            }
            if blocked
                || bag.items[index].is_none() != empty
                || (empty && bag.settings.memory.contains_key(&index) != remembered)
                || !bag.settings.accepts(index, raw, native)
            {
                continue;
            }
            // Recheck before each empty slot: a previous insertion in this
            // same operation may have created the matching overflow stack.
            if empty && allow_void && processing::slot_overflow_matches(bag, raw, native) {
                return Some(0);
            }
            let slot = &mut bag.items[index];
            let current = match slot.as_deref() {
                Some(existing) if equal_resource(existing, raw, native) => amount(existing)?,
                Some(_) => continue,
                None => 0,
            };
            let moved = remaining.min(limit.saturating_sub(current));
            if moved > 0 {
                *slot = Some(counted(slot.as_deref().unwrap_or(raw), current + moved)?);
                remaining -= moved;
            }
        }
    }
    Some(if (slot_void || storage_void) && has_full(bag) {
        0
    } else {
        remaining
    })
}

/// Debit one candidate and return the entire held stack without voiding it.
pub(super) fn tool_swap_plan(
    bag: &Bag,
    slot: usize,
    held: &[u8],
    held_limit: u32,
    native: &impl filters::Native,
) -> Option<(Bag, Vec<u8>)> {
    let mut trial = bag.clone();
    let candidate = trial.items.get_mut(slot)?;
    let raw = candidate.as_deref()?;
    let count = amount(raw)?;
    let selected = counted(raw, 1)?;
    *candidate = if count == 1 {
        None
    } else {
        Some(counted(raw, count - 1)?)
    };
    if insert_with_void(&mut trial, held, amount(held)?, held_limit, native, false)? != 0 {
        return None;
    }
    Some((trial, selected))
}

type Sources = Vec<(u64, Bag)>;

// Backpacks ToolSwapperUpgradeWrapper.java:248–263 uses one transaction
// for extracting the weapon and returning the held item to the combined
// inventory. Keep the entire candidate private until both operations fit.
pub(super) fn nested_tool_swap_plan(
    mut sources: Sources,
    owner: u64,
    weapon: &[u8],
    held: &[u8],
    held_limit: u32,
    native: &impl filters::Native,
) -> Option<(Sources, Vec<u8>)> {
    if pick_extract(&mut sources, owner, weapon, 1, native)? != 1 {
        return None;
    }
    let mut remaining = amount(held)?;
    for (id, bag) in &mut sources {
        if filters::processing_allowed(bag, *id != owner, held, true, native) {
            remaining = insert_with_void(bag, held, remaining, held_limit, native, false)?;
            if remaining == 0 {
                return Some((sources, counted(weapon, 1)?));
            }
        }
    }
    None
}

#[cfg(test)]
fn restock_plan(
    bag: &Bag,
    upgrade_slot: usize,
    raw: &[u8],
    limit: u32,
    native: &impl filters::Native,
) -> Option<(Bag, u32)> {
    let (mut plans, moved) =
        restock_plan_ordered(bag, upgrade_slot, 0, [(0, bag)], raw, limit, native)?;
    Some((plans.pop()?.1, moved))
}

type RestockPlan = (Vec<(u64, Bag)>, u32);

pub(super) fn restock_plan_ordered<'a>(
    bag: &Bag,
    upgrade_slot: usize,
    root: u64,
    targets: impl IntoIterator<Item = (u64, &'a Bag)>,
    raw: &[u8],
    limit: u32,
    native: &impl filters::Native,
) -> Option<RestockPlan> {
    let filter = restock::restock_filter(bag, upgrade_slot)?;
    if filter.matches(raw, &bag.items, &bag.settings, native) != Some(true) {
        return None;
    }
    let count = amount(raw)?;
    let mut remaining = count;
    let mut plans = Vec::new();
    // RestockUpgradeWrapper.java:53–62 uses the upgrade-processing inventory;
    // InceptionInventoryHandler.java:45–54 routes children through their I/O filters.
    for (id, target) in targets {
        if !filters::processing_allowed(target, id != root, raw, true, native) {
            continue;
        }
        let mut trial = target.clone();
        let previous = remaining;
        remaining = insert_with_void(&mut trial, raw, remaining, limit, native, false)?;
        if remaining < previous {
            processing::schedule_insert_compaction(&mut trial, &target.items);
            plans.push((id, trial));
        }
        if remaining == 0 {
            break;
        }
    }
    (remaining < count).then_some((plans, count - remaining))
}

pub(super) fn deposit_offer(
    bag: &Bag,
    upgrade_slot: usize,
    slot: usize,
    target: &[Stack],
    limit: u32,
    native: &impl filters::Native,
) -> Option<Vec<u8>> {
    deposit_offer_from(bag, upgrade_slot, bag, false, slot, target, limit, native)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn deposit_offer_from(
    upgrade_bag: &Bag,
    upgrade_slot: usize,
    source: &Bag,
    nested: bool,
    slot: usize,
    target: &[Stack],
    limit: u32,
    native: &impl filters::Native,
) -> Option<Vec<u8>> {
    let raw = source.items.get(slot)?.as_deref()?;
    let filter = deposit::filter(upgrade_bag, upgrade_slot)?;
    if !ordinary(raw)
        || !filters::processing_allowed(source, nested, raw, false, native)
        // Inventory mode matches the destination's initial contents, never
        // the backpack's memory slots.
        || filter.matches(raw, target, &settings::Settings::default(), native) != Some(true)
    {
        return None;
    }
    let count = if source.infinity() != 0 {
        limit.min(i32::MAX as u32)
    } else {
        amount(raw)?.min(limit)
    };
    (count > 0).then(|| counted(raw, count)).flatten()
}

pub(super) fn deposit_debit(bag: &Bag, slot: usize, moved: u32) -> Option<Bag> {
    let raw = bag.items.get(slot)?.as_deref()?;
    // InfinityInventoryPart.extract returns the requested amount without
    // changing the seed; the archive comparison still guards the source.
    if bag.infinity() != 0 {
        return (ordinary(raw) && moved <= i32::MAX as u32).then(|| bag.clone());
    }
    let remaining = amount(raw)?.checked_sub(moved)?;
    let mut trial = bag.clone();
    trial.items[slot] = if remaining == 0 {
        None
    } else {
        Some(counted(raw, remaining)?)
    };
    Some(trial)
}

pub(super) fn deposit_accepted(
    offered: &[u8],
    remainder: &[u8],
    native: &impl filters::Native,
) -> Option<u32> {
    let count = amount(offered)?;
    if remainder.is_empty() {
        return Some(count);
    }
    if !equal_resource(offered, remainder, native) {
        return None;
    }
    count.checked_sub(amount(remainder)?)
}

fn insert_pickup(
    bag: &mut Bag,
    raw: &[u8],
    remaining: u32,
    limit: u32,
    native: &impl filters::Native,
) -> Option<u32> {
    insert(bag, raw, remaining, limit, native)
}

pub(super) fn extract(
    bag: &mut Bag,
    raw: &[u8],
    limit: u32,
    native: &impl filters::Native,
) -> Option<u32> {
    if !ordinary(raw) {
        return Some(0);
    }
    if bag.infinity() != 0 {
        // Extraction is unrestricted by actor, but must match an existing
        // seed exactly. Never consume or replace the saved physical stack.
        return Some(
            if bag
                .items
                .iter()
                .flatten()
                .any(|seed| processing::safe_stack(seed) && equal_resource(seed, raw, native))
            {
                limit
            } else {
                0
            },
        );
    }
    let mut moved = 0;
    for slot in &mut bag.items {
        let Some(existing) = slot.as_deref() else {
            continue;
        };
        if !equal_resource(existing, raw, native) {
            continue;
        }
        let count = amount(existing)?;
        let take = count.min(limit - moved);
        *slot = if count == take {
            None
        } else {
            Some(counted(existing, count - take)?)
        };
        moved += take;
        if moved == limit {
            break;
        }
    }
    Some(moved)
}

#[derive(Clone, Copy)]
enum CandidateMode {
    CarriedPrimary,
    Active,
    ActivePrimary,
    Magnet,
}

fn candidates(
    world: World<'_>,
    player: Entity<'_>,
    store: &Store,
    snapshot: &InventorySnapshot,
    mode: CandidateMode,
) -> Option<Vec<u64>> {
    let active = ACTIVE.try_lock().ok()?;
    let owner = matches!(mode, CandidateMode::Magnet | CandidateMode::Active)
        .then(|| Owner::capture(player))
        .flatten();
    let roots: Vec<_> = active
        .iter()
        .filter_map(|(&id, view)| {
            let context = view.context;
            let own_view = owner.is_some_and(|owner| {
                context.owner == owner && context.placed.is_none() && store.valid_context(context)
            });
            (!own_view).then_some(id)
        })
        .collect();
    candidate_ids(store, snapshot, mode, &roots, |id| {
        no_foreign_carrier(world, Some(player.id()), id)
    })
}

fn candidate_ids(
    store: &Store,
    snapshot: &InventorySnapshot,
    mode: CandidateMode,
    active_roots: &[u64],
    foreign_clear: impl Fn(u64) -> bool,
) -> Option<Vec<u64>> {
    if snapshot.slots.len() != 41 || snapshot.selected > 8 {
        return None;
    }
    let mut result = Vec::new();
    for index in [38, 40].into_iter().chain(0..36) {
        let eligible = match mode {
            CandidateMode::CarriedPrimary => true,
            CandidateMode::Magnet => nerfs::inventory_tick_slot(index as u32, snapshot.selected),
            CandidateMode::Active | CandidateMode::ActivePrimary => nerfs::active_slot(index),
        };
        if !eligible {
            continue;
        }
        let Some((id, tier)) = single_bag(snapshot.slots.get(index)?) else {
            continue;
        };
        let canonical = store.canonical(id);
        if (!matches!(mode, CandidateMode::Active) && canonical != id)
            || store.root_lockout(id, tier).is_some()
            || !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
            || !foreign_clear(id)
            || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
            || active_roots.contains(&id)
        {
            continue;
        }
        if active_roots
            .iter()
            .any(|root| store.canonical(*root) == canonical)
        {
            continue;
        }
        if !result.contains(&canonical) {
            result.push(canonical);
        }
        if canonical != id || store.bags[&canonical].tier != tier {
            continue;
        }
        for child_id in inception::held_members(store, id, snapshot)
            .into_iter()
            .skip(1)
        {
            if !active_roots.contains(&child_id)
                && !result.contains(&child_id)
                && foreign_clear(child_id)
            {
                result.push(child_id);
            }
        }
    }
    Some(result)
}

// Keep every compared participant explicit at the durable commit boundary.
#[allow(clippy::too_many_arguments)]
pub(super) fn commit(
    world: World<'_>,
    player: Entity<'_>,
    host: &Host,
    key: Key,
    before: Option<&[u8]>,
    store: &Store,
    snapshot: &InventorySnapshot,
    replacement: &[Vec<u8>],
    selected_after: Option<u8>,
    item: Option<DroppedItemEdit<'_>>,
) -> Option<bool> {
    commit_using(
        world,
        player,
        host,
        key,
        before,
        store,
        snapshot,
        replacement,
        selected_after,
        item,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn commit_using(
    world: World<'_>,
    player: Entity<'_>,
    host: &Host,
    key: Key,
    before: Option<&[u8]>,
    store: &Store,
    snapshot: &InventorySnapshot,
    replacement: &[Vec<u8>],
    selected_after: Option<u8>,
    item: Option<DroppedItemEdit<'_>>,
    guard: Option<TransferGuard<'_>>,
) -> Option<bool> {
    if snapshot.slots.len() != 41 || replacement.len() != 41 {
        return None;
    }
    let journaled_pick = matches!(guard, Some(TransferGuard::BlockPick(_)));
    let bytes = store.encode()?;
    let slots: Vec<_> = snapshot
        .slots
        .iter()
        .zip(replacement)
        .enumerate()
        .take(if journaled_pick { 36 } else { 41 })
        .map(|(i, (old, new))| SlotEdit {
            slot: i as u32,
            expected: old,
            replacement: new,
        })
        .collect();
    let edit = ArchiveEdit {
        key,
        expected: before,
        replacement: &bytes,
        slots: &slots,
        selected: Some(snapshot.selected),
        selected_after,
        cursor: (!journaled_pick).then_some(StackEdit {
            expected: &snapshot.cursor,
            replacement: &snapshot.cursor,
        }),
        item,
    };
    Some(match guard {
        Some(TransferGuard::BlockPick(transaction)) => transaction.compare(edit),
        Some(TransferGuard::Placed(cell)) => player_transactions::require_archive_cell_transfers()
            .ok()?
            .compare(world, player, edit, cell),
        None => host.transfers.compare(world, player, edit),
    })
}

pub(super) enum TransferGuard<'a> {
    BlockPick(BlockPickTransaction<'a>),
    Placed(CellEdit<'a>),
}

fn held_slot(snapshot: &InventorySnapshot, raw: &[u8]) -> Option<u32> {
    let mut matches = [u32::from(snapshot.selected), 40]
        .into_iter()
        .filter(|&slot| {
            snapshot
                .slots
                .get(slot as usize)
                .is_some_and(|stack| same_stack(&Some(stack.clone()), &Some(raw.to_vec())))
        });
    let slot = matches.next()?;
    matches.next().is_none().then_some(slot)
}

fn plan_initialization(
    store: &mut Store,
    snapshot: &InventorySnapshot,
    slot: u32,
    raw: &[u8],
    tier: u8,
) -> Option<(u64, Vec<Vec<u8>>)> {
    let current = snapshot.slots.get(slot as usize)?;
    if snapshot.slots.len() != 41
        || carrier(current) != Some((tier, Identity::Fresh))
        || !same_stack(&Some(current.clone()), &Some(raw.to_vec()))
    {
        return None;
    }
    let (id, replacement) = store.bind_fresh(current, tier)?;
    let mut slots = snapshot.slots.clone();
    slots[slot as usize] = replacement;
    Some((id, slots))
}

fn initialize(
    world: World<'_>,
    player: Entity<'_>,
    raw: &[u8],
    tier: u8,
    slot: impl FnOnce(&InventorySnapshot) -> Option<u32>,
) -> Option<u64> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)?;
    let mut store = match before.as_deref() {
        Some(bytes) => Store::decode(bytes)?,
        None => Store::default(),
    };
    let snapshot = host.transfers.snapshot(player)?;
    let (id, slots) = plan_initialization(&mut store, &snapshot, slot(&snapshot)?, raw, tier)?;
    commit(
        world,
        player,
        host,
        key,
        before.as_deref(),
        &store,
        &snapshot,
        &slots,
        None,
        None,
    )?
    .then_some(id)
}

pub(super) fn initialize_held(
    world: World<'_>,
    player: Entity<'_>,
    raw: &[u8],
    tier: u8,
) -> Option<u64> {
    initialize(world, player, raw, tier, |snapshot| {
        held_slot(snapshot, raw)
    })
}

pub(super) fn initialize_slot(
    world: World<'_>,
    player: Entity<'_>,
    slot: u32,
    raw: &[u8],
    tier: u8,
) -> Option<u64> {
    initialize(world, player, raw, tier, |_| Some(slot))
}

fn pickup_response_allowed(
    bag: &Bag,
    slot: usize,
    raw: &[u8],
    native: &impl filters::Native,
) -> bool {
    bag.upgrades
        .get(slot)
        .and_then(Option::as_deref)
        .is_some_and(|upgrade| {
            let Some((kind, _, _)) = filters::kind(upgrade) else {
                return false;
            };
            if !matches!(kind, filters::Kind::Pickup | filters::Kind::Magnet) {
                return false;
            }
            filters::Filter::read(upgrade).is_some_and(|filter| {
                filter.enabled
                    && (kind != filters::Kind::Magnet || filter.magnet.items)
                    && filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
            })
        })
}

#[cfg(test)]
fn pickup_allowed(bag: &Bag, raw: &[u8], native: &impl filters::Native) -> bool {
    (0..bag.upgrades.len()).any(|slot| pickup_response_allowed(bag, slot, raw, native))
}

fn pickup_responses(
    store: &mut Store,
    id: u64,
    raw: &[u8],
    mut remaining: u32,
    native: &impl filters::Native,
    mut insert_response: impl FnMut(&mut Store, u32) -> Option<u32>,
) -> Option<u32> {
    let slots = store.bags.get(&id)?.upgrades.len();
    for slot in 0..slots {
        if remaining == 0 {
            break;
        }
        if pickup_response_allowed(store.bags.get(&id)?, slot, raw, native) {
            remaining = insert_response(store, remaining)?;
        }
    }
    Some(remaining)
}

pub(super) fn pickup(world: World<'_>, player: Entity<'_>, entity: Entity<'_>, raw: &[u8]) -> bool {
    pickup_inner(world, player, entity, raw, None).unwrap_or(false)
}

fn magnet_range(bag: &Bag, slot: usize) -> Option<u8> {
    let raw = bag.upgrades.get(slot)?.as_deref()?;
    let (kind, advanced, _) = filters::kind(raw)?;
    let filter = filters::Filter::read(raw)?;
    (kind == filters::Kind::Magnet && filter.enabled && filter.magnet.items)
        .then(|| magnet::range(advanced))
}

fn magnet_xp_range(bag: &Bag, slot: usize) -> Option<u8> {
    let raw = bag.upgrades.get(slot)?.as_deref()?;
    let (kind, advanced, _) = filters::kind(raw)?;
    let filter = filters::Filter::read(raw)?;
    (kind == filters::Kind::Magnet && filter.enabled && filter.magnet.xp)
        .then(|| magnet::range(advanced))
}

fn magnet_bounds(position: [f64; 3], range: u8) -> ([f64; 3], [f64; 3]) {
    let r = f64::from(range);
    (
        position.map(|v| v.floor() - r),
        position.map(|v| v.floor() + 1.0 + r),
    )
}

fn persistent_marker(bytes: &[u8], marker: &str) -> bool {
    fastnbt::from_bytes::<HashMap<String, Value>>(bytes).is_ok_and(|data| data.contains_key(marker))
}

fn legacy_remote_marker(entity: Entity<'_>, marker: &str) -> bool {
    ["neoforge:persistent_data", "forge:persistent_data"]
        .iter()
        .any(|key| {
            entity
                .data(key)
                .is_some_and(|data| persistent_marker(&data, marker))
        })
}

fn remote_allowed(entity: Entity<'_>) -> bool {
    !entity.has_scoreboard_tag("PreventRemoteMovement")
        && entity
            .data("sophisticatedcore:prevent_remote_movement")
            .is_none()
        && !legacy_remote_marker(entity, "PreventRemoteMovement")
}

fn machine_remote_allowed(entity: Entity<'_>) -> bool {
    remote_allowed(entity)
        || entity.has_scoreboard_tag("AllowMachineRemoteMovement")
        || entity
            .data("sophisticatedcore:allow_machine_remote_movement")
            .is_some()
        || legacy_remote_marker(entity, "AllowMachineRemoteMovement")
}

#[cfg(test)]
#[test]
fn legacy_magnet_marker_uses_presence_not_boolean_truth() {
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("PreventRemoteMovement".to_owned(), Value::Byte(0)),
        ("Unrelated".to_owned(), Value::Int(42)),
    ]))
    .unwrap();
    assert!(persistent_marker(&bytes, "PreventRemoteMovement"));
    assert!(!persistent_marker(&bytes, "AllowMachineRemoteMovement"));
    assert!(!persistent_marker(b"invalid", "PreventRemoteMovement"));
}

fn pickup_inner(
    world: World<'_>,
    player: Entity<'_>,
    entity: Entity<'_>,
    raw: &[u8],
    remote: Option<(u64, usize)>,
) -> Option<bool> {
    if !admissible(raw) {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let host = HOST.get()?;
    if remote.is_some()
        && (entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
            || host.ground.pickup_delay(entity)? == i32::from(i16::MAX)
            || !remote_allowed(entity))
    {
        return Some(false);
    }
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let custody = match remote {
        Some(_) => Some(host.ground_item_custody.snapshot(player)?),
        None => None,
    };
    let contact_snapshot;
    let snapshot = if let Some(custody) = &custody {
        &custody.inventory
    } else {
        contact_snapshot = host.transfers.snapshot(player)?;
        &contact_snapshot
    };
    let mode = if remote.is_some() {
        CandidateMode::Magnet
    } else {
        CandidateMode::Active
    };
    let ids = candidates(world, player, &store, snapshot, mode)?;
    let info = host.stacks.info(raw)?;
    let count = amount(raw)?;
    let mut remaining = count;
    for &id in &ids {
        if !inception::upgrades_enabled() && store.nested(id) {
            continue;
        }
        let mut insert_response = |store: &mut Store, mut remaining| {
            for target in inception::ordered(store, id, &ids, inception::inventories_enabled()) {
                let bag = store.bags.get_mut(&target)?;
                if !filters::processing_allowed(bag, target != id, raw, true, &host.stacks) {
                    continue;
                }
                let previous = remaining;
                let before_items = bag.items.clone();
                remaining = insert_pickup(bag, raw, remaining, info.max_count, &host.stacks)?;
                if remaining < previous {
                    processing::schedule_insert_compaction(bag, &before_items);
                    processing::automatic_compaction(world, bag);
                }
                if remaining == 0 {
                    break;
                }
            }
            Some(remaining)
        };
        if let Some((target, slot)) = remote {
            if target != id {
                continue;
            }
            let bag = store.bags.get(&id)?;
            let range = magnet_range(bag, slot)?;
            let (min, max) = magnet_bounds(player.view()?.position, range);
            let body = entity.body()?;
            if !(0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i])
                || !pickup_response_allowed(bag, slot, raw, &host.stacks)
            {
                return Some(false);
            }
            remaining = insert_response(&mut store, remaining)?;
        } else {
            remaining = pickup_responses(
                &mut store,
                id,
                raw,
                remaining,
                &host.stacks,
                &mut insert_response,
            )?;
        }
        if remaining == 0 {
            break;
        }
    }
    if count == remaining {
        return Some(false);
    }
    if let Some(custody) = custody {
        return Some(host.ground_item_custody.compare_item(
            entity,
            player,
            custody,
            key,
            raw,
            count - remaining,
            &before,
            &store.encode()?,
        ));
    }
    let remainder = counted(raw, remaining)?;
    let committed = commit(
        world,
        player,
        host,
        key,
        Some(&before),
        &store,
        snapshot,
        &snapshot.slots,
        None,
        Some(DroppedItemEdit {
            entity,
            uuid: host.mobs.uuid(entity)?,
            stack: StackEdit {
                expected: raw,
                replacement: &remainder,
            },
        }),
    )?;
    if committed && let Some(owner) = Owner::capture(player) {
        let view = ACTIVE.try_lock().ok().and_then(|views| {
            views.values().find_map(|view| {
                let ctx = view.context;
                (ctx.owner == owner
                    && ctx.placed.is_none()
                    && ids.contains(&store.canonical(ctx.root().0))
                    && store.valid_context(ctx))
                .then_some(ctx)
            })
        });
        if let Some(view) = view {
            queue_capability_refresh(world, view);
        }
    }
    Some(committed)
}

pub(super) fn journaled_block_pick<'a>(
    world: World<'a>,
    player: Entity<'a>,
    raw: &'a [u8],
    transaction: BlockPickTransaction<'a>,
) -> bool {
    pick_inner(world, player, raw, transaction).unwrap_or(false)
}

fn pick_slot(
    snapshot: &InventorySnapshot,
    enchantments: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<usize> {
    let selected = usize::from(snapshot.selected);
    if selected >= 9 || snapshot.slots.len() != 41 {
        return None;
    }
    let mut indices = (0..9).map(|offset| (selected + offset) % 9);
    Some(
        indices
            .clone()
            .find(|&index| snapshot.slots[index].is_empty())
            .or_else(|| {
                indices.find(|&index| {
                    !enchantments(&snapshot.slots[index])
                        .and_then(|raw| stack_fields(&raw))
                        .is_some_and(|fields| {
                            matches!(fields.get("value"), Some(Value::Compound(levels)) if !levels.is_empty())
                        })
                })
            })
            .unwrap_or(selected),
    )
}

/// Relocate the displaced stack into main inventory without touching the
/// destination slot. Commit only if its entire count fits, including merges.
fn relocate_main(
    slots: &mut [Vec<u8>],
    selected: usize,
    limit: u32,
    native: &impl filters::Native,
) -> Option<bool> {
    let raw = slots.get(selected)?.clone();
    if raw.is_empty() {
        return Some(true);
    }
    if limit == 0 || slots.len() != 41 || selected >= 9 {
        return None;
    }
    let mut remaining = amount(&raw)?;
    let mut trial = slots.to_vec();
    for empty in [false, true] {
        for (index, dest) in trial.iter_mut().take(36).enumerate() {
            if index == selected || dest.is_empty() != empty {
                continue;
            }
            let current = if empty {
                0
            } else if equal_resource(dest, &raw, native) {
                amount(dest)?
            } else {
                continue;
            };
            let moved = remaining.min(limit.saturating_sub(current));
            if moved > 0 {
                *dest = counted(if empty { &raw } else { dest }, current + moved)?;
                remaining -= moved;
            }
            if remaining == 0 {
                trial[selected].clear();
                slots.clone_from_slice(&trial);
                return Some(true);
            }
        }
    }
    Some(false)
}

fn pick_extract(
    sources: &mut [(u64, Bag)],
    owner: u64,
    raw: &[u8],
    limit: u32,
    native: &impl filters::Native,
) -> Option<u32> {
    let mut moved = 0;
    for (id, bag) in sources {
        if filters::processing_allowed(bag, *id != owner, raw, false, native) {
            moved += extract(bag, raw, limit - moved, native)?;
            if moved == limit {
                break;
            }
        }
    }
    Some(moved)
}

fn pick_inner(
    world: World<'_>,
    player: Entity<'_>,
    raw: &[u8],
    transaction: BlockPickTransaction<'_>,
) -> Option<bool> {
    if !ordinary(raw) {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let snapshot = host.transfers.snapshot(player)?;
    let ids = candidates(
        world,
        player,
        &store,
        &snapshot,
        CandidateMode::CarriedPrimary,
    )?;
    let limit = host.stacks.info(raw)?.max_count;
    let selected = pick_slot(&snapshot, |stack| {
        host.stacks.component(stack, "minecraft:enchantments")
    })?;
    // Native inventory selection takes precedence, even if a matching
    // stack appeared between the native check and our snapshot.
    if snapshot.slots[..36]
        .iter()
        .any(|stack| equal_resource(stack, raw, &host.stacks))
    {
        return Some(false);
    }
    for &id in &ids {
        if !inception::upgrades_enabled() && store.nested(id) {
            continue;
        }
        let bag = store.bags.get(&id)?;
        if !bag.upgrades.iter().flatten().any(|upgrade| {
            filters::kind(upgrade)
                .is_some_and(|(kind, advanced, _)| kind == filters::Kind::Refill && advanced)
                && filters::Filter::read(upgrade)
                    .is_some_and(|filter| filter.enabled && filter.block_pick)
        }) {
            continue;
        }
        let mut sources = inception::ordered(&store, id, &ids, inception::inventories_enabled())
            .into_iter()
            .map(|source| Some((source, store.bags.get(&source)?.clone())))
            .collect::<Option<Vec<_>>>()?;
        let moved = pick_extract(&mut sources, id, raw, limit, &host.stacks)?;
        if moved == 0 {
            continue;
        }
        let mut slots = snapshot.slots.clone();
        let previous = &snapshot.slots[selected];
        if !previous.is_empty() {
            let previous_limit = host.stacks.info(previous)?.max_count;
            let mut stash = sources.clone();
            let mut remaining = amount(previous)?;
            if ordinary(previous) {
                for (source, bag) in &mut stash {
                    if filters::processing_allowed(bag, *source != id, previous, true, &host.stacks)
                    {
                        remaining = insert(bag, previous, remaining, previous_limit, &host.stacks)?;
                        if remaining == 0 {
                            break;
                        }
                    }
                }
            }
            if remaining == 0 {
                sources = stash;
            } else if !relocate_main(&mut slots, selected, previous_limit, &host.stacks)? {
                continue;
            }
        }
        slots[selected] = counted(raw, moved)?;
        for (source, mut trial) in sources {
            let bag = store.bags.get_mut(&source)?;
            if trial.items != bag.items {
                processing::schedule_insert_compaction(&mut trial, &bag.items);
                processing::schedule_extraction_compaction(world, &mut trial, &bag.items);
                processing::automatic_compaction(world, &mut trial);
                *bag = trial;
            }
        }
        return commit_using(
            world,
            player,
            host,
            key,
            Some(&before),
            &store,
            &snapshot,
            &slots,
            Some(selected as u8),
            None,
            Some(TransferGuard::BlockPick(transaction)),
        );
    }
    Some(false)
}

// The cursor and selected slot are distinct authoritative inventory preimages.
#[allow(clippy::too_many_arguments)]
fn refill_one(
    bag: &mut Bag,
    slots: &mut [Vec<u8>],
    cursor: &[u8],
    selected: u8,
    raw: &[u8],
    target: u8,
    limit: u32,
    native: &impl filters::Native,
) -> Option<u32> {
    if !ordinary(raw) || limit == 0 || selected >= 9 || slots.len() != 41 {
        return Some(0);
    }
    let indices: Vec<usize> = match target {
        0 => (0..36).chain(std::iter::once(40)).collect(),
        1 => vec![usize::from(selected)],
        2 => vec![40],
        3..=11 => vec![usize::from(target - 3)],
        _ => return None,
    };
    let present = indices
        .iter()
        .filter_map(|&i| {
            equal_resource(&slots[i], raw, native)
                .then(|| amount(&slots[i]))
                .flatten()
        })
        .fold(0u32, u32::saturating_add);
    let carried = if equal_resource(cursor, raw, native) {
        amount(cursor)?
    } else {
        0
    };
    let missing = limit.saturating_sub(present).saturating_sub(carried);
    if missing == 0 {
        return Some(0);
    }
    let mut source = bag.clone();
    let available = extract(&mut source, raw, missing, native)?;
    let mut remaining = available;
    let mut dest = slots.to_vec();
    for empty in [false, true] {
        for &i in &indices {
            if remaining == 0 {
                break;
            }
            if dest[i].is_empty() != empty {
                continue;
            }
            let count = if empty {
                0
            } else if equal_resource(&dest[i], raw, native) {
                amount(&dest[i])?
            } else {
                continue;
            };
            let added = remaining.min(limit.saturating_sub(count));
            if added > 0 {
                dest[i] = counted(if empty { raw } else { &dest[i] }, count + added)?;
                remaining -= added;
            }
        }
    }
    let moved = available - remaining;
    if moved > 0 {
        if moved == available {
            *bag = source;
        } else if extract(bag, raw, moved, native)? != moved {
            return None;
        }
        slots.clone_from_slice(&dest);
    }
    Some(moved)
}

fn placed_refill_in_range(body: &moddedmc_api::abi::EntityBody, block: [i32; 3]) -> bool {
    (0..3).all(|axis| {
        let b = f64::from(block[axis]);
        body.max[axis] > b - 3.0 && body.min[axis] < b + 4.0
    })
}

fn placed_primary_tier(store: &Store, root: u64) -> Option<u8> {
    let (carrier, tier) = single_bag(&store.placed.get(&root)?.stack)?;
    (carrier == root
        && store.canonical(root) == root
        && !store.nested(root)
        && store
            .bags
            .get(&root)
            .is_some_and(|bag| bag.valid() && bag.tier == tier))
    .then_some(tier)
}

fn placed_refill_candidates(
    store: &Store,
    root: u64,
    snapshot: &InventorySnapshot,
    active: &[u64],
    foreign_clear: impl Fn(u64) -> bool,
) -> Option<Vec<u64>> {
    placed_primary_tier(store, root)?;
    if active.iter().any(|id| store.canonical(*id) == root)
        || snapshot
            .slots
            .iter()
            .chain(std::iter::once(&snapshot.cursor))
            .any(|raw| stack_bag(raw).is_some_and(|(id, _)| id == root))
        || !foreign_clear(root)
    {
        return None;
    }
    Some(
        inception::held_members(store, root, snapshot)
            .into_iter()
            .filter(|id| *id == root || (!active.contains(id) && foreign_clear(*id)))
            .collect(),
    )
}

fn refill_filters(bag: &Bag) -> impl Iterator<Item = filters::Filter> + '_ {
    bag.upgrades.iter().flatten().filter_map(|upgrade| {
        if filters::kind(upgrade)?.0 != filters::Kind::Refill {
            return None;
        }
        filters::Filter::read(upgrade).filter(|filter| filter.enabled)
    })
}

fn refill(
    world: World<'_>,
    player: Entity<'_>,
    placed: Option<u64>,
    before: &[u8],
    mut store: Store,
) -> Option<bool> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let snapshot = host.transfers.snapshot(player)?;
    let (ids, cell) = if let Some(id) = placed {
        let placement = store.placed.get(&id)?;
        let (_, tier) = single_bag(&placement.stack)?;
        if !placed_refill_in_range(&player.body()?, placement.position) {
            return Some(false);
        }
        let cell =
            placed_transfer::live_carrier_snapshot(world, &store, id, tier, placement.position)?;
        let active: Vec<_> = ACTIVE.try_lock().ok()?.keys().copied().collect();
        let ids = placed_refill_candidates(&store, id, &snapshot, &active, |id| {
            no_foreign_carrier(world, None, id)
        })?;
        let [x, y, z] = placement.position;
        (ids, Some((Pos { x, y, z }, cell)))
    } else {
        (
            candidates(
                world,
                player,
                &store,
                &snapshot,
                CandidateMode::ActivePrimary,
            )?,
            None,
        )
    };
    let mut slots = snapshot.slots.clone();
    let mut changed = false;
    for &id in &ids {
        if !inception::upgrades_enabled() && store.nested(id) {
            continue;
        }
        let bag = store.bags.get(&id)?;
        let filters: Vec<_> = refill_filters(bag).collect();
        for filter in filters {
            for (template, target) in filter.templates.iter().zip(filter.targets) {
                let Some(raw) = template.as_deref() else {
                    continue;
                };
                let Some(info) = host.stacks.info(raw) else {
                    continue;
                };
                for source in inception::ordered(&store, id, &ids, inception::inventories_enabled())
                {
                    let bag = store.bags.get_mut(&source)?;
                    if !filters::processing_allowed(bag, source != id, raw, false, &host.stacks) {
                        continue;
                    }
                    let before_items = bag.items.clone();
                    changed |= refill_one(
                        bag,
                        &mut slots,
                        &snapshot.cursor,
                        snapshot.selected,
                        raw,
                        target,
                        info.max_count,
                        &host.stacks,
                    )? > 0;
                    processing::schedule_extraction_compaction(world, bag, &before_items);
                    changed |= processing::automatic_compaction(world, bag);
                }
            }
        }
    }
    if !changed {
        return Some(false);
    }
    commit_using(
        world,
        player,
        host,
        key,
        Some(before),
        &store,
        &snapshot,
        &slots,
        None,
        None,
        cell.as_ref().map(|(position, cell)| {
            TransferGuard::Placed(CellEdit {
                position: *position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(&cell.nbt),
            })
        }),
    )
}

pub(super) fn tick(world: World<'_>, host: &Host) {
    let (has_bags, has_placed) = super::store_summary(world);
    if !has_bags && !has_placed {
        return;
    }
    let (Some(&key), Some(dimension)) = (KEY.get(), world.dimension_id()) else {
        return;
    };
    for player in host.entities.players(world) {
        host.entities.with_entity(world, player, |entity| {
            let _lock = STORE_LOCK.try_lock().ok()?;
            let before = host.transfers.read(world, key)??;
            let store = Store::decode(&before)?;
            let mut nearby = Vec::new();
            if let Some(body) = entity.body() {
                for (&id, placement) in &store.placed {
                    if placement.dimension == dimension
                        && placed_refill_in_range(&body, placement.position)
                        && store.canonical(id) == id
                        && inception::upgrade_bags(&inception::members(&store, id)).any(|member| {
                            store
                                .bags
                                .get(&member)
                                .is_some_and(|bag| refill_filters(bag).next().is_some())
                        })
                    {
                        nearby.push(id);
                    }
                }
            }
            refill(world, entity, None, &before, store);
            for id in nearby {
                let before = host.transfers.read(world, key)??;
                let store = Store::decode(&before)?;
                refill(world, entity, Some(id), &before, store);
            }
            Some(())
        });
    }
}

#[derive(Clone, Copy)]
struct MagnetJob {
    bag: u64,
    slot: usize,
    range: u8,
    items: bool,
    xp: bool,
}

// Core uses an independent cooldown per installed magnet. A rejected scan
// must not keep walking the same ground entities every ten ticks.
type CarriedMagnetKey = (usize, u64, usize);
static CARRIED_MAGNET_COOLDOWNS: LazyLock<Mutex<HashMap<CarriedMagnetKey, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn magnet_job(bag: &Bag, id: u64, slot: usize) -> Option<MagnetJob> {
    let raw = bag.upgrades.get(slot)?.as_deref()?;
    let (kind, advanced, _) = filters::kind(raw)?;
    let filter = filters::Filter::read(raw)?;
    if kind != filters::Kind::Magnet || !filter.enabled {
        return None;
    }
    Some(MagnetJob {
        bag: id,
        slot,
        range: magnet::range(advanced),
        items: filter.magnet.items,
        xp: filter.magnet.xp,
    })
}

fn magnet_jobs(world: World<'_>, host: &Host, player: Entity<'_>) -> Option<Vec<MagnetJob>> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let store = read(world)?;
    let snapshot = host.transfers.snapshot(player)?;
    let ids = candidates(world, player, &store, &snapshot, CandidateMode::Magnet)?;
    let mut jobs = Vec::new();
    for &id in &ids {
        if !inception::upgrades_enabled() && store.nested(id) {
            continue;
        }
        let bag = store.bags.get(&id)?;
        for slot in 0..bag.upgrades.len() {
            if let Some(mut job) = magnet_job(bag, id, slot) {
                job.xp &= inception::ordered(&store, id, &ids, inception::upgrades_enabled())
                    .iter()
                    .any(|target| store.bags.get(target).is_some_and(xp::can_fill_orb));
                jobs.push(job);
            }
        }
    }
    Some(jobs)
}

pub(super) fn tick_magnets(world: World<'_>, host: &Host, now: u64) {
    if let Ok(mut cooldowns) = CARRIED_MAGNET_COOLDOWNS.lock() {
        cooldowns.retain(|key, until| key.0 != world.id() || *until > now);
    }
    for id in host.entities.players(world) {
        host.entities.with_entity(world, id, |player| {
            if player.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
                || host.mobs.game_mode(player) == Some(3)
            {
                return None;
            }
            let jobs = magnet_jobs(world, host, player)?;
            let position = player.view()?.position;
            let mut changed = false;
            for job in jobs {
                let key = (world.id(), job.bag, job.slot);
                if CARRIED_MAGNET_COOLDOWNS
                    .lock()
                    .map_or(true, |cooldowns| cooldowns.contains_key(&key))
                {
                    continue;
                }
                let (min, max) = magnet_bounds(position, job.range);
                let target = (job.bag, job.slot);
                let mut cooldown = 40;
                if job.items {
                    let entities = host.ground.query(world, min, max, false);
                    let empty = entities.is_empty();
                    let mut collected = false;
                    for id in entities {
                        collected |= host
                            .entities
                            .with_entity(world, id, |entity| {
                                host.stacks.entity_stack(entity).is_some_and(|raw| {
                                    pickup_inner(world, player, entity, &raw, Some(target))
                                        == Some(true)
                                })
                            })
                            .unwrap_or(false);
                    }
                    changed |= collected;
                    cooldown = magnet::item_cooldown(true, empty, collected);
                }
                if job.xp {
                    let mut blocked = false;
                    for id in host.ground.query(world, min, max, true) {
                        blocked = host
                            .entities
                            .with_entity(world, id, |entity| {
                                if !remote_allowed(entity)
                                    || entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
                                {
                                    return false;
                                }
                                let collected =
                                    magnet_xp_take(world, host, entity, Some(player), None, target)
                                        == Some(true);
                                changed |= collected;
                                !collected
                            })
                            .unwrap_or(false);
                        if blocked {
                            break;
                        }
                    }
                    cooldown = cooldown.min(magnet::xp_cooldown(true, blocked));
                }
                if let Ok(mut cooldowns) = CARRIED_MAGNET_COOLDOWNS.lock() {
                    cooldowns.insert(key, now.saturating_add(cooldown));
                }
            }
            if changed {
                refresh_magnet_view(world, host, Some(player.id()), None, now);
            }
            Some(())
        });
    }
}

// Managed clicks compare exact archive preimages. Refresh the same page after
// a durable ground transfer if its displayed storage or tank changed.
fn refresh_magnet_view(
    world: World<'_>,
    host: &Host,
    owner: Option<i32>,
    placed: Option<u64>,
    now: u64,
) {
    let Some(store) = read(world) else { return };
    let context = ACTIVE.try_lock().ok().and_then(|views| {
        views.values().find_map(|view| {
            let ctx = view.context;
            let belongs = match placed {
                Some(root) => ctx.placed.is_some() && ctx.root().0 == root,
                None => ctx.placed.is_none() && Some(ctx.owner.entity) == owner,
            };
            if !belongs || !store.valid_context(ctx) {
                return None;
            }
            let before = view.bag.as_ref()?;
            let after = store.bags.get(&store.canonical(ctx.bag))?;
            let changed = if let Some(index) = tank::index(ctx.page) {
                !same_stack(before.upgrades.get(index)?, after.upgrades.get(index)?)
            } else {
                let page = ctx
                    .settings_page()
                    .map(|(_, page)| page)
                    .or_else(|| ctx.selector_page())
                    .unwrap_or_else(|| ctx.storage_page());
                match (before.page(page), after.page(page)) {
                    (Some(before), Some(after)) => {
                        before.iter().zip(after).any(|(a, b)| !same_stack(a, b))
                    }
                    _ => false,
                }
            };
            changed.then_some(ctx)
        })
    });
    let (Some(ctx), Some(&kind)) = (context, KIND.get()) else {
        return;
    };
    host.entities
        .with_entity(world, ctx.owner.entity, |entity| {
            if let Some(player) = entity.as_player()
                && ctx.owner.matches(entity)
                && host.cursor.get(&player, kind, ctx.menu).is_some()
            {
                open(
                    world,
                    entity,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                    now,
                );
            }
        });
}

fn placed_magnet_members(
    world: World<'_>,
    store: &Store,
    root: u64,
) -> Option<(Vec<u64>, Pos, content::EntitySnapshot)> {
    let placement = store.placed.get(&root)?;
    let tier = placed_primary_tier(store, root)?;
    let cell =
        placed_transfer::live_carrier_snapshot(world, store, root, tier, placement.position)?;
    if !no_foreign_carrier(world, None, root) {
        return None;
    }
    let mut members = inception::members(store, root);
    let views = ACTIVE.lock().ok()?;
    if views.iter().any(|(&id, view)| {
        let ctx = view.context;
        (store.canonical(id) == root || members.contains(&id))
            && (id != root || ctx.placed.is_none() || !store.valid_context(ctx))
    }) {
        return None;
    }
    drop(views);
    members.retain(|&id| id == root || no_foreign_carrier(world, None, id));
    let [x, y, z] = placement.position;
    Some((members, Pos { x, y, z }, cell))
}

fn fill_orb_points(store: &mut Store, targets: &[u64], points: u32) -> Option<u32> {
    let mut remaining = points;
    for target in targets {
        remaining -= xp::fill_from_orb(store.bags.get_mut(target)?, remaining);
        if remaining == 0 {
            break;
        }
    }
    Some(points - remaining)
}

fn plan_orb_credit(
    mut store: Store,
    targets: &[u64],
    orb: moddedmc_api::abi::ExperienceOrbSnapshot,
) -> Option<(Store, u32)> {
    if orb.value == 0
        || orb.value > i16::MAX as u32
        || orb.count == 0
        || orb.count > i32::MAX as u32
        || orb.total != u64::from(orb.value) * u64::from(orb.count)
    {
        return None;
    }
    let requested = orb.total.min(u64::from(u32::MAX)) as u32;
    let moved = fill_orb_points(&mut store, targets, requested)?;
    (moved != 0).then_some((store, moved))
}

fn magnet_xp_take(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    player: Option<Entity<'_>>,
    root: Option<u64>,
    target: (u64, usize),
) -> Option<bool> {
    let (id, slot) = target;
    if entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
        return Some(false);
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let store = Store::decode(&before)?;
    let (members, position, custody, placed) = if let Some(player) = player {
        if !remote_allowed(entity) || (!inception::upgrades_enabled() && store.nested(id)) {
            return Some(false);
        }
        let custody = host.ground_custody.snapshot(player)?;
        let members = candidates(
            world,
            player,
            &store,
            &custody.inventory,
            CandidateMode::Magnet,
        )?;
        (members, player.view()?.position, Some(custody), None)
    } else {
        let root = root?;
        if !machine_remote_allowed(entity) {
            return Some(false);
        }
        let (members, pos, cell) = placed_magnet_members(world, &store, root)?;
        if !inception::upgrade_bags(&members).any(|member| member == id) {
            return Some(false);
        }
        (
            members,
            store.placed.get(&root)?.position.map(f64::from),
            None,
            Some((pos, cell)),
        )
    };
    if !members.contains(&id) {
        return Some(false);
    }
    let range = magnet_xp_range(store.bags.get(&id)?, slot)?;
    let (min, max) = magnet_bounds(position, range);
    let body = entity.body()?;
    if !(0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i]) {
        return Some(false);
    }
    let orb = host.effects.experience_orb_snapshot(entity)?;
    let targets = inception::ordered(&store, id, &members, inception::upgrades_enabled());
    let Some((store, moved)) = plan_orb_credit(store, &targets, orb) else {
        return Some(false);
    };
    let replacement = store.encode()?;
    Some(match (player, custody, placed) {
        (Some(player), Some(custody), None) => host.ground_custody.compare_experience(
            entity,
            player,
            custody,
            key,
            orb,
            u64::from(moved),
            &before,
            &replacement,
        ),
        (None, None, Some((position, cell))) => host.ground_placed.compare_experience(
            world,
            entity,
            BlockEntityEdit {
                position,
                expected: &cell,
                replacement: &cell.nbt,
            },
            key,
            orb,
            u64::from(moved),
            &before,
            &replacement,
        ),
        _ => return None,
    })
}

fn placed_magnet_take(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    root: u64,
    target: (u64, usize),
) -> Option<bool> {
    let (id, slot) = target;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let (members, position, cell) = placed_magnet_members(world, &store, root)?;
    if !inception::upgrade_bags(&members).any(|member| member == id)
        || entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
        || host.ground.pickup_delay(entity)? == i32::from(i16::MAX)
        || !machine_remote_allowed(entity)
    {
        return Some(false);
    }
    let bag = store.bags.get(&id)?;
    let range = magnet_range(bag, slot)?;
    let (min, max) = magnet_bounds(store.placed.get(&root)?.position.map(f64::from), range);
    let body = entity.body()?;
    if !(0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i]) {
        return Some(false);
    }
    let raw = host.stacks.entity_stack(entity)?;
    if !admissible(&raw) || !pickup_response_allowed(bag, slot, &raw, &host.stacks) {
        return Some(false);
    }
    let count = amount(&raw)?;
    let limit = host.stacks.info(&raw)?.max_count;
    let mut remaining = count;
    for target in inception::ordered(&store, id, &members, inception::inventories_enabled()) {
        let bag = store.bags.get_mut(&target)?;
        if !filters::processing_allowed(bag, target != id, &raw, true, &host.stacks) {
            continue;
        }
        let previous = remaining;
        let before_items = bag.items.clone();
        remaining = insert_pickup(bag, &raw, remaining, limit, &host.stacks)?;
        if remaining < previous {
            processing::schedule_insert_compaction(bag, &before_items);
            processing::automatic_compaction(world, bag);
        }
        if remaining == 0 {
            break;
        }
    }
    if count == remaining {
        return Some(false);
    }
    let after = store.encode()?;
    Some(host.ground_placed.compare_item(
        world,
        entity,
        BlockEntityEdit {
            position,
            expected: &cell,
            replacement: &cell.nbt,
        },
        key,
        &raw,
        count - remaining,
        &before,
        &after,
    ))
}

type MagnetCooldownKey = (usize, u64, u64, usize);
static PLACED_MAGNET_COOLDOWNS: LazyLock<Mutex<HashMap<MagnetCooldownKey, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn tick_placed_magnets(world: World<'_>, host: &Host, now: u64) {
    let Some(store) = read(world) else { return };
    if let Ok(mut cooldowns) = PLACED_MAGNET_COOLDOWNS.lock() {
        cooldowns.retain(|key, until| key.0 != world.id() || *until > now);
    }
    for (&root, placement) in &store.placed {
        if world.dimension_id() != Some(placement.dimension.as_str())
            || !placed_transfer::loaded_placement(world, placement)
        {
            continue;
        }
        let Some((members, _, _)) = placed_magnet_members(world, &store, root) else {
            continue;
        };
        let mut changed = false;
        for id in inception::upgrade_bags(&members) {
            let Some(bag) = store.bags.get(&id) else {
                continue;
            };
            for slot in 0..bag.upgrades.len() {
                let Some(job) = magnet_job(bag, id, slot) else {
                    continue;
                };
                let key = (world.id(), root, id, slot);
                if PLACED_MAGNET_COOLDOWNS
                    .lock()
                    .map_or(true, |c| c.contains_key(&key))
                {
                    continue;
                }
                let (min, max) = magnet_bounds(placement.position.map(f64::from), job.range);
                let mut cooldown = 40;
                if job.items {
                    let entities = host.ground.query(world, min, max, false);
                    let empty = entities.is_empty();
                    let mut collected = false;
                    for entity in entities {
                        collected |= host
                            .entities
                            .with_entity(world, entity, |entity| {
                                placed_magnet_take(world, host, entity, root, (id, slot))
                                    == Some(true)
                            })
                            .unwrap_or(false);
                    }
                    changed |= collected;
                    cooldown = magnet::item_cooldown(true, empty, collected);
                }
                let can_fill = job.xp
                    && inception::ordered(&store, id, &members, inception::upgrades_enabled())
                        .iter()
                        .any(|target| store.bags.get(target).is_some_and(xp::can_fill_orb));
                if can_fill {
                    let mut blocked = false;
                    for entity in host.ground.query(world, min, max, true) {
                        blocked = host
                            .entities
                            .with_entity(world, entity, |entity| {
                                if !machine_remote_allowed(entity)
                                    || entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
                                {
                                    return false;
                                }
                                let collected = magnet_xp_take(
                                    world,
                                    host,
                                    entity,
                                    None,
                                    Some(root),
                                    (id, slot),
                                ) == Some(true);
                                changed |= collected;
                                !collected
                            })
                            .unwrap_or(false);
                        if blocked {
                            break;
                        }
                    }
                    cooldown = cooldown.min(magnet::xp_cooldown(true, blocked));
                }
                if let Ok(mut c) = PLACED_MAGNET_COOLDOWNS.lock() {
                    c.insert(key, now.saturating_add(cooldown));
                }
            }
        }
        if changed {
            refresh_magnet_view(world, host, None, Some(root), now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carried_candidates_reject_stale_carriers_cursor_and_active_menu() {
        let raw =
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 1).unwrap();
        let mut store = Store::default();
        store.bags.insert(1, Bag::new(0));
        let mut snapshot = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 0,
            cursor: Vec::new(),
        };
        snapshot.slots[38] = raw.clone();
        let candidates = |snapshot: &InventorySnapshot, active: &[u64]| {
            candidate_ids(&store, snapshot, CandidateMode::Active, active, |_| true).unwrap()
        };
        assert_eq!(candidates(&snapshot, &[]), vec![1]);
        assert!(candidates(&snapshot, &[1]).is_empty());
        assert!(
            candidate_ids(&store, &snapshot, CandidateMode::Active, &[], |_| false)
                .unwrap()
                .is_empty()
        );
        snapshot.cursor = raw.clone();
        assert!(candidates(&snapshot, &[]).is_empty());
        snapshot.cursor.clear();
        snapshot.slots[40] = raw;
        assert!(candidates(&snapshot, &[]).is_empty());
        snapshot.slots[38].clear();
        snapshot.slots[40].clear();
        assert!(candidates(&snapshot, &[]).is_empty());
        snapshot.selected = 9;
        assert!(candidate_ids(&store, &snapshot, CandidateMode::Active, &[], |_| true).is_none());
    }

    #[test]
    fn carried_candidates_require_unique_current_inception_membership() {
        let root =
            with_new_identity(&marker("sophisticatedbackpacks:gold_backpack").unwrap(), 1).unwrap();
        let child =
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2).unwrap();
        let mut store = Store::default();
        let mut bag = Bag::new(3);
        bag.upgrades[0] = marker(INCEPTION);
        bag.items[0] = Some(child.clone());
        store.bags.insert(1, bag);
        store.bags.insert(2, Bag::new(0));
        let mut snapshot = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 0,
            cursor: Vec::new(),
        };
        snapshot.slots[38] = root;
        let candidates = |store: &Store, snapshot: &InventorySnapshot| {
            candidate_ids(store, snapshot, CandidateMode::Active, &[], |_| true).unwrap()
        };
        assert_eq!(candidates(&store, &snapshot), vec![1, 2]);
        assert_eq!(
            candidate_ids(&store, &snapshot, CandidateMode::Active, &[], |id| id != 2).unwrap(),
            vec![1]
        );
        assert_eq!(
            candidate_ids(&store, &snapshot, CandidateMode::Active, &[2], |_| true).unwrap(),
            vec![1]
        );
        snapshot.cursor = child.clone();
        assert_eq!(candidates(&store, &snapshot), vec![1]);
        snapshot.cursor.clear();
        snapshot.slots[40] = child.clone();
        assert_eq!(candidates(&store, &snapshot), vec![1]);
        snapshot.slots[40].clear();
        store.bags.get_mut(&1).unwrap().items[1] = Some(child);
        assert_eq!(candidates(&store, &snapshot), vec![1]);
        store.bags.get_mut(&1).unwrap().items[1] = None;
        store.bags.get_mut(&1).unwrap().upgrades[0] = None;
        assert_eq!(candidates(&store, &snapshot), vec![1]);
    }

    #[test]
    fn orb_credit_conserves_points_across_tanks_even_with_large_remainder() {
        use moddedmc_api::abi::ExperienceOrbSnapshot;

        let mut store = Store::default();
        for (id, free_points) in [(1, 3), (2, 5)] {
            let mut bag = Bag::new(0);
            let raw = marker(tank::ID).unwrap();
            bag.upgrades[0] = Some(raw.clone());
            let cap = tank::capacity(&bag, &bag.upgrades);
            bag.upgrades[0] = tank::Tank {
                fluid: Some(xp::FLUID.into()),
                amount: cap - free_points * 20,
                ..Default::default()
            }
            .encode(&raw);
            store.bags.insert(id, bag);
        }
        let balance = |store: &Store, id: u64| {
            tank::Tank::decode(store.bags[&id].upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount
        };
        let before = store.encode().unwrap();
        let small = ExperienceOrbSnapshot {
            value: 7,
            count: 3,
            total: 21,
        };
        let (after, moved) = plan_orb_credit(store.clone(), &[1, 2], small).unwrap();
        assert_eq!(moved, 8);
        assert_eq!(balance(&after, 1) - balance(&store, 1), 60);
        assert_eq!(balance(&after, 2) - balance(&store, 2), 100);
        assert_eq!(small.total - u64::from(moved), 13);
        let large = ExperienceOrbSnapshot {
            value: 7,
            count: 10_000,
            total: 70_000,
        };
        let (after, moved) = plan_orb_credit(store.clone(), &[1, 2], large).unwrap();
        assert_eq!(moved, 8);
        assert_eq!(balance(&after, 1) - balance(&store, 1), 60);
        assert_eq!(balance(&after, 2) - balance(&store, 2), 100);
        assert_eq!(large.total - u64::from(moved), 69_992);
        assert_eq!(plan_orb_credit(store.clone(), &[2], large).unwrap().1, 5);
        assert!(plan_orb_credit(store.clone(), &[1, 99], small).is_none());
        let malformed = ExperienceOrbSnapshot { total: 22, ..small };
        assert!(plan_orb_credit(store.clone(), &[1, 2], malformed).is_none());
        assert_eq!(
            balance(&Store::decode(&before).unwrap(), 1),
            balance(&store, 1)
        );
        assert_eq!(
            balance(&Store::decode(&before).unwrap(), 2),
            balance(&store, 2)
        );
    }

    #[test]
    fn initialization_reserves_only_for_the_exact_fresh_carrier() {
        let raw = marker("sophisticatedbackpacks:backpack").unwrap();
        let mut snapshot = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 2,
            cursor: Vec::new(),
        };
        snapshot.slots[2] = raw.clone();
        snapshot.slots[40] = raw.clone();
        assert_eq!(held_slot(&snapshot, &raw), None);
        snapshot.slots[40].clear();
        assert_eq!(held_slot(&snapshot, &raw), Some(2));
        let mut store = Store::default();
        assert!(plan_initialization(&mut store, &snapshot, 40, &raw, 0).is_none());
        assert!(store.bags.is_empty());
        let (id, slots) = plan_initialization(&mut store, &snapshot, 2, &raw, 0).unwrap();
        assert_eq!(single_bag(&slots[2]), Some((id, 0)));
        assert!(store.bags.contains_key(&id));
        assert_eq!(snapshot.slots[2], raw);
        snapshot.slots = slots;
        assert!(plan_initialization(&mut store, &snapshot, 2, &raw, 0).is_none());
        assert_eq!(store.bags.len(), 1);
    }
    struct Exact;
    impl filters::Native for Exact {
        fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool> {
            let attrs = |raw: &[u8]| {
                let mut attrs = match stack_fields(raw)?.remove("components") {
                    Some(Value::Compound(attrs)) => attrs,
                    _ => HashMap::new(),
                };
                let damage = attrs.remove("minecraft:damage").unwrap_or(Value::Int(0));
                Some((attrs, damage))
            };
            let (a, ad) = attrs(a)?;
            let (b, bd) = attrs(b)?;
            Some((!components || a == b) && (!damage || ad == bd))
        }
        fn tag(&self, raw: &[u8], tag: &str) -> Option<bool> {
            Some(match tag {
                "c:gems" => item_id(raw)? == "minecraft:diamond",
                "c:materials" => matches!(
                    item_id(raw)?.as_str(),
                    "minecraft:diamond" | "minecraft:stone"
                ),
                _ => false,
            })
        }
    }
    #[test]
    fn ordinary_extraction_can_remove_legacy_container_contents() {
        let raw = marker("minecraft:red_shulker_box").unwrap();
        let mut bag = Bag::new(0);
        bag.items[0] = Some(raw.clone());
        assert!(ordinary(&raw));
        assert_eq!(extract(&mut bag, &raw, 1, &Exact), Some(1));
        assert!(bag.items[0].is_none());
        assert!(!ordinary(
            &marker("sophisticatedbackpacks:backpack").unwrap()
        ));
    }
    #[test]
    fn tool_swap_preserves_components_and_rejects_partial_return() {
        let held = marker("minecraft:iron_pickaxe").unwrap();
        let tool = marker("minecraft:diamond_pickaxe").unwrap();
        let mut fields = stack_fields(&tool).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([("minecraft:damage".into(), Value::Int(17))])),
        );
        let tool = fastnbt::to_bytes(&fields).unwrap();
        let mut bag = Bag::new(0);
        bag.items.fill(Some(marker("minecraft:stone").unwrap()));
        bag.items[0] = Some(tool.clone());
        let (swapped, selected) = tool_swap_plan(&bag, 0, &held, 1, &Exact).unwrap();
        assert!(same_stack(&Some(selected), &Some(tool.clone())));
        assert!(same_stack(&swapped.items[0], &Some(held.clone())));
        assert!(same_stack(&bag.items[0], &Some(tool.clone())));
        bag.items[0] = counted(&tool, 2);
        assert!(tool_swap_plan(&bag, 0, &held, 1, &Exact).is_none());
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(2));
        bag.items[0] = Some(tool);
        assert!(tool_swap_plan(&bag, 0, &counted(&held, 2).unwrap(), 1, &Exact).is_none());
    }

    #[test]
    fn nested_tool_swap_extracts_child_and_stashes_in_order_atomically() {
        let held = marker("minecraft:iron_pickaxe").unwrap();
        let weapon = marker("minecraft:diamond_sword").unwrap();
        let mut root = Bag::new(0);
        let mut child = Bag::new(0);
        child.items.fill(marker("minecraft:stone"));
        child.items[0] = Some(weapon.clone());
        let sources = vec![(1, root.clone()), (2, child.clone())];
        let (next, selected) =
            nested_tool_swap_plan(sources, 1, &weapon, &held, 1, &Exact).unwrap();
        assert!(same_stack(&Some(selected), &Some(weapon.clone())));
        assert!(same_stack(&next[0].1.items[0], &Some(held.clone())));
        assert!(next[1].1.items[0].is_none());
        root.items.fill(marker("minecraft:stone"));
        let held = counted(&held, 2).unwrap();
        assert!(
            nested_tool_swap_plan(vec![(1, root), (2, child)], 1, &weapon, &held, 1, &Exact)
                .is_none()
        );
    }

    #[test]
    fn magnet_pickup_uses_advanced_matching_and_independent_toggles() {
        let magnet = marker("sophisticatedbackpacks:advanced_magnet_upgrade").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let other = marker("sophisticatedbackpacks:upgrade_base").unwrap();
        let mut bag = Bag::new(2);
        let mut filter = filters::Filter::read(&magnet).unwrap();
        assert_eq!(filter.templates.len(), 16);
        assert!(filter.magnet.items && filter.magnet.xp);
        assert!(filter.set_template(15, Some(&diamond)));
        filter.allow = true;
        filter.primary = filters::Primary::Mod;
        bag.upgrades[0] = filter.write(&magnet);
        assert!(pickup_allowed(&bag, &stone, &Exact));
        assert!(!pickup_allowed(&bag, &other, &Exact));
        filter.primary = filters::Primary::Tags;
        filter.tags = vec!["c:gems".into()];
        bag.upgrades[0] = filter.write(&magnet);
        assert!(pickup_allowed(&bag, &diamond, &Exact));
        assert!(!pickup_allowed(&bag, &stone, &Exact));
        filter.allow = false;
        bag.upgrades[0] = filter.write(&magnet);
        assert!(!pickup_allowed(&bag, &diamond, &Exact));
        assert!(pickup_allowed(&bag, &stone, &Exact));
        filter.storage = true;
        filter.primary = filters::Primary::Item;
        bag.items[0] = Some(diamond.clone());
        bag.upgrades[0] = filter.write(&magnet);
        assert!(pickup_allowed(&bag, &diamond, &Exact));
        assert!(!pickup_allowed(&bag, &stone, &Exact));
        filter.magnet.items = false;
        bag.upgrades[0] = filter.write(&magnet);
        assert!(!pickup_allowed(&bag, &diamond, &Exact));
        assert!(
            filters::Filter::read(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .magnet
                .xp
        );
        filter.magnet.items = true;
        filter.magnet.xp = false;
        bag.upgrades[0] = filter.write(&magnet);
        assert!(pickup_allowed(&bag, &diamond, &Exact));
        assert!(
            !filters::Filter::read(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .magnet
                .xp
        );
        filter.enabled = false;
        bag.upgrades[0] = filter.write(&magnet);
        assert!(!pickup_allowed(&bag, &diamond, &Exact));
        bag.upgrades[1] = marker("sophisticatedbackpacks:pickup_upgrade");
        assert!(pickup_allowed(&bag, &diamond, &Exact));
    }

    #[test]
    fn placed_magnet_retains_a_job_when_both_pickup_toggles_are_off() {
        let raw = marker("sophisticatedbackpacks:magnet_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&raw).unwrap();
        filter.magnet.items = false;
        filter.magnet.xp = false;
        bag.upgrades[0] = filter.write(&raw);
        let job = magnet_job(&bag, 1, 0).unwrap();
        assert!(!job.items && !job.xp);
        assert_eq!(job.range, magnet::range(false));
        assert_eq!(magnet::item_cooldown(job.items, true, false), 40);
        filter.enabled = false;
        bag.upgrades[0] = filter.write(&raw);
        assert!(magnet_job(&bag, 1, 0).is_none());
    }

    #[test]
    fn magnet_contact_pickup_preserves_partial_remainder() {
        let mut bag = Bag::new(0);
        let diamond = marker("minecraft:diamond").unwrap();
        bag.items.fill(marker("minecraft:stone"));
        bag.items[0] = counted(&diamond, 63);
        bag.upgrades[0] = marker("sophisticatedbackpacks:advanced_magnet_upgrade");
        assert!(pickup_allowed(&bag, &diamond, &Exact));
        assert_eq!(insert_pickup(&mut bag, &diamond, 7, 64, &Exact), Some(6));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(64));
    }

    #[test]
    fn pickup_responses_retry_after_compaction_without_reusing_collected_count() {
        let ingot = marker("minecraft:iron_ingot").unwrap();
        let block = marker("minecraft:iron_block").unwrap();
        let mut bag = Bag::new(3);
        bag.items.fill(marker("minecraft:stone"));
        bag.items[0] = counted(&ingot, 63);
        bag.items[1] = Some(block.clone());
        bag.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
        bag.upgrades[1] = marker("sophisticatedbackpacks:advanced_magnet_upgrade");
        bag.upgrades[2] = marker("sophisticatedbackpacks:advanced_pickup_upgrade");
        let mut store = Store::default();
        store.bags.insert(1, bag);
        let mut offers = Vec::new();
        let remaining = pickup_responses(&mut store, 1, &ingot, 7, &Exact, |store, offered| {
            offers.push(offered);
            let bag = store.bags.get_mut(&1)?;
            let remaining = insert_pickup(bag, &ingot, offered, 64, &Exact)?;
            if offers.len() == 1 {
                // Model the native recipe step between pickup responses:
                // 63 ingots become seven blocks, freeing space for the remainder.
                assert_eq!(amount(bag.items[0].as_deref()?), Some(64));
                bag.items[0] = counted(&ingot, 1);
                bag.items[1] = counted(&block, 8);
            }
            Some(remaining)
        });
        assert_eq!(remaining, Some(0));
        assert_eq!(offers, vec![7, 6]);
        let bag = &store.bags[&1];
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(7));
        assert_eq!(amount(bag.items[1].as_deref().unwrap()), Some(8));
    }

    #[test]
    fn void_modes_only_consume_matching_items_and_respect_overflow() {
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let upgrade = marker("sophisticatedbackpacks:advanced_void_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        assert!(filter.set_template(0, Some(&stone)));
        bag.upgrades[0] = Some(filter.write(&upgrade).unwrap());
        assert_eq!(insert_pickup(&mut bag, &stone, 4, 64, &Exact), Some(0));
        assert!(bag.items.iter().all(Option::is_none));
        assert_eq!(insert_pickup(&mut bag, &diamond, 4, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(4));
        filter.void_mode = filters::VoidMode::SlotOverflow;
        bag.upgrades[0] = Some(filter.write(&upgrade).unwrap());
        bag.items[1] = counted(&stone, 63);
        assert_eq!(insert_pickup(&mut bag, &stone, 5, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[1].as_deref().unwrap()), Some(64));
        assert!(bag.items[2].is_none());
        filter.void_mode = filters::VoidMode::StorageOverflow;
        bag.upgrades[0] = Some(filter.write(&upgrade).unwrap());
        assert_eq!(insert_pickup(&mut bag, &stone, 5, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[2].as_deref().unwrap()), Some(5));
        bag.items.fill(counted(&stone, 64));
        assert_eq!(insert_pickup(&mut bag, &stone, 5, 64, &Exact), Some(0));
        assert_eq!(insert_pickup(&mut bag, &diamond, 5, 64, &Exact), Some(5));
        bag.items.fill(counted(&diamond, 64));
        assert_eq!(insert_pickup(&mut bag, &stone, 5, 64, &Exact), Some(5));
    }

    #[test]
    fn slot_overflow_rechecks_after_first_empty_slot_is_filled() {
        let raw = marker("minecraft:stone").unwrap();
        let upgrade = marker("sophisticatedbackpacks:advanced_void_upgrade").unwrap();
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_downgrade_tier_1");
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.set_template(0, Some(&raw));
        filter.void_mode = filters::VoidMode::SlotOverflow;
        bag.upgrades[1] = filter.write(&upgrade);
        assert_eq!(insert_pickup(&mut bag, &raw, 17, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(8));
        assert!(bag.items[1..].iter().all(Option::is_none));
    }

    #[test]
    fn slot_overflow_void_fills_remembered_slot_before_ordinary_slots() {
        let raw = marker("minecraft:stone").unwrap();
        let upgrade = marker("sophisticatedbackpacks:advanced_void_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.void_mode = filters::VoidMode::SlotOverflow;
        assert!(filter.set_template(0, Some(&raw)));
        bag.upgrades[0] = filter.write(&upgrade);
        bag.settings.memory.insert(4, raw.clone());
        bag.settings
            .memory
            .insert(2, marker("minecraft:diamond").unwrap());

        assert_eq!(insert_pickup(&mut bag, &raw, 65, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[4].as_deref().unwrap()), Some(64));
        assert!(
            bag.items
                .iter()
                .enumerate()
                .all(|(i, slot)| i == 4 || slot.is_none())
        );
    }

    #[test]
    fn slot_overflow_matches_variants_by_selected_attributes() {
        let raw = marker("minecraft:stone").unwrap();
        let mut fields = stack_fields(&raw).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:repair_cost".into(),
                Value::Int(1),
            )])),
        );
        let variant = fastnbt::to_bytes(&fields).unwrap();
        let upgrade = marker("sophisticatedbackpacks:advanced_void_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.void_mode = filters::VoidMode::SlotOverflow;
        filter.set_template(0, Some(&raw));
        bag.upgrades[0] = filter.write(&upgrade);
        bag.items[0] = counted(&variant, 3);
        assert_eq!(insert_pickup(&mut bag, &raw, 5, 64, &Exact), Some(0));
        assert!(bag.items[1].is_none());
        filter.components = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert_eq!(insert_pickup(&mut bag, &raw, 5, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[1].as_deref().unwrap()), Some(5));
    }

    #[test]
    fn slot_overflow_durability_is_independent_of_components() {
        let raw = marker("minecraft:iron_pickaxe").unwrap();
        let mut fields = stack_fields(&raw).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([("minecraft:damage".into(), Value::Int(4))])),
        );
        let damaged = fastnbt::to_bytes(&fields).unwrap();
        let upgrade = marker("sophisticatedbackpacks:advanced_void_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.void_mode = filters::VoidMode::SlotOverflow;
        filter.components = true;
        filter.set_template(0, Some(&raw));
        bag.upgrades[0] = filter.write(&upgrade);
        bag.items[0] = Some(damaged);
        assert_eq!(insert(&mut bag, &raw, 1, 1, &Exact), Some(0));
        assert!(bag.items[1].is_none());
        filter.durability = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert_eq!(insert(&mut bag, &raw, 1, 1, &Exact), Some(0));
        assert_eq!(amount(bag.items[1].as_deref().unwrap()), Some(1));
    }

    #[test]
    fn ordinary_container_insertion_honors_void_filter() {
        let stone = marker("minecraft:stone").unwrap();
        let upgrade = marker("sophisticatedbackpacks:void_upgrade").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = false;
        filter.set_template(0, Some(&stone));
        bag.upgrades[0] = filter.write(&upgrade);
        let diamond = marker("minecraft:diamond").unwrap();
        assert_eq!(insert(&mut bag, &diamond, 5, 64, &Exact), Some(0));
        assert!(bag.items[0].is_none());
        assert_eq!(insert(&mut bag, &stone, 5, 64, &Exact), Some(0));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(5));
    }

    #[test]
    fn restock_respects_basic_filters_capacity_and_conserves_items() {
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let upgrade = marker("sophisticatedbackpacks:restock_upgrade").unwrap();
        let mut bag = Bag::new(0);
        bag.items.fill(counted(&stone, 64));
        bag.items[0] = counted(&stone, 61);
        let source = counted(&stone, 10).unwrap();
        assert!(restock_plan(&bag, 0, &source, 64, &Exact).is_none());
        bag.upgrades[0] = marker("sophisticatedbackpacks:advanced_restock_upgrade");
        assert_eq!(restock_plan(&bag, 0, &source, 64, &Exact).unwrap().1, 3);
        bag.upgrades[0] = Some(upgrade.clone());
        let (trial, moved) = restock_plan(&bag, 0, &source, 64, &Exact).unwrap();
        assert_eq!(moved, 3);
        assert_eq!(amount(trial.items[0].as_deref().unwrap()), Some(64));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(61));
        assert!(restock_plan(&trial, 0, &source, 64, &Exact).is_none());

        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = true;
        assert!(filter.set_template(0, Some(&diamond)));
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &source, 64, &Exact).is_none());
        bag.items[1] = None;
        assert_eq!(restock_plan(&bag, 0, &diamond, 64, &Exact).unwrap().1, 1);
        filter.storage = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &diamond, 64, &Exact).is_none());
        assert_eq!(restock_plan(&bag, 0, &source, 64, &Exact).unwrap().1, 10);
        filter.enabled = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &source, 64, &Exact).is_none());
    }

    #[test]
    fn parent_restock_routes_remainder_in_order_and_respects_child_input_filter() {
        let stone = marker("minecraft:stone").unwrap();
        let source = counted(&stone, 10).unwrap();
        let io = marker("sophisticatedbackpacks:advanced_filter_upgrade").unwrap();
        let mut parent = Bag::new(2);
        parent.upgrades[0] = marker("sophisticatedbackpacks:restock_upgrade");
        parent.items.fill(counted(&stone, 64));
        parent.items[0] = counted(&stone, 60);
        let mut child = Bag::new(0);
        child.items.fill(counted(&stone, 64));
        child.items[0] = counted(&stone, 58);
        let mut filter = filters::Filter::read(&io).unwrap();
        filter.direction = filters::Direction::Input;
        assert!(filter.set_template(0, Some(&stone)));
        child.upgrades[0] = filter.write(&io);
        let (plans, moved) = restock_plan_ordered(
            &parent,
            0,
            1,
            [(2, &child), (1, &parent)],
            &source,
            64,
            &Exact,
        )
        .unwrap();
        assert_eq!(moved, 4);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].0, 1);
        filter.direction = filters::Direction::Output;
        child.upgrades[0] = filter.write(&io);
        let (plans, moved) = restock_plan_ordered(
            &parent,
            0,
            1,
            [(2, &child), (1, &parent)],
            &source,
            64,
            &Exact,
        )
        .unwrap();
        assert_eq!(moved, 10);
        assert_eq!(
            plans.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(amount(plans[0].1.items[0].as_deref().unwrap()), Some(64));
        assert_eq!(amount(plans[1].1.items[0].as_deref().unwrap()), Some(64));
        assert_eq!(amount(child.items[0].as_deref().unwrap()), Some(58));
        assert_eq!(amount(parent.items[0].as_deref().unwrap()), Some(60));
    }

    #[test]
    fn restock_schedules_compaction_only_for_slots_that_receive_items() {
        let stone = marker("minecraft:stone").unwrap();
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker("sophisticatedbackpacks:restock_upgrade");
        bag.upgrades[1] = marker("sophisticatedbackpacks:compacting_upgrade");
        bag.items[0] = counted(&stone, 63);
        bag.items[2] = counted(&stone, 64);
        let source = counted(&stone, 5).unwrap();
        let (trial, moved) = restock_plan(&bag, 0, &source, 64, &Exact).unwrap();
        assert_eq!(moved, 5);
        assert_eq!(amount(trial.items[0].as_deref().unwrap()), Some(64));
        assert_eq!(amount(trial.items[1].as_deref().unwrap()), Some(4));
        assert_eq!(
            trial.pending_compact,
            std::collections::BTreeMap::from([(0, false), (1, false)])
        );
        assert!(bag.pending_compact.is_empty());
    }

    #[test]
    fn advanced_restock_allow_block_mod_and_independent_upgrade_slots() {
        let advanced = marker("sophisticatedbackpacks:advanced_restock_upgrade").unwrap();
        let basic = marker("sophisticatedbackpacks:restock_upgrade").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let foreign = marker("example:stone").unwrap();
        let mut bag = Bag::new(0);
        bag.upgrades.resize(2, None);
        bag.upgrades[0] = Some(basic);
        let mut filter = filters::Filter::read(&advanced).unwrap();
        assert_eq!(filter.templates.len(), 16);
        filter.allow = true;
        assert!(filter.set_template(15, Some(&diamond)));
        bag.upgrades[1] = filter.write(&advanced);
        assert!(restock_plan(&bag, 1, &stone, 64, &Exact).is_none());
        assert!(restock_plan(&bag, 0, &stone, 64, &Exact).is_some());
        assert!(restock_plan(&bag, 1, &diamond, 64, &Exact).is_some());
        filter.allow = false;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(restock_plan(&bag, 1, &diamond, 64, &Exact).is_none());
        assert!(restock_plan(&bag, 1, &stone, 64, &Exact).is_some());
        filter.allow = true;
        filter.primary = filters::Primary::Mod;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(restock_plan(&bag, 1, &stone, 64, &Exact).is_some());
        assert!(restock_plan(&bag, 1, &foreign, 64, &Exact).is_none());
        filter.enabled = false;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(restock_plan(&bag, 1, &diamond, 64, &Exact).is_none());
    }

    #[test]
    fn advanced_restock_tag_any_all_and_block() {
        let upgrade = marker("sophisticatedbackpacks:advanced_restock_upgrade").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = true;
        filter.primary = filters::Primary::Tags;
        filter.tags = vec!["c:gems".into(), "c:materials".into()];
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &stone, 64, &Exact).is_some());
        filter.any_tag = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &stone, 64, &Exact).is_none());
        assert!(restock_plan(&bag, 0, &diamond, 64, &Exact).is_some());
        filter.allow = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &stone, 64, &Exact).is_some());
        assert!(restock_plan(&bag, 0, &diamond, 64, &Exact).is_none());
    }

    #[test]
    fn advanced_restock_components_and_damage_are_independent() {
        let upgrade = marker("sophisticatedbackpacks:advanced_restock_upgrade").unwrap();
        let tool = marker("minecraft:iron_pickaxe").unwrap();
        let variant = |key: &str, value: Value| {
            let mut fields = stack_fields(&tool).unwrap();
            fields.insert(
                "components".into(),
                Value::Compound(HashMap::from([(key.into(), value)])),
            );
            fastnbt::to_bytes(&fields).unwrap()
        };
        let damaged = variant("minecraft:damage", Value::Int(4));
        let named = variant("minecraft:custom_name", Value::String("Named".into()));
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = true;
        filter.set_template(0, Some(&tool));
        filter.components = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &damaged, 1, &Exact).is_some());
        assert!(restock_plan(&bag, 0, &named, 1, &Exact).is_none());
        filter.components = false;
        filter.durability = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(restock_plan(&bag, 0, &damaged, 1, &Exact).is_none());
        assert!(restock_plan(&bag, 0, &named, 1, &Exact).is_some());
    }

    #[test]
    fn advanced_restock_storage_mode_uses_contents_and_memory() {
        let upgrade = marker("sophisticatedbackpacks:advanced_restock_upgrade").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let apple = marker("minecraft:apple").unwrap();
        let mut bag = Bag::new(0);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.storage = true;
        bag.upgrades[0] = filter.write(&upgrade);
        bag.items[0] = Some(stone.clone());
        bag.settings.memory.insert(1, diamond.clone());
        assert!(restock_plan(&bag, 0, &stone, 64, &Exact).is_some());
        assert!(restock_plan(&bag, 0, &diamond, 64, &Exact).is_some());
        assert!(restock_plan(&bag, 0, &apple, 64, &Exact).is_none());
    }

    #[test]
    fn deposit_matches_destination_and_debits_only_accepted_count() {
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let upgrade = marker("sophisticatedbackpacks:deposit_upgrade").unwrap();
        let mut bag = Bag::new(0);
        bag.items[0] = counted(&stone, 130);
        bag.items[1] = counted(&stone, 5);
        bag.items[2] = counted(&diamond, 2);
        let target = vec![Some(stone.clone()), None];
        assert!(deposit_offer(&bag, 0, 0, &target, 64, &Exact).is_none());
        bag.upgrades[0] = marker("sophisticatedbackpacks:advanced_deposit_upgrade");
        assert!(deposit_offer(&bag, 0, 0, &target, 64, &Exact).is_some());
        bag.upgrades[0] = Some(upgrade.clone());
        let offered = deposit_offer(&bag, 0, 0, &target, 64, &Exact).unwrap();
        assert_eq!(amount(&offered), Some(64));
        let remainder = counted(&stone, 61).unwrap();
        let moved = deposit_accepted(&offered, &remainder, &Exact).unwrap();
        assert_eq!(moved, 3);
        let trial = deposit_debit(&bag, 0, moved).unwrap();
        assert_eq!(amount(trial.items[0].as_deref().unwrap()), Some(127));
        assert_eq!(trial.items[1], bag.items[1]);
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(130));
        assert_eq!(deposit_accepted(&offered, &offered, &Exact), Some(0));
        assert_eq!(deposit_accepted(&offered, &[], &Exact), Some(64));
        assert!(deposit_accepted(&offered, &diamond, &Exact).is_none());
        assert!(deposit_accepted(&offered, &counted(&stone, 65).unwrap(), &Exact).is_none());
        assert!(deposit_debit(&bag, 0, 131).is_none());
        assert!(deposit_debit(&bag, 1, 5).unwrap().items[1].is_none());

        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = true;
        assert!(filter.set_template(0, Some(&diamond)));
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 0, &target, 64, &Exact).is_none());
        assert!(deposit_offer(&bag, 0, 2, &target, 64, &Exact).is_some());
        filter.storage = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 0, &target, 64, &Exact).is_some());
        assert!(deposit_offer(&bag, 0, 2, &target, 64, &Exact).is_none());
        assert!(deposit_offer(&bag, 0, 0, &[], 64, &Exact).is_none());
        filter.enabled = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 0, &target, 64, &Exact).is_none());
    }

    #[test]
    fn parent_deposit_applies_its_filter_and_the_child_output_filter() {
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let upgrade = marker("sophisticatedbackpacks:deposit_upgrade").unwrap();
        let io = marker("sophisticatedbackpacks:advanced_filter_upgrade").unwrap();
        let mut parent = Bag::new(2);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.set_template(0, Some(&diamond));
        parent.upgrades[0] = filter.write(&upgrade);
        parent.upgrades[1] = marker(INCEPTION);
        let mut child = Bag::new(0);
        child.items[0] = counted(&stone, 10);
        child.items[1] = Some(diamond);
        let mut output = filters::Filter::read(&io).unwrap();
        output.direction = filters::Direction::Output;
        output.set_template(0, Some(&stone));
        child.upgrades[0] = output.write(&io);

        assert!(deposit_offer_from(&parent, 0, &child, true, 0, &[], 64, &Exact).is_none());
        assert!(deposit_offer_from(&parent, 0, &child, true, 1, &[], 64, &Exact).is_none());
        output.direction = filters::Direction::Input;
        child.upgrades[0] = output.write(&io);
        let offer = deposit_offer_from(&parent, 0, &child, true, 0, &[], 64, &Exact).unwrap();
        assert_eq!(amount(&offer), Some(10));
        let debited = deposit_debit(&child, 0, 3).unwrap();
        assert_eq!(amount(debited.items[0].as_deref().unwrap()), Some(7));
        assert_eq!(debited.items[1], child.items[1]);
        assert!(parent.items.iter().all(Option::is_none));
    }

    #[test]
    fn parent_deposit_extracts_nested_infinity_without_consuming_seed() {
        let stone = marker("minecraft:stone").unwrap();
        let upgrade = marker("sophisticatedbackpacks:deposit_upgrade").unwrap();
        let mut parent = Bag::new(2);
        parent.upgrades[0] = Some(upgrade);
        parent.upgrades[1] = marker(INCEPTION);
        for infinity in ["infinity_upgrade", "survival_infinity_upgrade"] {
            let mut child = Bag::new(0);
            child.upgrades[0] = marker(&format!("{NS}{infinity}"));
            child.items[0] = counted(&stone, 3);
            let target = vec![Some(stone.clone())];
            let offer =
                deposit_offer_from(&parent, 0, &child, true, 0, &target, 64, &Exact).unwrap();
            assert_eq!(amount(&offer), Some(64));
            let debited = deposit_debit(&child, 0, 64).unwrap();
            assert_eq!(
                stack_fields(debited.items[0].as_deref().unwrap()),
                stack_fields(child.items[0].as_deref().unwrap())
            );
            assert!(deposit_offer_from(&parent, 0, &child, true, 1, &target, 64, &Exact).is_none());
        }
    }

    #[test]
    fn advanced_deposit_modes_use_each_upgrade_and_destination_snapshot() {
        let advanced = marker("sophisticatedbackpacks:advanced_deposit_upgrade").unwrap();
        let basic = marker("sophisticatedbackpacks:deposit_upgrade").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let foreign = marker("example:ore").unwrap();
        let mut bag = Bag::new(0);
        bag.upgrades.resize(2, None);
        bag.upgrades[0] = Some(basic);
        bag.items[0] = Some(stone.clone());
        bag.items[1] = Some(diamond.clone());
        bag.items[2] = Some(foreign);
        let mut filter = filters::Filter::read(&advanced).unwrap();
        assert_eq!(filter.templates.len(), 16);
        assert!(filter.set_template(15, Some(&diamond)));
        bag.upgrades[1] = filter.write(&advanced);
        let target = vec![Some(stone.clone())];
        assert!(deposit_offer(&bag, 1, 1, &target, 64, &Exact).is_none());
        assert!(deposit_offer(&bag, 0, 1, &target, 64, &Exact).is_some());
        deposit::cycle_mode(&mut filter);
        assert!(filter.storage);
        filter.primary = filters::Primary::Mod;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(deposit_offer(&bag, 1, 1, &target, 64, &Exact).is_some());
        assert!(deposit_offer(&bag, 1, 2, &target, 64, &Exact).is_none());
        assert!(deposit_offer(&bag, 1, 1, &[], 64, &Exact).is_none());
        deposit::cycle_mode(&mut filter);
        assert!(filter.allow && !filter.storage);
        filter.primary = filters::Primary::Item;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(deposit_offer(&bag, 1, 1, &target, 64, &Exact).is_some());
        assert!(deposit_offer(&bag, 1, 0, &target, 64, &Exact).is_none());
        deposit::cycle_mode(&mut filter);
        assert!(!filter.allow && !filter.storage);
        filter.enabled = false;
        bag.upgrades[1] = filter.write(&advanced);
        assert!(deposit_offer(&bag, 1, 0, &target, 64, &Exact).is_none());
    }

    #[test]
    fn advanced_deposit_tag_and_component_matching() {
        let upgrade = marker("sophisticatedbackpacks:advanced_deposit_upgrade").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let tool = marker("minecraft:iron_pickaxe").unwrap();
        let mut fields = stack_fields(&tool).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([("minecraft:damage".into(), Value::Int(5))])),
        );
        let damaged = fastnbt::to_bytes(&fields).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String("named".into()),
            )])),
        );
        let named = fastnbt::to_bytes(&fields).unwrap();
        let mut bag = Bag::new(0);
        bag.items[0] = Some(stone);
        bag.items[1] = Some(diamond);
        bag.items[2] = Some(damaged);
        bag.items[3] = Some(named);
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        filter.allow = true;
        filter.primary = filters::Primary::Tags;
        filter.tags = vec!["c:gems".into(), "c:materials".into()];
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 0, &[], 64, &Exact).is_some());
        filter.any_tag = false;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 0, &[], 64, &Exact).is_none());
        assert!(deposit_offer(&bag, 0, 1, &[], 64, &Exact).is_some());
        filter.storage = true;
        filter.primary = filters::Primary::Item;
        filter.components = true;
        let target = vec![Some(tool)];
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 2, &target, 1, &Exact).is_some());
        assert!(deposit_offer(&bag, 0, 3, &target, 1, &Exact).is_none());
        filter.components = false;
        filter.durability = true;
        bag.upgrades[0] = filter.write(&upgrade);
        assert!(deposit_offer(&bag, 0, 2, &target, 1, &Exact).is_none());
        assert!(deposit_offer(&bag, 0, 3, &target, 1, &Exact).is_some());
    }

    #[test]
    fn partial_pickup_conserves_counts_and_honors_memory() {
        let raw = marker("minecraft:stone").unwrap();
        let mut bag = Bag::new(0);
        bag.items.fill(Some(counted(&raw, 64).unwrap()));
        bag.items[0] = Some(counted(&raw, 62).unwrap());
        bag.items[1] = None;
        bag.settings
            .memory
            .insert(1, marker("minecraft:diamond").unwrap());
        assert_eq!(insert(&mut bag, &raw, 5, 64, &Exact), Some(3));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(64));
        assert!(bag.items[1].is_none());
        assert_eq!(extract(&mut bag, &raw, 3, &Exact), Some(3));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(61));
    }
    #[test]
    fn infinity_external_extraction_retains_seed_and_rejects_playerless_insertion() {
        let raw = marker("minecraft:stone").unwrap();
        let other = marker("minecraft:diamond").unwrap();
        for upgrade in ["infinity_upgrade", "survival_infinity_upgrade"] {
            let mut bag = Bag::new(0);
            bag.upgrades[0] = marker(&format!("{NS}{upgrade}"));
            bag.items[0] = Some(counted(&raw, 3).unwrap());
            let before = bag.items.clone();
            assert_eq!(extract(&mut bag, &raw, 64, &Exact), Some(64));
            assert_eq!(
                extract(&mut bag, &raw, i32::MAX as u32, &Exact),
                Some(i32::MAX as u32)
            );
            assert_eq!(extract(&mut bag, &other, 64, &Exact), Some(0));
            assert_eq!(insert(&mut bag, &raw, 8, 64, &Exact), Some(8));
            assert_eq!(insert(&mut bag, &other, 8, 64, &Exact), Some(8));
            assert_eq!(bag.items, before);
        }
    }
    #[test]
    fn capacity_downgrade_and_components_are_respected() {
        let raw = marker("minecraft:stone").unwrap();
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_downgrade_tier_1");
        bag.items.fill(Some(counted(&raw, 8).unwrap()));
        bag.items[0] = Some(counted(&raw, 7).unwrap());
        assert_eq!(insert(&mut bag, &raw, 3, 64, &Exact), Some(2));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(8));
        assert_eq!(
            extract(&mut bag, &marker("minecraft:diamond").unwrap(), 64, &Exact),
            Some(0)
        );
    }

    #[test]
    fn placed_refill_uses_inflated_block_bounds() {
        let body = |min, max| moddedmc_api::abi::EntityBody {
            min,
            max,
            ..Default::default()
        };
        let block = [10, 20, -10];
        // A player's feet can be outside while their body overlaps the range.
        assert!(placed_refill_in_range(
            &body([6.8, 20., -10.], [7.4, 21.8, -9.4]),
            block
        ));
        assert!(placed_refill_in_range(
            &body([10., 16., -10.], [10.6, 17.8, -9.4]),
            block
        ));
        assert!(placed_refill_in_range(
            &body([10., 20., -6.2], [10.6, 21.8, -5.6]),
            block
        ));
        // Face contact alone and fully separated boxes are outside.
        assert!(!placed_refill_in_range(
            &body([6.4, 20., -10.], [7., 21.8, -9.4]),
            block
        ));
        assert!(!placed_refill_in_range(
            &body([10., 24., -10.], [10.6, 25.8, -9.4]),
            block
        ));
        assert!(!placed_refill_in_range(
            &body([10., 20., -5.9], [10.6, 21.8, -5.3]),
            block
        ));
    }

    #[test]
    fn placed_automation_and_refill_use_only_the_linked_primary_carrier() {
        let mut store = Store::default();
        let primary = store.reserve(0).unwrap();
        let secondary = store.reserve(0).unwrap();
        let owner = [7; 16];
        let token = marker(linked::LINKER);
        store.bags.get_mut(&primary).unwrap().items[0] = token.clone();
        store.link_slot(primary, owner, &token).unwrap();
        let bound = store.bags.get_mut(&primary).unwrap().items[0].take();
        store.bags.get_mut(&secondary).unwrap().items[0] = bound.clone();
        store.link_slot(secondary, owner, &bound).unwrap();
        let carrier = |id| {
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), id).unwrap()
        };
        let mut inventory = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            cursor: Vec::new(),
            selected: 0,
        };
        inventory.slots[38] = carrier(secondary);
        assert_eq!(
            candidate_ids(
                &store,
                &inventory,
                CandidateMode::ActivePrimary,
                &[],
                |_| true
            ),
            Some(vec![])
        );
        inventory.slots[38] = carrier(primary);
        assert_eq!(
            candidate_ids(
                &store,
                &inventory,
                CandidateMode::ActivePrimary,
                &[],
                |_| true
            ),
            Some(vec![primary])
        );
        inventory.slots[38].clear();
        for (id, x) in [(primary, 0), (secondary, 1)] {
            store.placed.insert(
                id,
                PlacedCarrier {
                    dimension: "minecraft:overworld".into(),
                    position: [x, 64, 0],
                    facing: HorizontalFacing::North,
                    waterlogged: false,
                    stack: carrier(id),
                },
            );
        }
        let store = Store::decode(&store.encode().unwrap()).unwrap();
        assert_eq!(placed_primary_tier(&store, primary), Some(0));
        assert_eq!(placed_primary_tier(&store, secondary), None);
        assert_eq!(
            placed_refill_candidates(&store, primary, &inventory, &[], |_| true),
            Some(vec![primary])
        );
        assert_eq!(
            placed_refill_candidates(&store, secondary, &inventory, &[], |_| true),
            None
        );
        assert_eq!(
            placed_refill_candidates(&store, primary, &inventory, &[secondary], |_| true),
            None
        );
        assert_eq!(
            placed_refill_candidates(&store, primary, &inventory, &[], |_| false),
            None
        );
        inventory.cursor = carrier(primary);
        assert_eq!(
            placed_refill_candidates(&store, primary, &inventory, &[], |_| true),
            None
        );
    }

    #[test]
    fn refill_counts_cursor_and_rejects_incompatible_target() {
        let raw = marker("minecraft:diamond").unwrap();
        let mut bag = Bag::new(0);
        bag.items[0] = Some(counted(&raw, 10).unwrap());
        let mut slots = vec![Vec::new(); 41];
        slots[0] = counted(&raw, 60).unwrap();
        let cursor = counted(&raw, 2).unwrap();
        assert_eq!(
            refill_one(&mut bag, &mut slots, &cursor, 0, &raw, 1, 64, &Exact),
            Some(2)
        );
        assert_eq!(amount(&slots[0]), Some(62));
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(8));
        slots[40] = marker("minecraft:stone").unwrap();
        assert_eq!(
            refill_one(&mut bag, &mut slots, &[], 0, &raw, 2, 64, &Exact),
            Some(0)
        );
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(8));
    }

    #[test]
    fn block_pick_combines_ordered_nested_sources_without_consuming_infinity_seed() {
        let stone = marker("minecraft:stone").unwrap();
        let mut first = Bag::new(0);
        first.items[0] = Some(counted(&stone, 12).unwrap());
        let mut second = Bag::new(0);
        second.items[0] = Some(counted(&stone, 60).unwrap());
        let mut sources = vec![(2, first.clone()), (1, second.clone())];
        assert_eq!(pick_extract(&mut sources, 1, &stone, 64, &Exact), Some(64));
        assert!(sources[0].1.items[0].is_none());
        assert_eq!(amount(sources[1].1.items[0].as_deref().unwrap()), Some(8));

        second.upgrades[0] = marker("sophisticatedbackpacks:survival_infinity_upgrade");
        second.items[0] = Some(counted(&stone, 3).unwrap());
        let mut third = Bag::new(0);
        third.items[0] = Some(counted(&stone, 20).unwrap());
        let mut sources = vec![(2, first), (3, second), (1, third)];
        assert_eq!(pick_extract(&mut sources, 1, &stone, 64, &Exact), Some(64));
        assert!(sources[0].1.items[0].is_none());
        assert_eq!(amount(sources[1].1.items[0].as_deref().unwrap()), Some(3));
        assert_eq!(amount(sources[2].1.items[0].as_deref().unwrap()), Some(20));
    }

    #[test]
    fn block_pick_relocates_by_merging_and_rejects_partial_fit() {
        let stone = marker("minecraft:stone").unwrap();
        let diamond = marker("minecraft:diamond").unwrap();
        let mut slots = vec![counted(&stone, 64).unwrap(); 41];
        slots[3] = counted(&diamond, 7).unwrap();
        slots[10] = counted(&diamond, 60).unwrap();
        slots[11] = counted(&diamond, 62).unwrap();
        let before = slots.clone();
        assert_eq!(relocate_main(&mut slots, 3, 64, &Exact), Some(false));
        assert_eq!(slots, before);
        slots[11] = counted(&diamond, 61).unwrap();
        assert_eq!(relocate_main(&mut slots, 3, 64, &Exact), Some(true));
        assert!(slots[3].is_empty());
        assert_eq!(amount(&slots[10]), Some(64));
        assert_eq!(amount(&slots[11]), Some(64));
        assert_eq!(&slots[36..], &before[36..]);
    }

    #[test]
    fn block_pick_scans_hotbar_from_current_selection() {
        let raw = marker("minecraft:stone").unwrap();
        let mut snapshot = InventorySnapshot {
            slots: vec![raw; 41],
            cursor: Vec::new(),
            selected: 6,
        };
        snapshot.slots[1].clear();
        snapshot.slots[8].clear();
        assert_eq!(pick_slot(&snapshot, |_| None), Some(8));
        snapshot.selected = 9;
        assert_eq!(pick_slot(&snapshot, |_| None), None);
    }

    #[test]
    fn block_pick_prefers_unenchanted_hotbar_slots_when_full() {
        let tool = marker("minecraft:diamond_pickaxe").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        let mut snapshot = InventorySnapshot {
            slots: vec![tool.clone(); 41],
            cursor: Vec::new(),
            selected: 6,
        };
        let levels = fastnbt::to_bytes(&HashMap::from([(
            "value",
            Value::Compound(HashMap::from([(
                "minecraft:unbreaking".into(),
                Value::Int(1),
            )])),
        )]))
        .unwrap();
        let enchantments = |stack: &[u8]| (stack == tool.as_slice()).then(|| levels.clone());
        assert_eq!(pick_slot(&snapshot, enchantments), Some(6));
        snapshot.slots[1] = stone.clone();
        snapshot.slots[8] = stone;
        assert_eq!(pick_slot(&snapshot, enchantments), Some(8));
        snapshot.slots[2].clear();
        assert_eq!(pick_slot(&snapshot, enchantments), Some(2));
    }
}
