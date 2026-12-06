//! Native item input/output for all six placed backpack tiers.

use moddedmc_api::{
    Pos,
    block_output::ArchiveEdit,
    content::{EntitySnapshot, World},
    item_input::{self, Offer, OutputQuery, Take},
};

use super::*;

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let input = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let names = TIERS.map(|(name, ..)| format!("{NS}{name}_block"));
    let blocks = names.each_ref().map(String::as_str);
    input.register(registry, &blocks, receive)?;
    // The sparse candidates and paged view expose the actual size, including Inception.
    input.register_outputs(registry, blocks.map(|id| (id, 1)), extract)?;
    input.register_output_candidates(registry, &blocks, candidates)?;
    input.register_output_view(registry, &blocks, output_page, output_limit)
}

struct Backpack {
    expected: Vec<u8>,
    key: Key,
    cell: EntitySnapshot,
    store: Store,
    root: u64,
    members: Vec<u64>,
}

impl Backpack {
    fn load(world: World<'_>, pos: Pos, state: u32) -> Option<Self> {
        let key = *KEY.get()?;
        let expected = HOST.get()?.saved.read(&world, key)?;
        let store = Store::decode(&expected)?;
        let dimension = world.dimension_id()?;
        let point = [pos.x, pos.y, pos.z];
        let (&carrier, placement) = store
            .placed
            .iter()
            .find(|(_, p)| p.dimension == dimension && p.position == point)?;
        let (_, tier) = single_bag(&placement.stack)?;
        let cell = placed_transfer::live_carrier_snapshot(world, &store, carrier, tier, point)?;
        let root = store.canonical(carrier);
        if cell.state != state || !store.idle_upgrade_root(root) {
            return None;
        }
        let mut members = inception::members(&store, root);
        members.retain(|&id| id == root || no_foreign_carrier(world, None, id));
        if !no_foreign_carrier(world, None, carrier) {
            return None;
        }
        let members = inception::ordered(&store, root, &members, inception::inventories_enabled());
        Some(Self {
            expected,
            key,
            cell,
            store,
            root,
            members,
        })
    }

    fn commit(&self, world: World<'_>, pos: Pos) -> Option<()> {
        let bytes = self.store.encode()?;
        world
            .compare_entity_archive(
                pos,
                &self.cell,
                &self.cell.nbt,
                ArchiveEdit {
                    key: self.key,
                    expected: Some(&self.expected),
                    replacement: &bytes,
                },
            )
            .then_some(())
    }

    fn slots(&self) -> impl Iterator<Item = (u64, usize, &Stack)> {
        self.members.iter().flat_map(|&id| {
            self.store.bags[&id]
                .items
                .iter()
                .enumerate()
                .map(move |(slot, stack)| (id, slot, stack))
        })
    }

    fn allowed(&self, id: u64, raw: &[u8], input: bool) -> bool {
        let Some(host) = HOST.get() else {
            return false;
        };
        filters::processing_allowed(&self.store.bags[&self.root], true, raw, input, &host.stacks)
            && filters::processing_allowed(
                &self.store.bags[&id],
                id != self.root,
                raw,
                input,
                &host.stacks,
            )
    }
}

fn receive(offer: Offer<'_>) -> u32 {
    let accept = || {
        let host = HOST.get()?;
        let item = host.stacks.info(offer.stack)?;
        if item.count != 1 {
            return None;
        }
        let _guard = STORE_LOCK.try_lock().ok()?;
        let mut pack = Backpack::load(offer.world, offer.position, offer.state)?;
        for &id in &pack.members {
            if !pack.allowed(id, offer.stack, true) {
                continue;
            }
            let bag = &pack.store.bags[&id];
            let mut trial = bag.clone();
            if transfers::insert(&mut trial, offer.stack, 1, item.max_count, &host.stacks)? != 0 {
                continue;
            }
            if !offer.simulate && trial.items != bag.items {
                processing::schedule_insert_compaction(&mut trial, &bag.items);
                processing::automatic_compaction(offer.world, &mut trial);
                pack.store.bags.insert(id, trial);
                pack.commit(offer.world, offer.position)?;
            }
            return Some(());
        }
        None
    };
    u32::from(accept().is_some())
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let host = HOST.get()?;
    let _guard = STORE_LOCK.try_lock().ok()?;
    let mut pack = Backpack::load(take.world, take.position, take.state)?;
    let (id, slot, raw) = pack.slots().nth(take.slot as usize)?;
    let raw = raw.as_deref()?;
    if tier(&item_id(raw)?).is_some() || !pack.allowed(id, raw, false) {
        return None;
    }
    let item = filters::ghost(raw)?;
    if let Some(expected) = take.expected {
        if stack_count(expected) != Some(1)
            || item_id(expected) != item_id(&item)
            || host.stacks.matches_components(expected, &item, true, true) != Some(true)
        {
            return None;
        }
        let bag = &pack.store.bags[&id];
        if bag.infinity() == 0 {
            let mut trial = transfers::deposit_debit(bag, slot, 1)?;
            processing::schedule_extraction_compaction(take.world, &mut trial, &bag.items);
            pack.store.bags.insert(id, trial);
            pack.commit(take.world, take.position)?;
        }
    }
    Some(item)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    let Ok(_guard) = STORE_LOCK.try_lock() else {
        return;
    };
    if let Some(pack) = Backpack::load(query.world, query.position, query.state) {
        for (index, (id, _, raw)) in pack.slots().enumerate() {
            if let Some(raw) = raw
                && item_id(raw).is_some_and(|name| tier(&name).is_none())
                && pack.allowed(id, raw, false)
            {
                emit(index as u32);
            }
        }
    }
}

fn output_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let _guard = STORE_LOCK.try_lock().ok()?;
    let pack = Backpack::load(query.world, query.position, query.state)?;
    let total = pack.slots().count() as u32;
    let start = start.min(total);
    for (offset, (_, _, stack)) in pack
        .slots()
        .skip(start as usize)
        .take(max as usize)
        .enumerate()
    {
        if let Some(raw) = stack {
            emit(start + offset as u32, raw);
        }
    }
    Some(total)
}

fn output_limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    let limit = || {
        let host = HOST.get()?;
        let _guard = STORE_LOCK.try_lock().ok()?;
        let pack = Backpack::load(query.world, query.position, query.state)?;
        let (id, _, raw) = pack.slots().nth(slot as usize)?;
        let raw = raw.as_deref()?;
        let one = filters::ghost(raw)?;
        let native = host.stacks.info(&one)?.max_count;
        Some(stack_effects::limit(
            &item_id(raw)?,
            native,
            stack_effects::base_limit(&pack.store.bags[&id].upgrades),
        ))
    };
    limit().unwrap_or(64)
}
