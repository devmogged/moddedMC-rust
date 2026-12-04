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
    // shortcut: needs host targeted keybind action for worn-backpack restock and deposit.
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
        },
    );
    UseResult::Success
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

fn refund(world: World<'_>, entity: Entity<'_>, request: Request, slot: u32, raw: &[u8]) {
    let mut remainder = raw.to_vec();
    if let Ok(containers) = containers::require() {
        if let Some(source) = containers.at(world, request.position, request.face)
            && let Some(rest) = source.insert(slot, &remainder, false)
        {
            remainder = rest;
        }
        if !remainder.is_empty()
            && let Some(source) = containers.at(world, request.position, containers::NO_FACE)
            && let Some(rest) = source.insert_stacked(&remainder, false)
        {
            remainder = rest;
        }
    }
    if !remainder.is_empty()
        && !interaction::require().is_ok_and(|api| api.give(entity, &remainder))
    {
        moddedmc_api::error("Restock upgrade could not return extracted items");
    }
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
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        || ![usize::from(snapshot.selected), 40]
            .into_iter()
            .any(|index| single_bag(&snapshot.slots[index]) == Some((id, tier)))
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
    let Some(raw) = source.extract(slot, u32::MAX, true) else {
        return Some(false);
    };
    let Some((_, amount)) = host.stacks.info(&raw).and_then(|info| {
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
    // shortcut: needs host exact container-slot plus archive compare-and-commit
    // for crash atomicity. Debit first; account for the actual native result
    // (which can differ from the simulation) and refund on rejection.
    let Some(taken) = source.extract(slot, amount, false) else {
        return Some(false);
    };
    let planned = host.stacks.info(&taken).and_then(|info| {
        transfers::restock_plan_ordered(
            bag,
            upgrade_slot,
            upgrade_id,
            targets.iter().copied(),
            &taken,
            info.max_count,
            &host.stacks,
        )
    });
    let Some((plans, moved)) = planned else {
        refund(world, entity, request, slot, &taken);
        return Some(false);
    };
    if stack_count(&taken).and_then(|n| u32::try_from(n).ok()) != Some(moved) {
        // Some content handlers extract entire stacks regardless of amount.
        // Never credit a partial result whose remainder cannot be committed.
        refund(world, entity, request, slot, &taken);
        return Some(false);
    }
    for (id, mut trial) in plans {
        processing::automatic_compaction(world, &mut trial);
        store.bags.insert(id, trial);
    }
    if transfers::commit(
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
    ) == Some(true)
    {
        Some(true)
    } else {
        refund(world, entity, request, slot, &taken);
        None
    }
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
    let Some(simulated) = destination.insert_stacked(&offer, true) else {
        return Some(0);
    };
    let planned = transfers::deposit_accepted(&offer, &simulated, &host.stacks)?;
    if planned == 0 {
        return Some(0);
    }
    let debit = transfers::deposit_debit(bag, slot, planned)?;
    let mut fields = stack_fields(&offer)?;
    fields.insert("count".into(), Value::Int(i32::try_from(planned).ok()?));
    let offered = fastnbt::to_bytes(&fields).ok()?;
    // shortcut: needs host exact container-slot plus archive compare-and-commit
    // for crash atomicity. Debit the saved bag before inserting into the world.
    let original = store.bags.insert(storage_id, debit)?;
    if transfers::commit(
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
    ) != Some(true)
    {
        return None;
    }
    let remainder = destination
        .insert_stacked(&offered, false)
        .unwrap_or_else(|| offered.clone());
    let Some(moved) = transfers::deposit_accepted(&offered, &remainder, &host.stacks) else {
        moddedmc_api::error("Deposit upgrade received an invalid container remainder");
        return None;
    };
    if moved != planned && original.infinity() == 0 {
        // Restore the unaccepted portion to its original slot (including stacked
        // counts), even if the backpack's input filter would reject it.
        let restored = transfers::deposit_debit(&original, slot, moved)?;
        store.bags.insert(storage_id, restored);
        let restored = host
            .transfers
            .read(world, key)
            .flatten()
            .is_some_and(|debited| {
                transfers::commit(
                    world,
                    entity,
                    host,
                    key,
                    Some(&debited),
                    &store,
                    &snapshot,
                    &snapshot.slots,
                    None,
                    None,
                ) == Some(true)
            });
        if !restored {
            if !interaction::require().is_ok_and(|api| api.give(entity, &remainder)) {
                moddedmc_api::error("Deposit upgrade could not return rejected items");
            }
            return None;
        }
    }
    Some(moved)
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
    let player = entity.as_player()?;
    let position = player.position();
    let target = request.position;
    if (position.x - f64::from(target.x) - 0.5).powi(2)
        + (position.y - f64::from(target.y) - 0.5).powi(2)
        + (position.z - f64::from(target.z) - 0.5).powi(2)
        > 36.0
    {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let api = containers::require().ok()?;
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
