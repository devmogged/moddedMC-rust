use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{EntitySnapshot, World},
    item_input::{self, Offer, OutputQuery, Take},
};

use crate::{API, MENU, STORAGE_ACCESS, barrel, inventory::Inventory};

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
        crate::BARRELS
            .iter()
            .map(|barrel| (barrel.id, barrel.slots as u32)),
        extract,
    )?;
    input.register_output_candidates(registry, blocks, candidates)
}

fn snapshot(world: World<'_>, pos: Pos, state: u32) -> Option<(EntitySnapshot, Inventory)> {
    let barrel = barrel(state)?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state {
        return None;
    }
    let inventory = Inventory::read(&snapshot.nbt, barrel.slots)?;
    Some((snapshot, inventory))
}

fn receive(offer: Offer<'_>) -> u32 {
    let accept = || {
        let api = API.get()?;
        let capacity = api.stacks.info(offer.stack)?.max_count;
        let (snapshot, mut inventory) = snapshot(offer.world, offer.position, offer.state)?;
        inventory.insert_one(offer.stack, capacity)?;
        Some(offer.simulate || persist(offer.world, offer.position, &snapshot, inventory)?)
    };
    u32::from(accept().unwrap_or(false))
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let (snapshot, mut inventory) = snapshot(take.world, take.position, take.state)?;
    let item = inventory.take_one(usize::try_from(take.slot).ok()?, take.expected)?;
    if take.expected.is_some() && !persist(take.world, take.position, &snapshot, inventory)? {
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
) -> Option<bool> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let stacks = inventory.stacks()?;
    let saved = inventory.encode()?;
    // Refresh the live menu under the same lock used for player clicks.
    let ok = api.menus.mutate(
        world,
        menu,
        snapshot.incarnation,
        &vec![STORAGE_ACCESS; stacks.len()],
        &stacks,
        || world.compare_entity(pos, snapshot, &saved),
    );
    if ok {
        world.update_comparator_output(pos);
    }
    Some(ok)
}
