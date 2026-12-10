use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS,
    content::{EntitySnapshot, World},
    item_input::{self, Offer, OutputQuery, Take},
};

use crate::{
    API, MENU, View,
    blocks::{Family, STORAGE, storage},
    controller,
    double_chests::Container,
    filters::{self, Transfer},
    inventory::{Compound, Inventory, stack_limit},
    pages::Page,
    shulkers, storage_io,
    voiding::{self, Insertion},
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
    let input_blocks = blocks
        .iter()
        .copied()
        .chain([controller::ID])
        .chain(storage_io::INPUTS)
        .collect::<Vec<_>>();
    let output_blocks = blocks
        .iter()
        .copied()
        .chain([controller::ID])
        .chain(storage_io::OUTPUTS)
        .collect::<Vec<_>>();
    input.register(registry, &input_blocks, receive)?;
    input.register_outputs(
        registry,
        STORAGE
            .iter()
            .map(|storage| (storage.id, storage.slots as u32))
            .chain([(controller::ID, 1)])
            .chain(storage_io::OUTPUTS.map(|port| (port, 1))),
        extract,
    )?;
    input.register_output_candidates(registry, &output_blocks, candidates)?;
    let output_views: Vec<_> = STORAGE
        .iter()
        .map(|storage| storage.id)
        .chain([controller::ID])
        .chain(storage_io::OUTPUTS)
        .collect();
    input.register_output_view(registry, &output_views, output_page, output_limit)?;
    // Pure single-cell plans let an external portable inventory journal its
    // own archive and this storage's exact postimage together.
    let storage_blocks: Vec<_> = STORAGE.iter().map(|storage| storage.id).collect();
    if let Ok(insert) = moddedmc_api::containers::require_journaled_insert() {
        insert.register(registry, &storage_blocks, plan_insert)?;
    }
    if let Ok(extract) = moddedmc_api::containers::require_journaled_extract() {
        extract.register(registry, &storage_blocks, plan_extract)?;
    }
    Ok(())
}

fn plan_inventory(
    state: u32,
    entity: &[u8],
) -> Option<(&'static crate::blocks::Storage, Inventory)> {
    let storage = storage(state)?;
    if crate::double_chests::is_double(state) || crate::packing::is_packed_bytes(entity) {
        return None;
    }
    let inventory = Inventory::read(entity, storage.slots)?;
    // Compaction needs world recipe lookup and follow-up scheduling. Do not
    // silently omit those effects in a pure single-cell provider.
    if crate::stack_upgrades::installed(inventory.entity_data())
        .iter()
        .any(|entry| {
            matches!(entry, fastnbt::Value::Compound(stack) if filters::item_id(stack)
            .is_some_and(|id| crate::compacting::label(id).is_some()))
        })
    {
        return None;
    }
    Some((storage, inventory))
}

fn plan_insert(plan: moddedmc_api::containers::InsertPlan<'_>) -> Option<Vec<u8>> {
    let (storage, mut inventory) = plan_inventory(plan.state, plan.entity)?;
    if !shulkers::accepts(storage, plan.stack)
        || !filters::allows(&inventory, plan.stack, Transfer::Input)
    {
        return None;
    }
    let info = API.get()?.stacks.info(plan.stack)?;
    if info.count != 1 {
        return None;
    }
    let base = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base, plan.stack, info.max_count);
    voiding::insert(&mut inventory, storage, plan.stack, limit)?;
    inventory.encode()
}

fn plan_extract(
    plan: moddedmc_api::containers::ExtractPlan<'_>,
) -> Option<moddedmc_api::containers::ExtractedItem> {
    let (_, mut inventory) = plan_inventory(plan.state, plan.entity)?;
    let slot = usize::try_from(plan.slot).ok()?;
    let (_, resource) = inventory.preview(slot)?;
    if !filters::allows(&inventory, &resource, Transfer::Output) {
        return None;
    }
    let stack = inventory.take_one(slot, None)?;
    inventory.take_one(slot, Some(&stack))?;
    Some(moddedmc_api::containers::ExtractedItem {
        entity: inventory.encode()?,
        stack,
    })
}

fn is_routed(state: u32) -> bool {
    controller::is_controller(state) || storage_io::is_port(state)
}

fn container(world: World<'_>, pos: Pos, state: u32) -> Option<Container> {
    let container = Container::load(world, pos)?;
    (container.state_at(pos) == Some(state)).then_some(container)
}

fn receive(offer: Offer<'_>) -> u32 {
    if is_routed(offer.state) {
        return controller_insert(offer);
    }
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
        if !filters::allows(&inventory, offer.stack, Transfer::Input) {
            return None;
        }
        let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
        let limit = stack_limit(base_limit, offer.stack, info.max_count);
        let insertion = voiding::insert(&mut inventory, storage, offer.stack, limit)?;
        Some(
            offer.simulate
                || persist_insert(offer.world, &container, inventory, insertion, offer.stack)?,
        )
    };
    u32::from(accept().unwrap_or(false))
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let slot = usize::try_from(take.slot).ok()?;
    let (container, slot) = if is_routed(take.state) {
        controller_slot(take.world, take.position, take.state, slot)?
    } else {
        (container(take.world, take.position, take.state)?, slot)
    };
    let mut inventory = container.inventory()?;
    let (_, resource) = inventory.preview(slot)?;
    if !filters::allows(&inventory, &resource, Transfer::Output) {
        return None;
    }
    let retries = if take.expected.is_some() {
        crate::compacting::retries(
            take.world,
            &container,
            &inventory,
            crate::compacting::extracted_id(&resource, None),
        )
    } else {
        Vec::new()
    };
    let item = inventory.take_one(slot, take.expected)?;
    if take.expected.is_some() {
        if !persist(take.world, &container, inventory, slot)? {
            return None;
        }
        crate::compacting::schedule(take.world, retries);
    }
    Some(item)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    if is_routed(query.state) {
        let mut base = 0;
        for container in controller_containers(query.world, query.position, query.state) {
            if let Some(inventory) = container.inventory() {
                for slot in inventory.occupied() {
                    let relative = base + slot;
                    if relative < MAX_SPARSE_ITEM_OUTPUT_SLOTS {
                        emit(relative);
                    }
                }
            }
            base += container.slots() as u32;
            if base >= MAX_SPARSE_ITEM_OUTPUT_SLOTS {
                break;
            }
        }
        return;
    }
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
    if is_routed(query.state) {
        return controller_page(query, start, max, emit);
    }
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
    let slot = slot as usize;
    let resolved = if is_routed(query.state) {
        controller_slot(query.world, query.position, query.state, slot)
    } else {
        container(query.world, query.position, query.state).map(|container| (container, slot))
    };
    let Some((container, slot)) = resolved else {
        return 0;
    };
    if slot >= container.slots() {
        return 0;
    }
    container
        .inventory()
        .and_then(|inventory| inventory.preview(slot))
        .and_then(|(_, stack)| API.get()?.stacks.info(&stack))
        .map_or(64, |info| info.max_count)
}

fn controller_containers(
    world: World<'_>,
    pos: Pos,
    state: u32,
) -> impl Iterator<Item = Container> {
    let positions = storage_io::root(world, pos, state)
        .map_or_else(Vec::new, |(controller_pos, root)| {
            controller::network(world, controller_pos, &root.nbt)
        });
    positions
        .into_iter()
        .filter_map(move |position| Container::load(world, position))
}

fn controller_slot(
    world: World<'_>,
    pos: Pos,
    state: u32,
    mut slot: usize,
) -> Option<(Container, usize)> {
    for container in controller_containers(world, pos, state) {
        if slot < container.slots() {
            return Some((container, slot));
        }
        slot -= container.slots();
    }
    None
}

fn controller_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let mut base = 0;
    let end = start.saturating_add(max).min(MAX_SPARSE_ITEM_OUTPUT_SLOTS);
    for container in controller_containers(query.world, query.position, query.state) {
        let upper = base + container.slots() as u32;
        let from = start.max(base);
        let to = end.min(upper);
        if from < to {
            for (slot, stack) in (from..to).zip(
                container
                    .inventory()?
                    .page_stacks((from - base) as usize..(to - base) as usize)?,
            ) {
                if let Some(stack) = stack {
                    emit(slot, &stack);
                }
            }
        }
        base = upper;
        if base >= MAX_SPARSE_ITEM_OUTPUT_SLOTS {
            break;
        }
    }
    Some(base.min(MAX_SPARSE_ITEM_OUTPUT_SLOTS))
}

fn controller_insert(offer: Offer<'_>) -> u32 {
    let insert = || {
        let stack: Compound = fastnbt::from_bytes(offer.stack).ok()?;
        let fastnbt::Value::String(id) = stack.get("id")? else {
            return None;
        };
        let info = API.get()?.stacks.info(offer.stack)?;
        if info.count != 1 {
            return None;
        }
        let mut best: Option<(u8, Container, Inventory, Insertion)> = None;
        for container in controller_containers(offer.world, offer.position, offer.state) {
            if !shulkers::accepts(container.storage, offer.stack) {
                continue;
            }
            let Some(mut inventory) = container.inventory() else {
                continue;
            };
            if !filters::allows(&inventory, offer.stack, Transfer::Input) {
                continue;
            }
            let priority = if inventory.has_stack(offer.stack) {
                0
            } else if inventory.has_item(id) {
                1
            } else {
                2
            };
            if best
                .as_ref()
                .is_some_and(|(chosen, ..)| priority >= *chosen)
            {
                continue;
            }
            let base_limit =
                crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
            let limit = stack_limit(base_limit, offer.stack, info.max_count);
            let Some(insertion) =
                voiding::insert(&mut inventory, container.storage, offer.stack, limit)
            else {
                continue;
            };
            if offer.simulate {
                return Some(());
            }
            best = Some((priority, container, inventory, insertion));
            if priority == 0 {
                break;
            }
        }
        let (_, container, inventory, insertion) = best?;
        persist_insert(offer.world, &container, inventory, insertion, offer.stack)?.then_some(())
    };
    u32::from(insert().is_some())
}

fn persist_insert(
    world: World<'_>,
    container: &Container,
    mut inventory: Inventory,
    insertion: Insertion,
    incoming: &[u8],
) -> Option<bool> {
    let refresh = match insertion {
        Insertion::Stored(_) => {
            crate::compacting::on_insert(world, container.storage, &mut inventory, incoming, false)
        }
        Insertion::Voided => true,
    };
    let saved = persist(world, container, inventory, insertion.slot())?;
    if saved && refresh {
        crate::pages::schedule_refresh(world, container.position);
    }
    Some(saved)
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
    let page = Page::containing(
        container.slots(),
        container.storage.upgrade_slots,
        !container.storage.is_limited(),
        slot,
    )?;
    let view = container.view(page);
    let stacks = view.menu_stacks(page, &inventory)?;
    let before = if container.storage.is_limited() {
        Some(view.menu_stacks(page, &container.inventory()?)?)
    } else {
        None
    };
    let recovery = before.as_deref().map_or(Recovery::Strict, Recovery::Before);
    let ok = refresh_page(world, view, page, &stacks, recovery, || commit(inventory))?;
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
    let storage = storage(snapshot.state)?;
    let page = Page::containing(
        storage.slots,
        storage.upgrade_slots,
        !storage.is_limited(),
        slot,
    )?;
    let view = View {
        position: pos,
        incarnation: snapshot.incarnation,
        partner: 0,
        page: page.index,
        reject_shulkers: storage.family == Family::Shulker,
        upgrade_start: page.item_count() as u8,
        upgrade_slots: storage.upgrade_slots as u8,
        base_limit: crate::stack_upgrades::base_limit(storage, inventory.entity_data()),
    };
    let stacks = view.menu_stacks(page, &inventory)?;
    let saved = inventory.encode()?;
    // Refresh the live menu under the same lock used for player clicks.
    let before = if storage.is_limited() {
        Some(view.menu_stacks(page, &Inventory::read(&snapshot.nbt, storage.slots)?)?)
    } else {
        None
    };
    let recovery = before.as_deref().map_or(Recovery::Strict, Recovery::Before);
    let ok = refresh_page(world, view, page, &stacks, recovery, || commit(&saved))?;
    if ok {
        world.update_comparator_output(pos);
        if storage.is_limited() {
            crate::limited_visual::changed(world, pos);
        }
    }
    Some(ok)
}

#[derive(Clone, Copy)]
pub(crate) enum Recovery<'a> {
    Strict,
    Before(&'a [Option<Vec<u8>>]),
    Refresh,
}

pub(crate) fn refresh_page(
    world: World<'_>,
    view: View,
    page: Page,
    stacks: &[Option<Vec<u8>>],
    recovery: Recovery<'_>,
    persist: impl FnOnce() -> bool,
) -> Option<bool> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let access = view.access(page);
    Some(if view.upgrade_slots != 0 {
        let limits = view.limits(page);
        match recovery {
            Recovery::Strict => api.menus.mutate_wide(
                world,
                menu,
                view.menu_id(),
                &access,
                stacks,
                &limits,
                persist,
            ),
            Recovery::Before(before) => api.menus.mutate_wide_recovery(
                world,
                menu,
                view.menu_id(),
                &access,
                before,
                stacks,
                &limits,
                persist,
            ),
            Recovery::Refresh => api.menus.refresh_wide_recovery(
                world,
                menu,
                view.menu_id(),
                &access,
                stacks,
                &limits,
                persist,
            ),
        }
    } else {
        api.menus
            .mutate(world, menu, view.menu_id(), &access, stacks, persist)
    })
}
