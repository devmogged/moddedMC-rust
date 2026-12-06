use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{EntitySnapshot, World},
    item_input::{self, Offer, OutputQuery, Take},
};

use crate::{
    API, MENU, View,
    blocks::{Family, STORAGE, storage},
    double_chests::Container,
    inventory::{Inventory, stack_limit},
    pages::Page,
    shulkers,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let input = item_input::require()?;
    input.require_output()?;
    input.require_output_candidates()?;
    input.require_output_view()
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
    input.register_output_candidates(registry, blocks, candidates)?;
    let chests: Vec<_> = STORAGE
        .iter()
        .filter(|storage| storage.family == Family::Chest)
        .map(|storage| storage.id)
        .collect();
    input.register_output_view(registry, &chests, output_page, output_limit)
}

fn container(world: World<'_>, pos: Pos, state: u32) -> Option<Container> {
    let container = Container::load(world, pos)?;
    (container.state_at(pos) == Some(state)).then_some(container)
}

fn receive(offer: Offer<'_>) -> u32 {
    let accept = || {
        let api = API.get()?;
        let storage = storage(offer.state)?;
        if !shulkers::accepts(storage, offer.stack) {
            return None;
        }
        let info = api.stacks.info(offer.stack)?;
        if info.count != 1 {
            return None;
        }
        let container = container(offer.world, offer.position, offer.state)?;
        let mut inventory = container.inventory()?;
        let limit = stack_limit(storage.multiplier, offer.stack, info.max_count);
        let slot = inventory.insert(offer.stack, limit)?;
        Some(offer.simulate || persist(offer.world, &container, inventory, slot)?)
    };
    u32::from(accept().unwrap_or(false))
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let container = container(take.world, take.position, take.state)?;
    let mut inventory = container.inventory()?;
    let slot = usize::try_from(take.slot).ok()?;
    let item = inventory.take_one(slot, take.expected)?;
    if take.expected.is_some() && !persist(take.world, &container, inventory, slot)? {
        return None;
    }
    Some(item)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    if let Some(inventory) = container(query.world, query.position, query.state)
        .and_then(|container| container.inventory())
    {
        inventory.occupied().for_each(emit);
    }
}

fn output_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let container = container(query.world, query.position, query.state)?;
    let slots = u32::try_from(container.slots()).ok()?;
    let start = start.min(slots);
    let end = start.saturating_add(max).min(slots);
    if start < end {
        let stacks = container
            .inventory()?
            .page_stacks(start as usize..end as usize)?;
        for (slot, stack) in (start..end).zip(stacks) {
            if let Some(stack) = stack {
                emit(slot, &stack);
            }
        }
    }
    Some(slots)
}

fn output_limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    let Some(container) = container(query.world, query.position, query.state) else {
        return 0;
    };
    let slot = slot as usize;
    if slot >= container.slots() {
        return 0;
    }
    container
        .inventory()
        .and_then(|inventory| inventory.preview(slot))
        .and_then(|(_, stack)| API.get()?.stacks.info(&stack))
        .map_or(64, |info| info.max_count)
}

fn persist(
    world: World<'_>,
    container: &Container,
    inventory: Inventory,
    slot: usize,
) -> Option<bool> {
    persist_inventory(world, container, inventory, slot, |inventory| {
        container.commit(world, inventory)
    })
}

pub(crate) fn persist_inventory(
    world: World<'_>,
    container: &Container,
    inventory: Inventory,
    slot: usize,
    commit: impl FnOnce(Inventory) -> bool,
) -> Option<bool> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let page = Page::containing(container.slots(), slot)?;
    let view = container.view(page.index);
    let stacks = page.stacks(&inventory)?;
    let access = page.access();
    let persist = || commit(inventory);
    let ok = if container.storage.is_limited() {
        api.menus.mutate_wide(
            world,
            menu,
            view.menu_id(),
            &access,
            &stacks,
            &page.limits(container.storage.multiplier),
            persist,
        )
    } else {
        api.menus
            .mutate(world, menu, view.menu_id(), &access, &stacks, persist)
    };
    if ok {
        container.update_comparators(world);
        if container.storage.is_limited() {
            crate::limited_visual::changed(world, container.position);
        }
    }
    Some(ok)
}

pub(crate) fn persist_with(
    world: World<'_>,
    pos: Pos,
    snapshot: &EntitySnapshot,
    mut inventory: Inventory,
    slot: usize,
    commit: impl FnOnce(&[u8]) -> bool,
) -> Option<bool> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let storage = storage(snapshot.state)?;
    let page = Page::containing(storage.slots, slot)?;
    let view = View {
        position: pos,
        incarnation: snapshot.incarnation,
        partner: 0,
        page: page.index,
        reject_shulkers: storage.family == Family::Shulker,
        multiplier: storage.multiplier,
    };
    let stacks = page.stacks(&inventory)?;
    let saved = inventory.encode()?;
    // Refresh the live menu under the same lock used for player clicks.
    let persist = || commit(&saved);
    let access = page.access();
    let ok = if storage.is_limited() {
        api.menus.mutate_wide(
            world,
            menu,
            view.menu_id(),
            &access,
            &stacks,
            &page.limits(storage.multiplier),
            persist,
        )
    } else {
        api.menus
            .mutate(world, menu, view.menu_id(), &access, &stacks, persist)
    };
    if ok {
        world.update_comparator_output(pos);
        if storage.is_limited() {
            crate::limited_visual::changed(world, pos);
        }
    }
    Some(ok)
}
