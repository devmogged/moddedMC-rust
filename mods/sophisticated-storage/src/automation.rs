use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{EntitySnapshot, World},
    item_input::{self, Offer, OutputQuery, Take},
};

use crate::{
    API, MENU, View,
    blocks::{Family, STORAGE, storage},
    inventory::Inventory,
    packing,
    pages::Page,
    shulkers,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let input = item_input::require()?;
    input.require_output()?;
    input.require_output_candidates()
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    blocks: &[&str],
) -> Result<(), RegistrationError> {
    let input = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    input.register(registry, blocks, receive)?;
    input.register_outputs(
        registry,
        STORAGE
            .iter()
            .map(|storage| (storage.id, storage.slots as u32)),
        extract,
    )?;
    input.register_output_candidates(registry, blocks, candidates)
}

fn snapshot(world: World<'_>, pos: Pos, state: u32) -> Option<(EntitySnapshot, Inventory)> {
    let storage = storage(state)?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state || packing::is_packed_bytes(&snapshot.nbt) {
        return None;
    }
    let inventory = Inventory::read(&snapshot.nbt, storage.slots)?;
    Some((snapshot, inventory))
}

fn receive(offer: Offer<'_>) -> u32 {
    let accept = || {
        let api = API.get()?;
        if !shulkers::accepts(storage(offer.state)?, offer.stack) {
            return None;
        }
        let info = api.stacks.info(offer.stack)?;
        if info.count != 1 {
            return None;
        }
        let (snapshot, mut inventory) = snapshot(offer.world, offer.position, offer.state)?;
        let slot = inventory.insert(offer.stack, info.max_count)?;
        Some(offer.simulate || persist(offer.world, offer.position, &snapshot, inventory, slot)?)
    };
    u32::from(accept().unwrap_or(false))
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let (snapshot, mut inventory) = snapshot(take.world, take.position, take.state)?;
    let slot = usize::try_from(take.slot).ok()?;
    let item = inventory.take_one(slot, take.expected)?;
    if take.expected.is_some() && !persist(take.world, take.position, &snapshot, inventory, slot)? {
        return None;
    }
    Some(item)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    if let Some((_, inventory)) = snapshot(query.world, query.position, query.state) {
        inventory.occupied().for_each(emit);
    }
}

fn persist(
    world: World<'_>,
    pos: Pos,
    snapshot: &EntitySnapshot,
    mut inventory: Inventory,
    slot: usize,
) -> Option<bool> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let storage = storage(snapshot.state)?;
    let page = Page::containing(storage.slots, slot)?;
    let view = View {
        position: pos,
        incarnation: snapshot.incarnation,
        page: page.index,
        reject_shulkers: storage.family == Family::Shulker,
    };
    let stacks = page.stacks(&inventory)?;
    let saved = inventory.encode()?;
    // Refresh the live menu under the same lock used for player clicks.
    let ok = api
        .menus
        .mutate(world, menu, view.menu_id(), &page.access(), &stacks, || {
            world.compare_entity(pos, snapshot, &saved)
        });
    if ok {
        world.update_comparator_output(pos);
    }
    Some(ok)
}
