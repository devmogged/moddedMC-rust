//! Automatic transfers are planned against a coherent physical inventory and
//! an exact archive preimage. No local mutation escapes a rejected commit.
use super::*;
use moddedmc_api::Pos;
use moddedmc_api::player_transactions::{
    ArchiveEdit, BlockEntityEdit, BlockPickTransaction, CellEdit, DroppedItemEdit,
    InventorySnapshot, StackEdit,
};

use moddedmc_api::stack_interactions::{
    ArchiveCommitObserver, ArchiveCommitted, ArchiveDecision, ArchiveInteraction, ArchivePress,
    WorldArchiveInteraction,
};

pub(super) fn amount(raw: &[u8]) -> Option<u32> {
    u32::try_from(stack_count(raw)?).ok()
}

pub(super) fn counted(raw: &[u8], count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let mut fields = stack_fields(raw)?;
    fields.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&fields).ok()
}

pub(super) fn equal_resource(a: &[u8], b: &[u8], native: &impl filters::Native) -> bool {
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

/// BackpackItem's two secondary clicks both offer the full opposite
/// stack to the upgrade-processing inventory of the actual carried wrapper.
pub(super) struct QuickStash;

impl ArchiveInteraction for QuickStash {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        Self::offer(None, press)
    }
}

impl WorldArchiveInteraction for QuickStash {
    fn secondary(world: World<'_>, press: ArchivePress<'_>) -> ArchiveDecision {
        Self::offer(Some(world), press)
    }
}

impl ArchiveCommitObserver for QuickStash {
    fn committed(event: ArchiveCommitted<'_>) {
        if !ACTIVE.has_entries() {
            return;
        }
        let (Some((id, _)), Some(store), Some(host)) = (
            single_bag(event.registered_after),
            read_shared(event.world),
            HOST.get(),
        ) else {
            return;
        };
        // The physical alias authorizes only its currently shared cargo. Do
        // not change another screen until the exact paid press has committed.
        for ctx in changed_cargo_views(&store, store.canonical(id)) {
            host.entities
                .with_entity_uuid(event.world, ctx.owner.uuid, |world, viewer| {
                    if ctx.owner.matches(viewer) {
                        queue_capability_refresh(world, ctx);
                    }
                });
        }
    }
}

impl QuickStash {
    fn offer(world: Option<World<'_>>, press: ArchivePress<'_>) -> ArchiveDecision {
        let offered = if press.registered_on_cursor {
            press.slot
        } else {
            press.cursor
        };
        let linker = item_id(offered).as_deref() == Some(linked::LINKER);
        if linker && !press.registered_on_cursor {
            return linked::inventory_secondary(&press);
        }
        match Self::stash(world, &press) {
            ArchiveDecision::Pass if linker => linked::inventory_secondary(&press),
            result => result,
        }
    }

    pub(super) fn yields_to_linker(press: &ArchivePress<'_>) -> bool {
        // The cursor Backpack tries its own stash before a Linker in the
        // clicked slot. Admission is pure and identical with or without World;
        // live compaction only runs after the insertion accepts something.
        !press.registered_on_cursor || matches!(Self::stash(None, press), ArchiveDecision::Pass)
    }

    fn stash(world: Option<World<'_>>, press: &ArchivePress<'_>) -> ArchiveDecision {
        use ArchiveDecision::{Commit, Pass, Refuse};
        let (bag_raw, cargo) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some((tier, identity)) = carrier(bag_raw) else {
            return Pass;
        };
        if cargo.is_empty() || !mob_backpacks::plain_for_stash(bag_raw) || !admissible(cargo) {
            return Pass;
        }
        let Some(native) = HOST.get().map(|host| &host.stacks) else {
            return Refuse;
        };
        let Some(offered) = amount(cargo).filter(|n| *n > 0) else {
            return Pass;
        };
        let Some(limit) = native
            .info(cargo)
            .map(|info| info.max_count)
            .filter(|n| offered <= *n)
        else {
            return Refuse;
        };
        let mut store = match press.archive {
            None => Store::default(),
            Some(raw) => match Store::decode(raw) {
                Some(store) => store,
                None => return Refuse,
            },
        };
        let (id, bound) = match identity {
            Identity::Fresh => {
                let Some(bound) = store.bind_fresh(bag_raw, tier) else {
                    return Refuse;
                };
                bound
            }
            Identity::Existing(id) => {
                if store.root_lockout(id, tier).is_some()
                    || store.bags.get(&id).is_none_or(|bag| bag.tier != tier)
                {
                    return Refuse;
                }
                // A physical secondary may be held even if the canonical
                // Backpack is placed or belongs to another player.
                (id, bag_raw.to_vec())
            }
        };
        let canonical = store.canonical(id);
        let Some(bag) = store.bags.get_mut(&canonical) else {
            return Refuse;
        };
        let before = world
            .filter(|_| processing::has_insert_compaction(bag))
            .map(|_| bag.items.clone());
        let Some(left) = insert(bag, cargo, offered, limit, native) else {
            return Refuse;
        };
        if left == offered {
            return Pass;
        }
        if let (Some(world), Some(before)) = (world, before) {
            processing::schedule_insert_compaction(bag, &before);
            processing::automatic_compaction(world, bag);
        }
        if matches!(identity, Identity::Existing(_)) {
            // A configured Void Upgrade can pay the cursor even when storage
            // stays identical. Publish the accepted transfer with the bag.
            let Some(revision) = store.transfer_revision.checked_add(1) else {
                return Refuse;
            };
            store.transfer_revision = revision;
        }
        let (Some(rest), Some(archive)) = (counted(cargo, left), store.encode()) else {
            return Refuse;
        };
        let (cursor, slot) = if press.registered_on_cursor {
            (bound, rest)
        } else {
            (rest, bound)
        };
        Commit {
            cursor,
            slot,
            archive,
        }
    }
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
    remaining: u32,
    limit: u32,
    native: &impl filters::Native,
    allow_void: bool,
) -> Option<u32> {
    insert_with_responses(bag, raw, remaining, limit, native, allow_void, None)
}

fn insert_with_responses(
    bag: &mut Bag,
    raw: &[u8],
    remaining: u32,
    limit: u32,
    native: &impl filters::Native,
    allow_void: bool,
    mut ordered: Option<(World<'_>, &mut usize)>,
) -> Option<u32> {
    use filters::VoidMode;
    if limit == 0 || !admissible(raw) || bag.infinity() != 0 {
        return Some(remaining);
    }
    if allow_void && processing::void_matches(bag, raw, VoidMode::Always, false, native) {
        return Some(0);
    }
    // Prior unrelated (including GUI) work retains its existing scheduler.
    // Never evaluate destructive slot overflow against an unfinished response.
    if ordered
        .as_ref()
        .is_some_and(|(_, budget)| **budget == 0 || !bag.pending_compact.is_empty())
    {
        return Some(remaining);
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
    let overflow =
        |bag: &Bag, mode| allow_void && processing::void_matches(bag, raw, mode, false, native);
    let slot_void = overflow(bag, VoidMode::SlotOverflow);
    let storage_void = overflow(bag, VoidMode::StorageOverflow);
    // InventoryHandler handles exact full-stack overflow before inserting.
    if slot_void && has_full(bag) {
        return Some(0);
    }
    let (remaining, finished) =
        insert_phases(bag, raw, remaining, limit, native, allow_void, &mut ordered)?;
    if finished {
        return Some(remaining);
    }
    let (slot_void, storage_void) = if ordered.is_some() {
        (
            overflow(bag, VoidMode::SlotOverflow),
            overflow(bag, VoidMode::StorageOverflow),
        )
    } else {
        (slot_void, storage_void)
    };
    Some(if (slot_void || storage_void) && has_full(bag) {
        0
    } else {
        remaining
    })
}

// Snapshot the initial partial slots and each subsequent empty-slot phase.
// Existing callers keep their old per-phase blocker snapshot; only the
// reentrant contact offer must recheck live membership after each response.
fn phase_skips(
    bag: &Bag,
    raw: &[u8],
    limit: u32,
    native: &impl filters::Native,
    empty: bool,
    remembered: bool,
    ordered: bool,
) -> Vec<bool> {
    (0..bag.items.len())
        .map(|index| {
            if mob_catcher::blocked(bag, index) {
                return true;
            }
            if !ordered {
                return false;
            }
            let stored = bag.items[index].as_deref();
            if empty {
                stored.is_some() || bag.settings.memory.contains_key(&index) != remembered
            } else {
                !stored.is_some_and(|stack| {
                    equal_resource(stack, raw, native)
                        && amount(stack).is_none_or(|count| count < limit)
                })
            }
        })
        .collect()
}

// The second return value means the offer is finished, including a
// conservative partial return when bounded reentrant processing is pending.
fn insert_phases(
    bag: &mut Bag,
    raw: &[u8],
    mut remaining: u32,
    limit: u32,
    native: &impl filters::Native,
    allow_void: bool,
    ordered: &mut Option<(World<'_>, &mut usize)>,
) -> Option<(u32, bool)> {
    // Existing stacks first, then remembered empty slots, then ordinary slots.
    for (empty, remembered) in [(false, false), (true, true), (true, false)] {
        let blocked = phase_skips(
            bag,
            raw,
            limit,
            native,
            empty,
            remembered,
            ordered.is_some(),
        );
        for (index, blocked) in blocked.into_iter().enumerate() {
            if remaining == 0 {
                return Some((0, true));
            }
            if blocked
                || (ordered.is_some() && mob_catcher::blocked(bag, index))
                || bag.items[index].is_none() != empty
                || (empty && bag.settings.memory.contains_key(&index) != remembered)
                || !bag.settings.accepts(index, raw, native)
            {
                continue;
            }
            // A prior response may replace or fill a formerly partial slot.
            // Recheck live tracker membership before any per-slot Void response.
            if ordered.is_some()
                && !empty
                && !bag.items[index].as_deref().is_some_and(|stack| {
                    equal_resource(stack, raw, native)
                        && amount(stack).is_some_and(|count| count < limit)
                })
            {
                continue;
            }
            if ordered.is_some()
                && processing::void_matches(bag, raw, filters::VoidMode::Always, false, native)
            {
                return Some((0, true));
            }
            // Recheck before each empty slot: the previous response may have
            // consumed the formerly matching partial stack.
            if empty && allow_void && processing::slot_overflow_matches(bag, raw, native) {
                return Some((0, true));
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
                if let Some((world, budget)) = ordered.as_mut() {
                    let complete = processing::ordered_pickup_insert(*world, bag, index, budget);
                    if remaining != 0 && (!complete || **budget == 0) {
                        // Do not destroy an unaccepted remainder on contents
                        // that still await the bounded compactor response.
                        return Some((remaining, true));
                    }
                }
            }
        }
    }
    Some((remaining, false))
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
    let worn = worn::carried(world, player);
    candidate_ids(store, snapshot, &worn, mode, &roots, |id| {
        no_foreign_carrier(world, Some(player), id)
    })
}

fn candidate_ids(
    store: &Store,
    snapshot: &InventorySnapshot,
    worn: &[worn::Worn],
    mode: CandidateMode,
    active_roots: &[u64],
    foreign_clear: impl Fn(u64) -> bool,
) -> Option<Vec<u64>> {
    if snapshot.slots.len() != 41 || snapshot.selected > 8 {
        return None;
    }
    let mut result = Vec::new();
    let physical = [38, 40]
        .into_iter()
        .chain(0..36)
        .filter(|&index| match mode {
            CandidateMode::CarriedPrimary => true,
            CandidateMode::Magnet => nerfs::inventory_tick_slot(index as u32, snapshot.selected),
            CandidateMode::Active | CandidateMode::ActivePrimary => nerfs::active_slot(index),
        })
        .map(|index| &snapshot.slots[index]);
    let accessories = || worn.iter().map(|bag| &bag.raw);
    for raw in accessories().chain(physical) {
        let Some((id, tier)) = single_bag(raw) else {
            continue;
        };
        let canonical = store.canonical(id);
        if (!matches!(mode, CandidateMode::Active) && canonical != id)
            || store.root_lockout(id, tier).is_some()
            || !unique_carrier(snapshot.slots.iter().chain(accessories()), id, tier)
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
        let available = |child| {
            !active_roots.contains(&child)
                && !accessories().any(|raw| stack_bag(raw).is_some_and(|(other, _)| other == child))
                && foreign_clear(child)
        };
        let children = if matches!(mode, CandidateMode::Magnet) {
            inception::held_passive_members(store, id, snapshot, available)
        } else {
            inception::held_members(store, id, snapshot)
                .into_iter()
                .filter(|&child| child == id || available(child))
                .collect()
        };
        for bank in children.into_iter().skip(1) {
            if !active_roots.contains(&bank) && !result.contains(&bank) {
                result.push(bank);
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

fn pickup_response_filter(bag: &Bag, slot: usize) -> Option<filters::Filter> {
    let upgrade = bag.upgrades.get(slot)?.as_deref()?;
    let (kind, _, _) = filters::kind(upgrade)?;
    if !matches!(kind, filters::Kind::Pickup | filters::Kind::Magnet) {
        return None;
    }
    let filter = filters::Filter::read(upgrade)?;
    (filter.enabled && (kind != filters::Kind::Magnet || filter.magnet.items)).then_some(filter)
}

fn pickup_response_allowed(
    bag: &Bag,
    slot: usize,
    raw: &[u8],
    native: &impl filters::Native,
) -> bool {
    pickup_response_filter(bag, slot)
        .is_some_and(|filter| filter.matches(raw, &bag.items, &bag.settings, native) == Some(true))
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

fn insert_pickup_response(
    world: World<'_>,
    store: &mut Store,
    (id, ids): (u64, &[u64]),
    (raw, limit): (&[u8], u32),
    mut remaining: u32,
    native: &impl filters::Native,
    (contact, budget): (bool, &mut usize),
) -> Option<u32> {
    for target in inception::ordered(store, id, ids, inception::inventories_enabled()) {
        // The ordinary carried contact path can run the released per-slot
        // reentrant responses within its same archive trial. Keep placed,
        // remote, linked and nested routes unchanged.
        let ordered = contact
            && target == id
            && store
                .bags
                .get(&target)
                .is_some_and(processing::ordered_pickup_enabled)
            && store.group_view(target, 0).is_none()
            && !store.nested(target);
        let bag = store.bags.get_mut(&target)?;
        if !filters::processing_allowed(bag, target != id, raw, true, native) {
            continue;
        }
        if ordered {
            remaining = insert_with_responses(
                bag,
                raw,
                remaining,
                limit,
                native,
                true,
                Some((world, &mut *budget)),
            )?;
        } else {
            let previous = remaining;
            let before_items = bag.items.clone();
            remaining = insert_pickup(bag, raw, remaining, limit, native)?;
            if remaining < previous {
                processing::schedule_insert_compaction(bag, &before_items);
                processing::automatic_compaction(world, bag);
            }
        }
        if remaining == 0 {
            break;
        }
    }
    Some(remaining)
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
    let mut inline_budget = processing::COMPACTION_STEPS;
    for &id in &ids {
        if !inception::upgrades_enabled() && store.nested(id) {
            continue;
        }
        let mut insert_response = |store: &mut Store, remaining| {
            insert_pickup_response(
                world,
                store,
                (id, &ids),
                (raw, info.max_count),
                remaining,
                &host.stacks,
                (remote.is_none(), &mut inline_budget),
            )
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
    let flags = super::store_flags(world);
    if (!flags.has_bags && !flags.has_placed) || !flags.has_refill {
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
    let store = read_shared(world)?;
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
    let Some(store) = read_shared(world) else {
        return;
    };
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
    let members = inception::placed_passive_members(store, root, tier, |child| {
        no_foreign_carrier(world, None, child)
    });
    let views = ACTIVE.lock().ok()?;
    if views.iter().any(|(&id, view)| {
        let ctx = view.context;
        members.contains(&store.canonical(id))
            && (id != root || ctx.placed.is_none() || !store.valid_context(ctx))
    }) {
        return None;
    }
    drop(views);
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

#[derive(Clone, Copy)]
enum PlacedPickup {
    Magnet { bag: u64, slot: usize },
    Contact,
}

fn contact_bounds(position: [i32; 3]) -> ([f64; 3], [f64; 3]) {
    let min = position.map(f64::from);
    let max = [min[0] + 1.0, min[1] + 1.000_1, min[2] + 1.0];
    (min, max)
}

fn placed_pickup_take(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    root: u64,
    route: PlacedPickup,
) -> Option<bool> {
    if entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
        return Some(false);
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let (members, position, cell) = placed_magnet_members(world, &store, root)?;
    let (min, max) = match route {
        PlacedPickup::Magnet { bag, slot } => {
            if !inception::upgrade_bags(&members).any(|member| member == bag)
                || host.ground.pickup_delay(entity)? == i32::from(i16::MAX)
                || !machine_remote_allowed(entity)
            {
                return Some(false);
            }
            let range = magnet_range(store.bags.get(&bag)?, slot)?;
            magnet_bounds(store.placed.get(&root)?.position.map(f64::from), range)
        }
        PlacedPickup::Contact => contact_bounds([position.x, position.y, position.z]),
    };
    let body = entity.body()?;
    if !(0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i]) {
        return Some(false);
    }
    let raw = host.stacks.entity_stack(entity)?;
    if !admissible(&raw) {
        return Some(false);
    }
    let count = amount(&raw)?;
    let limit = host.stacks.info(&raw)?.max_count;
    let mut changed = false;
    let mut insert_response = |store: &mut Store, id, mut remaining| {
        for target in inception::ordered(store, id, &members, inception::inventories_enabled()) {
            let bag = store.bags.get_mut(&target)?;
            if !filters::processing_allowed(bag, target != id, &raw, true, &host.stacks) {
                continue;
            }
            let before_items = bag.items.clone();
            remaining = insert_pickup(bag, &raw, remaining, limit, &host.stacks)?;
            if bag.items != before_items {
                changed = true;
                processing::schedule_insert_compaction(bag, &before_items);
                processing::automatic_compaction(world, bag);
            }
            if remaining == 0 {
                break;
            }
        }
        Some(remaining)
    };
    let remaining = match route {
        PlacedPickup::Magnet { bag, slot } => {
            if !pickup_response_allowed(store.bags.get(&bag)?, slot, &raw, &host.stacks) {
                return Some(false);
            }
            insert_response(&mut store, bag, count)?
        }
        PlacedPickup::Contact => {
            let mut remaining = count;
            for id in inception::upgrade_bags(&members) {
                remaining = pickup_responses(
                    &mut store,
                    id,
                    &raw,
                    remaining,
                    &host.stacks,
                    |store, remaining| insert_response(store, id, remaining),
                )?;
                if remaining == 0 {
                    break;
                }
            }
            remaining
        }
    };
    let moved = count.checked_sub(remaining)?;
    if moved == 0 {
        return Some(false);
    }
    let member = moddedmc_api::multi_entity_cas::Participant {
        position,
        expected: &cell,
        replacement: &cell.nbt,
    };
    if !changed {
        let witness = match route {
            PlacedPickup::Magnet { .. } => moddedmc_api::stacks::require_ground_archive_debit(),
            PlacedPickup::Contact => moddedmc_api::stacks::require_ground_contact_archive_debit(),
        }
        .ok()?;
        return Some(witness.compare(
            world,
            entity,
            &member,
            &raw,
            moved,
            moddedmc_api::containers::ArchiveWitness {
                key,
                expected: &before,
            },
        ));
    }
    let after = store.encode()?;
    Some(match route {
        PlacedPickup::Magnet { .. } => host.ground_placed.compare_item(
            world,
            entity,
            BlockEntityEdit {
                position,
                expected: &cell,
                replacement: &cell.nbt,
            },
            key,
            &raw,
            moved,
            &before,
            &after,
        ),
        PlacedPickup::Contact => moddedmc_api::stacks::require_ground_item_contact()
            .ok()?
            .compare(world, entity, &[member], key, &raw, moved, &before, &after),
    })
}

type MagnetCooldownKey = (usize, u64, u64, usize);
static PLACED_MAGNET_COOLDOWNS: LazyLock<Mutex<HashMap<MagnetCooldownKey, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn tick_placed_pickups(world: World<'_>, host: &Host, now: u64) {
    let Some(store) = read_shared(world) else {
        return;
    };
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
        // The released BackpackBlock resolves a primary and runs the normal
        // pickup responders on physical contact, not the finite Magnet scan.
        if inception::upgrade_bags(&members).any(|id| {
            store.bags.get(&id).is_some_and(|bag| {
                (0..bag.upgrades.len()).any(|slot| pickup_response_filter(bag, slot).is_some())
            })
        }) {
            let (min, max) = contact_bounds(placement.position);
            for item in host.ground.query(world, min, max, false) {
                changed |= host
                    .entities
                    .with_entity(world, item, |entity| {
                        placed_pickup_take(world, host, entity, root, PlacedPickup::Contact)
                            == Some(true)
                    })
                    .unwrap_or(false);
            }
        }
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
                                placed_pickup_take(
                                    world,
                                    host,
                                    entity,
                                    root,
                                    PlacedPickup::Magnet { bag: id, slot },
                                ) == Some(true)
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
