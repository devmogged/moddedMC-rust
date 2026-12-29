use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS,
    containers,
    content::{EntitySnapshot, World},
    item_input::{self, HopperTransfer, Offer, OutputQuery, Take},
};

use crate::{
    API, MENU, View,
    blocks::{STORAGE, storage},
    compression, controller,
    double_chests::Container,
    filters::{self, Transfer},
    inventory::{Compound, Inventory, stack_limit},
    pages::Page,
    shulkers, storage_io,
    voiding::{self, Insertion},
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let input = item_input::require()?;
    input.require_hopper_transfer()?;
    containers::require_ticking_mixed_item_transfer()?;
    containers::require_guarded_item_debit()?;
    containers::require_guarded_archive_transfer()?;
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
    input.register(registry, &input_blocks, |offer| receive(offer, None))?;
    // Opt both sides of native transfers into the serial checkpoint phase.
    let mut endpoints = input_blocks.clone();
    endpoints.push(storage_io::OUTPUT);
    input.register_hopper_transfer(registry, &endpoints, transfer_hopper)?;
    input.register_outputs(
        registry,
        STORAGE
            .iter()
            .map(|storage| {
                (
                    storage.id,
                    crate::upgrade_slots::configured_inventory(storage) as u32,
                )
            })
            .chain([(controller::ID, 1)])
            .chain(storage_io::OUTPUTS.map(|port| (port, 1))),
        |take| extract(take, None),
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
    if let Ok(snapshots) = containers::require_snapshot_item_plans() {
        snapshots.register_view(registry, &storage_blocks, snapshot_view)?;
    }
    if let Ok(capacity) = containers::require_snapshot_item_capacity() {
        capacity.register_capacity(registry, &storage_blocks, snapshot_capacity)?;
    }
    Ok(())
}

fn plan_inventory(
    state: u32,
    entity: &[u8],
) -> Option<(&'static crate::blocks::Storage, Inventory)> {
    let storage = storage(state)?;
    if crate::double_chests::is_double(state)
        || crate::packing::is_packed_bytes(entity)
        // A single-cell producer cannot settle the linked archive atomically.
        || crate::linked_storage::has_marker(entity)
        || compression::blocks_fallback(entity)
    {
        return None;
    }
    let inventory = Inventory::read_storage(entity, storage)?;
    // Exact read-only Survival Infinity is not an ordinary native credit or
    // debit plan. Do not pretend retained infinite stock is a mutable seed.
    if crate::infinity::has(inventory.entity_data()) {
        return None;
    }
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

fn snapshot_view(
    query: containers::ItemSnapshotQuery<'_>,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let (_, inventory) = plan_inventory(query.state, query.entity)?;
    let slots = inventory.capacity();
    for (index, stack) in inventory.page_stacks(0..slots)?.into_iter().enumerate() {
        if let Some(stack) =
            stack.filter(|stack| filters::allows(&inventory, stack, Transfer::Output))
        {
            emit(u32::try_from(index).ok()?, &stack);
        }
    }
    u32::try_from(slots).ok()
}

/// Report physical fullness only after ordinary sided owner admission.
fn snapshot_capacity(
    query: containers::ItemSnapshotQuery<'_>,
    stack: &[u8],
) -> containers::SnapshotCapacity {
    use containers::SnapshotCapacity;

    let quote = || {
        // Keep paired/linked, compressed or packed providers unknown, as well
        // as deliberate memory, locking or Void policies: not accepting a new
        // stack there does not prove that an ordinary free slot is absent.
        let (storage, mut inventory) = plan_inventory(query.state, query.entity)?;
        let data = inventory.entity_data();
        if storage.is_limited()
            || crate::memory::configured(data)
            || crate::locking::is_locked(data)
            || crate::stack_upgrades::installed(data).iter().any(|entry| {
                matches!(entry, fastnbt::Value::Compound(upgrade) if filters::item_id(upgrade)
                    .is_some_and(|id| voiding::label(id).is_some()))
            })
            || !shulkers::accepts(storage, stack)
            || !filters::allows(&inventory, stack, Transfer::Input)
        {
            return None;
        }
        let info = API.get()?.stacks.info(stack)?;
        if info.count != 1 || info.max_count == 0 {
            return None;
        }
        let base = crate::stack_upgrades::base_limit(storage, data);
        let limit = stack_limit(base, stack, info.max_count);
        match voiding::offer(&mut inventory, storage, stack, limit)? {
            (Some(_), 0) => Some(SnapshotCapacity::AcceptsOne),
            (None, 1) => Some(SnapshotCapacity::Full),
            _ => None,
        }
    };
    quote().unwrap_or(SnapshotCapacity::Unknown)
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

fn transfer_hopper(request: HopperTransfer<'_>) -> bool {
    request.dispatch(receive, extract)
}

fn receive(offer: Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> u32 {
    if is_routed(offer.state) {
        return controller_insert(offer, hopper);
    }
    let accept = || {
        let api = API.get()?;
        let container = container(offer.world, offer.position, offer.state)?;
        let storage = container.storage;
        if !shulkers::accepts(storage, offer.stack) {
            return None;
        }
        let info = api.stacks.info(offer.stack)?;
        if info.count != 1 {
            return None;
        }
        let mut inventory = container.inventory()?;
        if !filters::allows(&inventory, offer.stack, Transfer::Input) {
            return None;
        }
        if compression::has_mode(inventory.entity_data()) {
            if !compression::active_inventory(storage, &inventory) {
                return None;
            }
            if voiding::installed(&inventory) {
                let insertion = compression::insert_processed(
                    offer.world,
                    storage,
                    &mut inventory,
                    offer.stack,
                )?;
                if !admit_direct_void(&container, insertion, offer.simulate, hopper) {
                    return None;
                }
                return Some(
                    offer.simulate
                        || hopper.is_some()
                            && persist_insert(
                                offer.world,
                                &container,
                                inventory,
                                insertion,
                                offer.stack,
                                hopper,
                            )?,
                );
            }
            let base = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
            let slot = compression::quote_offer(offer.world, &mut inventory, base, offer.stack)
                .map(|(slot, _)| slot)
                .or_else(|| {
                    let limit = stack_limit(
                        crate::stack_upgrades::base_limit(storage, inventory.entity_data()),
                        offer.stack,
                        info.max_count,
                    );
                    compression::insert_ordinary(&mut inventory, offer.stack, limit)
                })?;
            return Some(
                offer.simulate
                    || hopper.is_some()
                        && persist(offer.world, &container, inventory, slot, hopper, false)?,
            );
        }
        let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
        let limit = stack_limit(base_limit, offer.stack, info.max_count);
        let insertion = voiding::insert(&mut inventory, storage, offer.stack, limit)?;
        if !admit_direct_void(&container, insertion, offer.simulate, hopper) {
            return None;
        }
        Some(
            offer.simulate
                || persist_insert(
                    offer.world,
                    &container,
                    inventory,
                    insertion,
                    offer.stack,
                    hopper,
                )?,
        )
    };
    u32::from(accept().unwrap_or(false))
}

fn extract(take: Take<'_>, hopper: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    let slot = usize::try_from(take.slot).ok()?;
    let (container, slot) = if is_routed(take.state) {
        controller_slot(take.world, take.position, take.state, slot)?
    } else {
        (container(take.world, take.position, take.state)?, slot)
    };
    let mut inventory = container.inventory()?;
    if compression::has_mode(inventory.entity_data()) {
        if !compression::active_inventory(container.storage, &inventory) {
            return None;
        }
        if compression::protected(&inventory, slot) {
            let base =
                crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
            let preview;
            let expected = match take.expected {
                Some(item) => item,
                None => {
                    let stacks = compression::projection(
                        take.world,
                        &inventory,
                        base,
                        slot..slot + 1,
                        false,
                    )?;
                    preview = crate::limited::remainder(stacks.first()?.as_deref()?, 1)?;
                    &preview
                }
            };
            if !filters::allows(&inventory, expected, Transfer::Output) {
                return None;
            }
            let item = compression::quote_take(take.world, &mut inventory, base, slot, expected)?;
            return (take.expected.is_none()
                || hopper.is_some()
                    && persist(take.world, &container, inventory, slot, hopper, false)?)
            .then_some(item);
        }
    }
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
        if !persist(take.world, &container, inventory, slot, hopper, false)? {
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
                let mut output = |slot| {
                    let relative = base + slot;
                    if relative < MAX_SPARSE_ITEM_OUTPUT_SLOTS {
                        emit(relative);
                    }
                };
                if compression::has_mode(inventory.entity_data()) {
                    if let Some(stacks) = projected_output(
                        query.world,
                        &container,
                        &inventory,
                        0..inventory.capacity(),
                    ) {
                        for (i, _) in stacks
                            .iter()
                            .enumerate()
                            .filter(|(_, stack)| stack.is_some())
                        {
                            output(i as u32);
                        }
                    }
                } else {
                    inventory.occupied().for_each(output);
                }
            }
            base += container.slots() as u32;
            if base >= MAX_SPARSE_ITEM_OUTPUT_SLOTS {
                break;
            }
        }
        return;
    }
    let Some(container) = container(query.world, query.position, query.state) else {
        return;
    };
    let Some(inventory) = container.inventory() else {
        return;
    };
    if compression::has_mode(inventory.entity_data()) {
        if !compression::active_inventory(container.storage, &inventory) {
            return;
        }
        let base = crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
        if let Some(stacks) = compression::projection(
            query.world,
            &inventory,
            base,
            0..inventory.capacity(),
            false,
        ) {
            for (i, _) in stacks.iter().enumerate().filter(|(_, s)| s.is_some()) {
                emit(i as u32);
            }
        }
    } else {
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
        let inventory = container.inventory()?;
        let mut stacks = inventory.page_stacks(start as usize..end as usize)?;
        if compression::has_mode(inventory.entity_data()) {
            if !compression::active_inventory(container.storage, &inventory) {
                return Some(slots);
            }
            let base =
                crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
            stacks = compression::projection(
                query.world,
                &inventory,
                base,
                start as usize..end as usize,
                false,
            )?;
        }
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
    controller_members(world, storage_io::root(world, pos, state))
}

fn controller_members(
    world: World<'_>,
    root: Option<(Pos, EntitySnapshot)>,
) -> impl Iterator<Item = Container> {
    let positions = root.map_or_else(Vec::new, |(controller_pos, root)| {
        controller::network(world, controller_pos, &root.nbt)
    });
    let mut shared_banks = std::collections::BTreeSet::new();
    positions
        .into_iter()
        .filter_map(move |position| Container::load(world, position))
        .filter(move |container| {
            (!compression::blocks_fallback(container.data())
                || container
                    .inventory()
                    .is_some_and(|inventory| compression::admits_view(container, &inventory)))
                && container
                    .shared_bank_id()
                    .is_none_or(|id| shared_banks.insert(id))
        })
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

fn projected_output(
    world: World<'_>,
    container: &Container,
    inventory: &Inventory,
    range: std::ops::Range<usize>,
) -> Option<Vec<Option<Vec<u8>>>> {
    if compression::has_mode(inventory.entity_data()) {
        if !compression::admits_view(container, inventory) {
            return None;
        }
        let base = crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
        compression::projection(world, inventory, base, range, false)
    } else {
        inventory.page_stacks(range)
    }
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
            let inventory = container.inventory()?;
            let range = (from - base) as usize..(to - base) as usize;
            for (slot, stack) in (from..to).zip(projected_output(
                query.world,
                &container,
                &inventory,
                range,
            )?) {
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

// The new exact native path is separate from every existing automatic
// route. It witnesses a direct Controller, one reciprocal ordinary pair
// and one direct empty installed-filter competitor. No linked archive,
// connector-only path, generic provider or Void disposition is admitted.
fn paired_intrinsic_hopper(offer: &Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> Option<u32> {
    let world = offer.world;
    let api = API.get()?;
    if !controller::is_controller(offer.state) || offer.face != 1 {
        return None;
    }
    if !offer.simulate {
        let request = hopper?;
        let description = api.content.describe_state(request.hopper_state)?;
        let (name, properties) = description.strip_suffix(']')?.split_once('[')?;
        if request.position != offer.position
            || request.state != offer.state
            || request.face != offer.face
            || request.hopper != controller::relative(offer.position, 1)
            || request.output_slot.is_some()
            || request.item != offer.stack
            || name != "minecraft:hopper"
            || !properties
                .split(',')
                .any(|property| property == "facing=down")
            || !properties
                .split(',')
                .any(|property| property == "enabled=true")
        {
            return None;
        }
    }
    let service = containers::require_ticking_mixed_item_transfer().ok()?;
    let (origin, root) = storage_io::root(world, offer.position, offer.state)?;
    let root_data: Compound = fastnbt::from_bytes(&root.nbt).ok()?;
    if origin != offer.position
        || root.incarnation == 0
        || !match root_data.get("linkedBlocks") {
            None => true,
            Some(fastnbt::Value::IntArray(links)) => links.is_empty(),
            _ => false,
        }
    {
        return None;
    }
    // Do not scan an ordinary non-paired Controller twice for the new path.
    if !(0..6).any(|face| {
        world
            .block_state(controller::relative(origin, face))
            .is_some_and(|state| {
                storage(state).is_some_and(|storage| storage.family == crate::blocks::Family::Chest)
                    && crate::double_chests::is_double(state)
            })
    }) {
        return None;
    }
    let direct = |pos| (0..6).any(|face| controller::relative(origin, face) == pos);
    let members = controller::network(world, origin, &root.nbt);
    let [first, second] = members.as_slice() else {
        return None;
    };
    let first = Container::load(world, *first)?;
    let second = Container::load(world, *second)?;
    let (pair, decoy) = match (first.other.is_some(), second.other.is_some()) {
        (true, false) => (first, second),
        (false, true) => (second, first),
        _ => return None,
    };
    let (_, side) = pair.other.as_ref()?;
    if !direct(pair.position)
        || !direct(decoy.position)
        || pair.position == decoy.position
        || controller::automatic::owner(world, &pair.snapshot.nbt) != Some(origin)
        || controller::automatic::owner(world, &side.nbt) != Some(origin)
        || controller::automatic::owner(world, &decoy.snapshot.nbt) != Some(origin)
        || decoy.storage.family != crate::blocks::Family::Barrel
        || decoy.storage.is_limited()
        || decoy.shared_bank().is_some()
        || decoy.snapshot.incarnation == 0
        || crate::linked_storage::has_marker(&decoy.snapshot.nbt)
        || crate::packing::is_packed_bytes(&decoy.snapshot.nbt)
    {
        return None;
    }

    let offered: Compound = fastnbt::from_bytes(offer.stack).ok()?;
    let item = filters::item_id(&offered)?;
    let info = api.stacks.info(offer.stack)?;
    if info.count != 1 {
        return None;
    }
    let mut other = decoy.inventory()?;
    let data = other.entity_data();
    let Some(fastnbt::Value::List(upgrades)) = data.get("UpgradeItems") else {
        return None;
    };
    let [fastnbt::Value::Compound(filter)] = upgrades.as_slice() else {
        return None;
    };
    let movable = crate::stack_upgrades::movable_slots(
        data,
        crate::upgrade_slots::count(decoy.storage, data),
    )?;
    if movable.iter().flatten().count() != 1
        || filters::item_id(filter) != Some(filters::ADVANCED_FILTER)
        || filter.get("count") != Some(&fastnbt::Value::Int(1))
        || !matches!(filter.get("Slot"), Some(fastnbt::Value::Byte(slot)) if *slot >= 0)
        || !matches!(data.get("locked"), None | Some(fastnbt::Value::Byte(0)))
        || data.contains_key("lockedSlots")
        || crate::locking::is_locked(data)
        || crate::locking::reserves_slots(data)
        || controller::rank(&other, offer.stack, &offered, item) != controller::Route::Any
        || filters::admission(&other, offer.stack, Transfer::Input) != filters::Admission::Filtered
        || other
            .page_stacks(0..other.capacity())?
            .iter()
            .any(Option::is_some)
        || !shulkers::accepts(decoy.storage, offer.stack)
    {
        return None;
    }
    let limit = stack_limit(
        crate::stack_upgrades::base_limit(decoy.storage, data),
        offer.stack,
        info.max_count,
    );
    if !matches!(
        voiding::insert(&mut other, decoy.storage, offer.stack, limit),
        Some(Insertion::Stored(_))
    ) {
        return None;
    }

    let inventory = pair.inventory()?;
    let base_limit = crate::stack_upgrades::base_limit(pair.storage, inventory.entity_data());
    if controller::rank(&inventory, offer.stack, &offered, item) != controller::Route::Any
        || compression::has_projected_stock(world, &inventory, base_limit, offer.stack)
    {
        return None;
    }
    let (trial, slot, remainder) = controller::quote_paired_intrinsic_hopper(
        world,
        &pair,
        &inventory,
        base_limit,
        offer.stack,
    )?;
    if !remainder.is_empty() {
        return None;
    }
    if offer.simulate {
        return Some(1);
    }
    let request = hopper?;
    let committed = persist_inventory(world, &pair, trial, slot, |inventory| {
        pair.commit_with(inventory, |cells| {
            use moddedmc_api::multi_entity_cas::Participant;
            let [primary, secondary] = cells else {
                return false;
            };
            service.compare_at(
                world,
                request.hopper,
                containers::NO_FACE,
                request.hopper_slot,
                request.hopper_state,
                request.expected,
                request.item,
                false,
                &[
                    Participant {
                        position: primary.position,
                        expected: primary.expected,
                        replacement: primary.replacement,
                    },
                    Participant {
                        position: secondary.position,
                        expected: secondary.expected,
                        replacement: secondary.replacement,
                    },
                    Participant {
                        position: origin,
                        expected: &root,
                        replacement: &root.nbt,
                    },
                    Participant {
                        position: decoy.position,
                        expected: &decoy.snapshot,
                        replacement: &decoy.snapshot.nbt,
                    },
                ],
            )
        })
    });
    // Once the exact new route was selected, rejection cannot fund a second
    // candidate or invoke the legacy settlement with these paid images.
    Some(u32::from(committed.unwrap_or(false)))
}

fn controller_insert(offer: Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> u32 {
    if let Some(result) = paired_intrinsic_hopper(&offer, hopper) {
        return result;
    }
    let insert = || {
        let stack: Compound = fastnbt::from_bytes(offer.stack).ok()?;
        let fastnbt::Value::String(id) = stack.get("id")? else {
            return None;
        };
        let info = API.get()?.stacks.info(offer.stack)?;
        if info.count != 1 {
            return None;
        }
        let root = storage_io::root(offer.world, offer.position, offer.state)?;
        let origin = root.0;
        let mut best: Option<(controller::Route, Container, Inventory, Insertion)> = None;
        for container in controller_members(offer.world, Some(root)) {
            if !shulkers::accepts(container.storage, offer.stack) {
                continue;
            }
            let Some(mut inventory) = container.inventory() else {
                continue;
            };
            let admission = filters::admission(&inventory, offer.stack, Transfer::Input);
            if admission == filters::Admission::Refused {
                continue;
            }
            let base_limit =
                crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
            let compressed = compression::has_mode(inventory.entity_data());
            let mut priority = controller::rank(&inventory, offer.stack, &stack, id);
            if compressed
                && priority != controller::Route::ExactStock
                && compression::has_projected_stock(
                    offer.world,
                    &inventory,
                    base_limit,
                    offer.stack,
                )
            {
                priority = controller::Route::ExactStock;
            }
            let intrinsic =
                if priority == controller::Route::Any && controller::is_controller(offer.state) {
                    controller::quote_intrinsic(
                        offer.world,
                        &container,
                        &inventory,
                        base_limit,
                        offer.stack,
                    )
                    .filter(|(_, _, remainder)| remainder.is_empty())
                } else {
                    None
                };
            if intrinsic.is_some() {
                priority = controller::Route::IntrinsicFilter;
            }
            if priority == controller::Route::Any && admission == filters::Admission::Filtered {
                if !controller::has_empty_slot(&inventory) {
                    continue;
                }
                priority = controller::Route::InputFilter;
            }
            if best.as_ref().is_some_and(|(chosen, current, ..)| {
                priority.sort_key(origin, container.position)
                    >= chosen.sort_key(origin, current.position)
            }) {
                continue;
            }
            let limit = stack_limit(base_limit, offer.stack, info.max_count);
            let insertion = match priority {
                controller::Route::IntrinsicFilter => {
                    let (trial, slot, _) = intrinsic?;
                    inventory = trial;
                    Some(Insertion::Stored(slot))
                }
                _ if compressed && voiding::installed(&inventory) => compression::insert_processed(
                    offer.world,
                    container.storage,
                    &mut inventory,
                    offer.stack,
                ),
                _ if compressed => {
                    compression::quote_offer(offer.world, &mut inventory, base_limit, offer.stack)
                        .map(|(slot, _)| Insertion::Stored(slot))
                        .or_else(|| {
                            compression::insert_ordinary(&mut inventory, offer.stack, limit)
                                .map(Insertion::Stored)
                        })
                }
                controller::Route::ExactMemory | controller::Route::ItemMemory => {
                    crate::memory::preferred_slot(
                        &inventory,
                        &stack,
                        priority == controller::Route::ExactMemory,
                    )
                    .and_then(|slot| {
                        let (remaining, stored) = voiding::insert_slot(
                            &mut inventory,
                            container.storage,
                            slot,
                            offer.stack,
                            limit,
                            false,
                        )?;
                        (remaining == 0).then_some(if stored {
                            Insertion::Stored(slot)
                        } else {
                            Insertion::Voided
                        })
                    })
                }
                _ => voiding::insert(&mut inventory, container.storage, offer.stack, limit),
            };
            let Some(insertion) = insertion else { continue };
            if compressed
                && matches!(insertion, Insertion::Voided)
                && container.shared_bank_id().is_some()
                && controller_void_guard(&offer, &container, hopper).is_none()
            {
                continue;
            }
            if offer.simulate {
                return Some(());
            }
            best = Some((priority, container, inventory, insertion));
            if priority == controller::Route::ExactStock {
                break;
            }
        }
        let (_, container, inventory, insertion) = best?;
        persist_controller_insert(&offer, &container, inventory, insertion, hopper)?.then_some(())
    };
    u32::from(insert().is_some())
}

fn controller_void_guard(
    offer: &Offer<'_>,
    container: &Container,
    hopper: Option<&HopperTransfer<'_>>,
) -> Option<EntitySnapshot> {
    let native = hopper.map_or(offer.simulate, |request| {
        request.position == offer.position
            && request.state == offer.state
            && request.output_slot.is_none()
    });
    // Only the actual touched Controller and its immediately attached
    // single member are witnessed. Ports and indirect routes retain refusal.
    if !native
        || !controller::is_controller(offer.state)
        || container.other.is_some()
        || !(0..6).any(|face| controller::relative(offer.position, face) == container.position)
        || controller::automatic::owner(offer.world, &container.snapshot.nbt)
            != Some(offer.position)
    {
        return None;
    }
    containers::require_guarded_archive_debit().ok()?;
    let snapshot = offer.world.entity_snapshot(offer.position)?;
    (snapshot.state == offer.state).then_some(snapshot)
}

fn persist_controller_insert(
    offer: &Offer<'_>,
    container: &Container,
    inventory: Inventory,
    insertion: Insertion,
    hopper: Option<&HopperTransfer<'_>>,
) -> Option<bool> {
    if matches!(insertion, Insertion::Voided)
        && compression::has_mode(inventory.entity_data())
        && let Some(bank) = container.shared_bank()
    {
        let request = hopper?;
        let witness = controller_void_guard(offer, container, Some(request))?;
        return persist_inventory(offer.world, container, inventory, insertion.slot(), |_| {
            bank.commit_routed_native_debit(
                offer.world,
                container,
                (offer.position, &witness),
                request.into(),
            )
        });
    }
    persist_insert(
        offer.world,
        container,
        inventory,
        insertion,
        offer.stack,
        hopper,
    )
}

fn direct_member(container: &Container, request: &HopperTransfer<'_>) -> bool {
    !is_routed(request.state)
        && container.state_at(request.position) == Some(request.state)
        && request.output_slot.is_none()
}

fn admit_direct_void(
    container: &Container,
    insertion: Insertion,
    simulate: bool,
    hopper: Option<&HopperTransfer<'_>>,
) -> bool {
    // Native Hoppers preflight the receiver with no donor descriptor before
    // invoking its hooked transfer. A quote is read-only: any actual debit
    // must still carry the exact direct-member transfer and saved bank witness.
    !matches!(insertion, Insertion::Voided)
        || container.shared_bank().is_none()
        || (hopper.map_or(simulate, |request| direct_member(container, request))
            && containers::require_guarded_archive_debit().is_ok())
}

fn persist_insert(
    world: World<'_>,
    container: &Container,
    mut inventory: Inventory,
    insertion: Insertion,
    incoming: &[u8],
    hopper: Option<&HopperTransfer<'_>>,
) -> Option<bool> {
    let refresh = match insertion {
        Insertion::Stored(_) => {
            crate::compacting::on_insert(world, container.storage, &mut inventory, incoming, false)
        }
        Insertion::Voided => true,
    };
    let saved = persist(
        world,
        container,
        inventory,
        insertion.slot(),
        hopper,
        matches!(insertion, Insertion::Voided),
    )?;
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
    hopper: Option<&HopperTransfer<'_>>,
    voided: bool,
) -> Option<bool> {
    persist_inventory(world, container, inventory, slot, |inventory| {
        compare_transfer(world, container, inventory, hopper, voided)
    })
}

fn compare_transfer(
    world: World<'_>,
    container: &Container,
    inventory: Inventory,
    hopper: Option<&HopperTransfer<'_>>,
    voided: bool,
) -> bool {
    let Some(request) = hopper else {
        return container.commit(world, inventory);
    };
    if let Some(bank) = container.shared_bank() {
        if voided {
            return direct_member(container, request)
                && bank.commit_native_debit(world, container, request.into());
        }
        return container.commit_shared_native(world, inventory, request.into());
    }
    let api = if voided {
        containers::require_guarded_item_debit()
    } else {
        containers::require_ticking_mixed_item_transfer()
    };
    container.commit_with(inventory, |cells| {
        api.is_ok_and(|transfer| {
            transfer.compare_at(
                world,
                request.hopper,
                containers::NO_FACE,
                request.hopper_slot,
                request.hopper_state,
                request.expected,
                request.item,
                request.output_slot.is_some(),
                cells,
            )
        })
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
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
        !container.storage.is_limited(),
        slot,
    )?;
    let view = container.view(page);
    let projection_world =
        (!view.compression || compression_menu_open(world, view)).then_some(world);
    let stacks = view.menu_stacks(projection_world, page, &inventory)?;
    let before = view.menu_stacks(projection_world, page, &container.inventory()?)?;
    let ok = refresh_page(
        world,
        view,
        page,
        &stacks,
        Recovery::Before(&before),
        || commit(inventory),
    )?;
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
    let upgrade_slots = crate::upgrade_slots::count(storage, inventory.entity_data());
    let page = Page::containing(
        inventory.capacity(),
        upgrade_slots,
        !storage.is_limited(),
        slot,
    )?;
    let compression = compression::blocks_fallback(&snapshot.nbt);
    let view = View {
        position: pos,
        incarnation: snapshot.incarnation,
        partner: 0,
        page: page.index,
        kind: crate::upgrade_limits::Kind::of(storage),
        upgrade_start: page.item_count() as u8,
        upgrade_slots: upgrade_slots as u8,
        primary_slots: inventory.capacity() as u16,
        secondary_slots: 0,
        compression,
        compression_mask: if compression {
            compression::page_mask(inventory.entity_data(), page.range())
        } else {
            0
        },
        base_limit: crate::stack_upgrades::base_limit(storage, inventory.entity_data()),
    };
    let projection_world =
        (!view.compression || compression_menu_open(world, view)).then_some(world);
    let stacks = view.menu_stacks(projection_world, page, &inventory)?;
    let saved = inventory.encode()?;
    // Refresh the live menu under the same lock used for player clicks.
    let before = view.menu_stacks(
        projection_world,
        page,
        &Inventory::read_storage(&snapshot.nbt, storage)?,
    )?;
    let ok = refresh_page(
        world,
        view,
        page,
        &stacks,
        Recovery::Before(&before),
        || commit(&saved),
    )?;
    if ok {
        world.update_comparator_output(pos);
        if storage.is_limited() {
            crate::limited_visual::changed(world, pos);
        }
    }
    Some(ok)
}

fn compression_menu_open(world: World<'_>, view: View) -> bool {
    API.get()
        .zip(MENU.get())
        .is_some_and(|(api, &menu)| api.menus.is_open(world, menu, view.menu_id()))
}

#[derive(Clone, Copy)]
pub(crate) enum Recovery<'a> {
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
    let limits = view.limits(page);
    Some(match recovery {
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
    })
}
