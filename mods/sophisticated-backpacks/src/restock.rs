//! Basic restock on sneak-use of a container with a backpack in hand.
use super::*;
use moddedmc_api::{Pos, containers, interaction::UseOnBlock};

const ID: &str = "sophisticatedbackpacks:restock_upgrade";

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

fn installed(bag: &Bag) -> bool {
    bag.infinity() == 0
        && bag.upgrades.iter().flatten().any(|raw| {
            single_item_id(raw).as_deref() == Some(ID)
                && filters::Filter::read(raw).is_some_and(|filter| filter.enabled)
        })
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
    if store.root_lockout(id, tier).is_some()
        || !store.bags.get(&store.canonical(id)).is_some_and(installed)
    {
        return UseResult::Pass;
    }
    // The use callback borrows the held stack. Validate the coherent player
    // inventory and transfer on the next serial world tick instead.
    // shortcut: needs host targeted keybind action for worn-backpack restock.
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

fn transfer_slot(
    world: World<'_>,
    entity: Entity<'_>,
    request: Request,
    source: &containers::Container<'_>,
    slot: u32,
) -> Option<bool> {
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
    let mut store = Store::decode(&before)?;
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
    let bag = store.bags.get(&canonical).filter(|bag| installed(bag))?;
    let Some(raw) = source.extract(slot, u32::MAX, true) else {
        return Some(false);
    };
    let Some((_, amount)) = host
        .stacks
        .info(&raw)
        .and_then(|info| transfers::restock_plan(bag, &raw, info.max_count, &host.stacks))
    else {
        return Some(false);
    };
    // shortcut: needs host exact container-slot plus archive compare-and-commit
    // for crash atomicity. Debit first; account for the actual native result
    // (which can differ from the simulation) and refund on rejection.
    let Some(taken) = source.extract(slot, amount, false) else {
        return Some(false);
    };
    let planned = host
        .stacks
        .info(&taken)
        .and_then(|info| transfers::restock_plan(bag, &taken, info.max_count, &host.stacks));
    let Some((trial, moved)) = planned else {
        refund(world, entity, request, slot, &taken);
        return Some(false);
    };
    if stack_count(&taken).and_then(|n| u32::try_from(n).ok()) != Some(moved) {
        // Some content handlers extract entire stacks regardless of amount.
        // Never credit a partial result whose remainder cannot be committed.
        refund(world, entity, request, slot, &taken);
        return Some(false);
    }
    store.bags.insert(canonical, trial);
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
    let mut moved = 0;
    for slot in 0..source.slots()? {
        match transfer_slot(world, entity, request, &source, slot) {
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
