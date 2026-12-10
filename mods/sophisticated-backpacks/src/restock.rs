//! Restock and deposit (both tiers) on sneak-use of a container.
use super::*;
use moddedmc_api::{Pos, containers, interaction::UseOnBlock};

#[derive(Clone, Copy)]
struct Request {
    owner: Owner,
    id: u64,
    tier: u8,
    position: Pos,
    face: u8,
    by_key: bool,
}

static REQUESTS: LazyLock<Mutex<HashMap<(usize, i32), Request>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn restock_filter(bag: &Bag, slot: usize) -> Option<filters::Filter> {
    if bag.infinity() != 0 {
        return None;
    }
    let raw = bag.upgrades.get(slot)?.as_deref()?;
    if filters::kind(raw)?.0 != filters::Kind::Restock {
        return None;
    }
    filters::Filter::read(raw).filter(|filter| filter.enabled)
}

pub(super) fn use_on_block(event: &mut UseOnBlock<'_>) -> UseResult {
    if !event.sneaking || tier(event.item).is_none() {
        return UseResult::Pass;
    }
    let Some((id, tier)) = event.stack.read().as_deref().and_then(single_bag) else {
        return UseResult::Pass;
    };
    let Some(owner) = event.player.and_then(Owner::capture) else {
        return UseResult::Pass;
    };
    let Ok(containers) = containers::require() else {
        return UseResult::Pass;
    };
    if containers
        .at(event.world, event.position, event.face)
        .is_none()
    {
        return UseResult::Pass;
    }
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return UseResult::Fail;
    };
    let Some(store) = read(event.world) else {
        return UseResult::Pass;
    };
    if store.root_lockout(id, tier).is_some() || !has_interaction_upgrade(&store, id) {
        return UseResult::Pass;
    }
    // The use callback borrows the held stack. Validate the coherent player
    // inventory and transfer on the next serial world tick instead.
    let Ok(mut pending) = REQUESTS.lock() else {
        return UseResult::Fail;
    };
    pending.insert(
        (event.world.id(), owner.entity),
        Request {
            owner,
            id,
            tier,
            position: event.position,
            face: event.face,
            by_key: false,
        },
    );
    UseResult::Success
}

fn key_carrier(at: impl FnMut(u32) -> Stack) -> Option<(u64, u8)> {
    let mut at = at;
    first_openable_bag(|slot| {
        let stack = at(slot)?;
        carrier(&stack)?;
        Some(single_bag(&stack))
    })
    .flatten()
}

pub(super) fn key_interact(world: World<'_>, player: Entity<'_>) -> bool {
    let Some(request) = (|| {
        let owner = Owner::capture(player)?;
        let view = player.view()?;
        let mut from = view.position;
        from[1] += player.eye_height()?;
        let yaw = f64::from(view.yaw).to_radians();
        let pitch = f64::from(view.pitch).to_radians();
        let range = player
            .attribute_value("minecraft:block_interaction_range")?
            .clamp(0.0, 64.0);
        let to = [
            from[0] - yaw.sin() * pitch.cos() * range,
            from[1] - pitch.sin() * range,
            from[2] + yaw.cos() * pitch.cos() * range,
        ];
        let hit = world.outline(from, to).filter(|hit| hit.hit)?;
        if world
            .raycast(from, hit.location.0, Some(player.id()))?
            .1
            .is_some()
        {
            return None;
        }
        let api = containers::require().ok()?;
        let _ = api.at(world, hit.block, hit.face)?;
        api.player_may_access(world, player, hit.block)
            .then_some(())?;
        let (id, tier) = key_carrier(|slot| player.player_inventory_stack(slot))?;
        let store = read(world)?;
        if store.root_lockout(id, tier).is_some() || !has_interaction_upgrade(&store, id) {
            return None;
        }
        Some(Request {
            owner,
            id,
            tier,
            position: hit.block,
            face: hit.face,
            by_key: true,
        })
    })() else {
        return false;
    };
    let Ok(mut pending) = REQUESTS.lock() else {
        return false;
    };
    pending.insert((world.id(), request.owner.entity), request);
    true
}

fn has_interaction_upgrade(store: &Store, root: u64) -> bool {
    let canonical = store.canonical(root);
    let members = if canonical == root {
        inception::members(store, root)
    } else {
        vec![canonical]
    };
    !interaction_slots(store, &members).is_empty()
}

fn interaction_slots(store: &Store, members: &[u64]) -> Vec<(u64, usize)> {
    let mut slots = Vec::new();
    for id in inception::upgrade_bags(members) {
        if let Some(bag) = store.bags.get(&id) {
            for slot in 0..bag.upgrades.len() {
                if deposit::filter(bag, slot).is_some() || restock_filter(bag, slot).is_some() {
                    slots.push((id, slot));
                }
            }
        }
    }
    slots
}

fn load(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    enabled: impl FnOnce(&Bag) -> bool,
) -> Option<(player_transactions::InventorySnapshot, Vec<u8>, Store, u64)> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let snapshot = host.transfers.snapshot(entity)?;
    let id = request.id;
    let tier = request.tier;
    let matches_source = if request.by_key {
        key_carrier(|slot| snapshot.slots.get(slot as usize).cloned()) == Some((id, tier))
    } else {
        [usize::from(snapshot.selected), 40]
            .into_iter()
            .any(|index| single_bag(&snapshot.slots[index]) == Some((id, tier)))
    };
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        || !matches_source
    {
        return None;
    }
    let before = host.transfers.read(world, key)??;
    let store = Store::decode(&before)?;
    let canonical = store.canonical(id);
    if store.root_lockout(id, tier).is_some()
        || ACTIVE
            .lock()
            .ok()?
            .keys()
            .any(|root| store.canonical(*root) == canonical)
    {
        return None;
    }
    store.bags.get(&canonical).filter(|bag| enabled(bag))?;
    Some((snapshot, before, store, canonical))
}

fn transfer_slot(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    source: &containers::Container<'_>,
    slot: u32,
    upgrade_id: u64,
    upgrade_slot: usize,
) -> Option<bool> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let (snapshot, before, mut store, canonical) = load(world, entity, request, |_| true)?;
    let bag = store.bags.get(&upgrade_id)?;
    restock_filter(bag, upgrade_slot)?;
    let targets = interaction_inventories(&store, canonical, request, &snapshot, upgrade_id)?
        .into_iter()
        .map(|id| Some((id, store.bags.get(&id)?)))
        .collect::<Option<Vec<_>>>()?;
    let journal = containers::require_ticking_archive_slot_transfer()
        .or_else(|_| containers::require_archive_slot_transfer())
        .ok()
        .filter(|journal| journal.checkpointable(source, slot));
    let provider = if journal.is_none() {
        let Some(cell) = world.entity_snapshot(request.position) else {
            return Some(false);
        };
        let Some(api) = containers::require_item_plans().ok() else {
            return Some(false);
        };
        let Some(plan) = api.extract(source, &cell, slot, u8::MAX) else {
            return Some(false);
        };
        Some((cell, api, plan))
    } else {
        None
    };
    let raw = if let Some((_, _, plan)) = &provider {
        plan.stack.clone()
    } else {
        let Some(raw) = source.extract(slot, u32::MAX, true) else {
            return Some(false);
        };
        raw
    };
    let Some((plans, amount)) = host.stacks.info(&raw).and_then(|info| {
        transfers::restock_plan_ordered(
            bag,
            upgrade_slot,
            upgrade_id,
            targets.iter().copied(),
            &raw,
            info.max_count,
            &host.stacks,
        )
    }) else {
        return Some(false);
    };
    if let Some(journal) = journal {
        let expected = source.stack(slot)?;
        if !same_stack(&Some(expected.clone()), &Some(raw.clone())) {
            return Some(false);
        }
        for (id, next) in plans {
            store.bags.insert(id, next);
        }
        return Some(journal.extract(
            source,
            slot,
            &expected,
            u8::try_from(amount).ok()?,
            moddedmc_api::block_output::ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &store.encode()?,
            },
        ));
    }
    let (cell, api, mut plan) = provider?;
    let expected = processing::with_amount(&raw, amount)?;
    if !same_stack(&Some(expected.clone()), &Some(plan.stack.clone())) {
        plan = api.extract(source, &cell, slot, u8::try_from(amount).ok()?)?;
        if !same_stack(&Some(expected), &Some(plan.stack)) {
            return Some(false);
        }
    }
    for (id, mut trial) in plans {
        processing::automatic_compaction(world, &mut trial);
        store.bags.insert(id, trial);
    }
    transfers::commit_using(
        world,
        entity,
        host,
        key,
        Some(&before),
        &store,
        &snapshot,
        &snapshot.slots,
        None,
        None,
        Some(transfers::TransferGuard::Placed(
            player_transactions::CellEdit {
                position: request.position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(&plan.entity),
            },
        )),
    )
}

fn interaction_inventory_ids(
    store: &Store,
    canonical: u64,
    members: &[u64],
    upgrade_id: u64,
) -> Option<Vec<u64>> {
    if upgrade_id == canonical {
        Some(inception::ordered(
            store,
            canonical,
            members,
            inception::inventories_enabled(),
        ))
    } else if inception::upgrade_bags(members).any(|id| id == upgrade_id) {
        // A child wrapper processes its own raw inventory, not its parent's
        // aggregate inventory or the other children.
        Some(vec![upgrade_id])
    } else {
        None
    }
}

fn interaction_inventories(
    store: &Store,
    canonical: u64,
    request: Request,
    snapshot: &player_transactions::InventorySnapshot,
    upgrade_id: u64,
) -> Option<Vec<u64>> {
    let members = if canonical == request.id {
        inception::held_members(store, canonical, snapshot)
    } else {
        vec![canonical]
    };
    let sources = interaction_inventory_ids(store, canonical, &members, upgrade_id)?;
    let active = ACTIVE.lock().ok()?;
    if active.contains_key(&upgrade_id) {
        return None;
    }
    Some(
        sources
            .into_iter()
            .filter(|id| !active.contains_key(id))
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
fn deposit_slot(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    destination: &containers::Container<'_>,
    target: &[Stack],
    upgrade_id: u64,
    storage_id: u64,
    slot: usize,
    upgrade_slot: usize,
) -> Option<u32> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let (snapshot, before, mut store, canonical) = load(world, entity, request, |_| true)?;
    deposit::filter(store.bags.get(&upgrade_id)?, upgrade_slot)?;
    if !interaction_inventories(&store, canonical, request, &snapshot, upgrade_id)?
        .contains(&storage_id)
    {
        return None;
    }
    let upgrade_bag = store.bags.get(&upgrade_id)?;
    let bag = store.bags.get(&storage_id)?;
    let Some(limit) = bag
        .items
        .get(slot)
        .and_then(|raw| raw.as_deref())
        .and_then(filters::ghost)
        .and_then(|raw| host.stacks.info(&raw))
        .map(|info| info.max_count)
    else {
        return Some(0);
    };
    let offer = if storage_id == upgrade_id {
        transfers::deposit_offer(bag, upgrade_slot, slot, target, limit, &host.stacks)
    } else {
        transfers::deposit_offer_from(
            upgrade_bag,
            upgrade_slot,
            bag,
            true,
            slot,
            target,
            limit,
            &host.stacks,
        )
    };
    let Some(offer) = offer else {
        return Some(0);
    };
    if let Ok(journal) = containers::require_ticking_archive_slot_transfer()
        .or_else(|_| containers::require_archive_slot_transfer())
        && journal.checkpointable(destination, 0)
    {
        return deposit_native(
            journal,
            destination,
            storage_id,
            slot,
            &offer,
            key,
            before,
            store,
            &host.stacks,
        );
    }
    let Some(cell) = world.entity_snapshot(request.position) else {
        return Some(0);
    };
    let Some(api) = containers::require_item_plans().ok() else {
        return Some(0);
    };
    let Some((planned, replacement)) =
        plan_provider_deposit(&offer, |stack| api.insert(destination, &cell, stack))
    else {
        return Some(0);
    };
    let debit = transfers::deposit_debit(bag, slot, planned)?;
    store.bags.insert(storage_id, debit);
    if transfers::commit_using(
        world,
        entity,
        host,
        key,
        Some(&before),
        &store,
        &snapshot,
        &snapshot.slots,
        None,
        None,
        Some(transfers::TransferGuard::Placed(
            player_transactions::CellEdit {
                position: request.position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(&replacement),
            },
        )),
    ) != Some(true)
    {
        return None;
    }
    Some(planned)
}

/// The pure host planner evaluates a prefix of one-item insertions against
/// the same cell preimage. A rejected prefix cannot become accepted by
/// appending more items. Prefer the full offer, then search for the largest
/// accepted prefix without invoking legacy live simulation or mutation.
fn plan_provider_deposit(
    offer: &[u8],
    mut plan: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Option<(u32, Vec<u8>)> {
    let count = u32::try_from(stack_count(offer)?).ok()?;
    if let Some(replacement) = plan(offer) {
        return Some((count, replacement));
    }
    let mut low = 0;
    let mut high = count.checked_sub(1)?;
    let mut best = None;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let stack = processing::with_amount(offer, mid)?;
        if let Some(replacement) = plan(&stack) {
            low = mid;
            best = Some((mid, replacement));
        } else {
            high = mid - 1;
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn deposit_native(
    journal: containers::ArchiveSlotTransfer,
    destination: &containers::Container<'_>,
    storage_id: u64,
    source_slot: usize,
    offer: &[u8],
    key: saved_data::Key,
    mut before: Vec<u8>,
    mut store: Store,
    stacks: &moddedmc_api::stacks::ItemStacks,
) -> Option<u32> {
    let count = u32::try_from(stack_count(offer)?).ok()?;
    let mut remaining = count;
    let slots = destination.slots()?;
    for empty in [false, true] {
        for slot in 0..slots {
            let expected = destination.stack(slot).unwrap_or_default();
            if expected.is_empty() != empty {
                continue;
            }
            let offered = processing::with_amount(offer, remaining)?;
            let Some(remainder) = destination.insert(slot, &offered, true) else {
                continue;
            };
            let moved = transfers::deposit_accepted(&offered, &remainder, stacks)?;
            if moved == 0 {
                continue;
            }
            let next = transfers::deposit_debit(store.bags.get(&storage_id)?, source_slot, moved)?;
            store.bags.insert(storage_id, next);
            let after = store.encode()?;
            let offered = processing::with_amount(offer, moved)?;
            if !journal.insert(
                destination,
                slot,
                &expected,
                &offered,
                moddedmc_api::block_output::ArchiveEdit {
                    key,
                    expected: Some(&before),
                    replacement: &after,
                },
            ) {
                return Some(count - remaining);
            }
            remaining -= moved;
            if remaining == 0 {
                return Some(count);
            }
            before = after;
        }
    }
    Some(count - remaining)
}

fn deposit(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    destination: &containers::Container<'_>,
    upgrade_id: u64,
    upgrade_slot: usize,
) -> Option<()> {
    let (snapshot, _, store, canonical) = load(world, entity, request, |_| true)?;
    deposit::filter(store.bags.get(&upgrade_id)?, upgrade_slot)?;
    let sources = interaction_inventories(&store, canonical, request, &snapshot, upgrade_id)?;
    let target: Vec<_> = (0..destination.slots()?)
        .map(|slot| destination.stack(slot))
        .collect();
    let mut stacks = 0;
    for storage_id in sources {
        let slots = store.bags.get(&storage_id)?.items.len();
        let infinite = store.bags.get(&storage_id)?.infinity() != 0;
        for slot in 0..slots {
            let mut changed = false;
            // Native containers accept at most a vanilla-sized stack per offer.
            // Continue until the saved slot empties or the destination refuses it.
            loop {
                match deposit_slot(
                    world,
                    entity,
                    request,
                    destination,
                    &target,
                    upgrade_id,
                    storage_id,
                    slot,
                    upgrade_slot,
                ) {
                    Some(0) => break,
                    Some(_) => changed = true,
                    None => return None,
                }
                if infinite {
                    break;
                }
            }
            stacks += usize::from(changed);
        }
    }
    let player = entity.as_player()?;
    if stacks == 0 {
        player.action_bar("Nothing to deposit.");
    } else {
        player.action_bar(&format!("Stacks deposited: {stacks}"));
    }
    Some(())
}

fn run(world: World<'_>, entity: Entity<'_>, request: Request) -> Option<()> {
    let api = containers::require().ok()?;
    if !api.player_may_access(world, entity, request.position)
        || !has_unique_loaded_carrier(world, entity, request.id, request.tier)
    {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let source = api.at(world, request.position, request.face)?;
    // The accessor enumerates parent upgrades before child upgrades, in slot order.
    let (snapshot, _, store, canonical) = load(world, entity, request, |_| true)?;
    let mut members = if canonical == request.id {
        inception::held_members(&store, canonical, &snapshot)
    } else {
        vec![canonical]
    };
    {
        let active = ACTIVE.lock().ok()?;
        members.retain(|id| !active.contains_key(id));
    }
    for (upgrade_id, upgrade_slot) in interaction_slots(&store, &members) {
        let bag = store.bags.get(&upgrade_id)?;
        if restock_filter(bag, upgrade_slot).is_some() {
            restock(world, entity, request, &source, upgrade_id, upgrade_slot)?;
        } else if deposit::filter(bag, upgrade_slot).is_some() {
            deposit(world, entity, request, &source, upgrade_id, upgrade_slot)?;
        }
    }
    Some(())
}

fn restock(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    source: &containers::Container<'_>,
    upgrade_id: u64,
    upgrade_slot: usize,
) -> Option<()> {
    let player = entity.as_player()?;
    let mut moved = 0;
    for slot in 0..source.slots()? {
        match transfer_slot(
            world,
            entity,
            request,
            source,
            slot,
            upgrade_id,
            upgrade_slot,
        ) {
            Some(true) => moved += 1,
            Some(false) => {}
            None => break,
        }
    }
    if moved == 0 {
        player.action_bar("Nothing to restock.");
    } else {
        player.action_bar(&format!("Stacks restocked: {moved}"));
    }
    Some(())
}

pub(super) fn tick(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let requests = if let Ok(mut pending) = REQUESTS.lock() {
        if pending.is_empty() {
            return;
        }
        let keys: Vec<_> = pending
            .keys()
            .filter(|key| key.0 == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| pending.remove(&key))
            .collect::<Vec<_>>()
    } else {
        return;
    };
    for request in requests {
        host.entities
            .with_entity(world, request.owner.entity, |entity| {
                if request.owner.matches(entity) {
                    run(world, entity, request);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_deposit_uses_the_largest_exact_accepted_prefix() {
        let offer = processing::with_amount(&marker("minecraft:diamond").unwrap(), 64).unwrap();
        for capacity in 0..=64 {
            let mut calls = 0;
            let result = plan_provider_deposit(&offer, |stack| {
                calls += 1;
                let count = u32::try_from(stack_count(stack)?).ok()?;
                (count <= capacity).then(|| stack.to_vec())
            });
            assert_eq!(
                result.as_ref().map(|(count, _)| *count),
                (capacity != 0).then_some(capacity)
            );
            if let Some((count, replacement)) = result {
                assert_eq!(stack_count(&replacement), Some(count as i32));
            }
            assert!(calls <= 7);
        }
    }
    #[test]
    fn inventory_action_uses_worn_first_and_does_not_skip_a_fresh_carrier() {
        let backpack = marker("sophisticatedbackpacks:backpack").unwrap();
        let mut slots: [Stack; 41] = std::array::from_fn(|_| None);
        slots[4] = with_new_identity(&backpack, 1);
        slots[40] = with_new_identity(&backpack, 2);
        slots[38] = with_new_identity(&backpack, 3);
        assert_eq!(
            key_carrier(|slot| slots[slot as usize].clone()),
            Some((3, 0))
        );
        slots[38] = Some(backpack);
        assert_eq!(key_carrier(|slot| slots[slot as usize].clone()), None);
        slots[38] = None;
        assert_eq!(
            key_carrier(|slot| slots[slot as usize].clone()),
            Some((2, 0))
        );
    }

    #[test]
    fn child_deposit_dispatches_and_only_processes_its_own_inventory() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.items[0] = Some(
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2).unwrap(),
        );
        root.items[1] = Some(
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 3).unwrap(),
        );
        let mut child = Bag::new(0);
        child.upgrades[0] = marker("sophisticatedbackpacks:deposit_upgrade");
        store.bags.insert(1, root);
        store.bags.insert(2, child);
        store.bags.insert(3, Bag::new(0));

        assert!(has_interaction_upgrade(&store, 1));
        let members = inception::members(&store, 1);
        assert_eq!(interaction_slots(&store, &members), vec![(2, 0)]);
        assert_eq!(
            interaction_inventory_ids(&store, 1, &members, 2),
            Some(vec![2])
        );
        // A duplicate reference invalidates the child before dispatch or debit.
        let duplicate = store.bags[&1].items[0].clone();
        store.bags.get_mut(&1).unwrap().items[2] = duplicate;
        let members = inception::members(&store, 1);
        assert!(!has_interaction_upgrade(&store, 1));
        assert_eq!(interaction_inventory_ids(&store, 1, &members, 2), None);
    }

    #[test]
    fn child_restock_dispatches_and_targets_only_its_own_inventory() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.items[0] = Some(
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2).unwrap(),
        );
        root.items[1] = Some(
            with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 3).unwrap(),
        );
        let mut child = Bag::new(0);
        child.upgrades[0] = marker("sophisticatedbackpacks:restock_upgrade");
        store.bags.insert(1, root);
        store.bags.insert(2, child);
        store.bags.insert(3, Bag::new(0));

        assert!(has_interaction_upgrade(&store, 1));
        let members = inception::members(&store, 1);
        assert_eq!(interaction_slots(&store, &members), vec![(2, 0)]);
        assert_eq!(
            interaction_inventory_ids(&store, 1, &members, 2),
            Some(vec![2])
        );
        let duplicate = store.bags[&1].items[0].clone();
        store.bags.get_mut(&1).unwrap().items[2] = duplicate;
        let members = inception::members(&store, 1);
        assert!(!has_interaction_upgrade(&store, 1));
        assert_eq!(interaction_inventory_ids(&store, 1, &members, 2), None);
    }
}
