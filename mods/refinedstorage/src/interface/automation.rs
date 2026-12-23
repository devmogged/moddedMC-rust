//! Only the nine real export slots are visible to automation.
use super::{Entry, FILTER_SLOTS, ID, Interface};
use crate::{RUNTIME, Stack, mixed_export::native_stack, settings};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, containers,
    content::World,
    item_input::{self, HopperTransfer, OutputQuery, SparseOutput, Take},
    multi_entity_cas::Participant,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::services::require_host()?;
    let input = item_input::require()?;
    input.require_hopper_transfer()?;
    input.require_sparse_output()?;
    input.require_stack_access()?;
    containers::require_ticking_mixed_item_transfer()?;
    containers::require_journaled_insert()?;
    containers::require_journaled_extract()?;
    containers::require_item_plans()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    super::fluids::register(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    let input = item_input::require().map_err(missing)?;
    input.register(reg, &[ID], |offer| {
        edit(
            offer.world,
            offer.position,
            offer.state,
            offer.simulate,
            None,
            |state| state.insert(None, offer.stack),
        )
        .unwrap_or(0)
    })?;
    let ports = &crate::release_machine_owners::INTERFACE_ITEM_PORTS;
    input.register_sparse_output(
        reg,
        ports,
        SparseOutput {
            dense_slots: FILTER_SLOTS as u32,
            take,
            candidates,
            page,
            limit,
        },
    )?;
    input.register_hopper_transfer(reg, &[ID], hopper)?;
    input.register_hopper_entity_output(reg, &[ID], |request| {
        if request.committed {
            super::menu::queue(request.world, request.position);
            return None;
        }
        let mut state = Interface::from_nbt(request.saved)?;
        state.extract(request.slot, 1, Some(request.item))?;
        state.replacement(request.saved)
    })?;
    input.register_stack_access(
        reg,
        ID,
        |q, slot, bytes, simulate| {
            edit(q.world, q.position, q.state, simulate, None, |state| {
                state.insert(slot, bytes)
            })
            .unwrap_or(0)
        },
        |q, slot, amount, simulate| {
            edit(q.world, q.position, q.state, simulate, None, |state| {
                state.extract(slot, amount, None)
            })
        },
    )?;
    containers::require_journaled_insert()
        .map_err(missing)?
        .register(reg, &[ID], plan_insert)?;
    containers::require_journaled_extract()
        .map_err(missing)?
        .register(reg, &[ID], plan_extract)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    if let Some(state) = settings::load::<Interface>(query.world, query.position) {
        for (slot, entry) in state.stock.iter().enumerate() {
            if matches!(entry, Some(Entry::Item(_))) {
                emit(slot as u32);
            }
        }
    }
}

impl Interface {
    /// Fabric's external sink inserts every input in one transaction. Work
    /// on a single shared item/fluid stock image; a rejected input discards it.
    pub(crate) fn plan_processing_batch(
        raw: &[u8],
        resources: &[(crate::autocrafting::Resource, u64)],
    ) -> Option<Vec<u8>> {
        let mut state = Self::from_nbt(raw)?;
        if resources.is_empty() {
            return None;
        }
        for (resource, amount) in resources {
            let amount = u32::try_from(*amount).ok().filter(|amount| *amount > 0)?;
            let accepted = match resource {
                crate::autocrafting::Resource::Item(item) => {
                    state.insert_items(None, item, amount)?
                }
                crate::autocrafting::Resource::Fluid(fluid) => {
                    state.move_fluid(fluid, amount, true)
                }
            };
            if accepted != amount {
                return None;
            }
        }
        state.replacement(raw)
    }

    fn insert(&mut self, only: Option<u32>, raw: &[u8]) -> Option<u32> {
        let stack = Stack::parse(raw)?;
        self.insert_items(only, &stack, stack.count)
    }

    fn insert_items(&mut self, only: Option<u32>, stack: &Stack, amount: u32) -> Option<u32> {
        let limit = RUNTIME.get()?.stacks.info(&stack.raw)?.max_count;
        let mut left = amount;
        for (index, slot) in self.stock.iter_mut().enumerate() {
            if only.is_some_and(|n| n as usize != index) {
                continue;
            }
            let current = match slot {
                None => 0,
                Some(Entry::Item(item)) if item.same_item(stack) => item.count,
                _ => continue,
            };
            let moved = left.min(limit.saturating_sub(current));
            if moved == 0 {
                continue;
            }
            *slot = Some(Entry::Item(Stack::parse(
                &stack.with_count(current + moved)?,
            )?));
            left -= moved;
            if left == 0 {
                break;
            }
        }
        (left < amount).then_some(amount - left)
    }

    fn extract(&mut self, index: u32, amount: u32, expected: Option<&[u8]>) -> Option<Vec<u8>> {
        let slot = self.stock.get_mut(index as usize)?;
        let Entry::Item(item) = slot.as_ref()? else {
            return None;
        };
        let moved = item.count.min(amount);
        if let Some(bytes) = expected {
            let sample = Stack::parse(bytes)?;
            if !sample.same_item(item) || sample.count != moved {
                return None;
            }
        }
        let output = native_stack(item, moved)?;
        *slot = if moved == item.count {
            None
        } else {
            Some(Entry::Item(Stack::parse(
                &item.with_count(item.count - moved)?,
            )?))
        };
        Some(output)
    }
}

// The host deliberately exposes only other mods' containers to item_input.
// An External Storage facing our own Interface works directly on its saved image.
impl crate::storage_policy::Cell for Interface {
    fn has_items(&self) -> bool {
        true
    }
    fn change(&mut self, item: &Stack, amount: u32, insert: bool, _: Option<(&str, u64)>) -> u32 {
        if insert {
            return self.insert_items(None, item, amount).unwrap_or(0);
        }
        let mut left = amount;
        for slot in &mut self.stock {
            if left == 0 {
                break;
            }
            let Some(Entry::Item(stock)) = slot else {
                continue;
            };
            if !stock.same_item(item) {
                continue;
            }
            let moved = left.min(stock.count);
            if moved == stock.count {
                *slot = None;
            } else if let Some(rest) = stock
                .with_count(stock.count - moved)
                .and_then(|raw| Stack::parse(&raw))
            {
                *stock = rest;
            } else {
                break;
            }
            left -= moved;
        }
        amount - left
    }
}

fn edit<T>(
    world: World<'_>,
    position: Pos,
    state: u32,
    simulate: bool,
    hopper: Option<&HopperTransfer<'_>>,
    f: impl FnOnce(&mut Interface) -> Option<T>,
) -> Option<T> {
    let before = world.entity_snapshot(position)?;
    if before.state != state {
        return None;
    }
    let mut config = Interface::from_nbt(&before.nbt)?;
    let moved = f(&mut config)?;
    if simulate {
        return Some(moved);
    }
    let after = config.replacement(&before.nbt)?;
    let committed = if let Some(request) = hopper {
        containers::require_ticking_mixed_item_transfer()
            .ok()?
            .compare_at(
                world,
                request.hopper,
                containers::NO_FACE,
                request.hopper_slot,
                request.hopper_state,
                request.expected,
                request.item,
                request.output_slot.is_some(),
                &[Participant {
                    position,
                    expected: &before,
                    replacement: &after,
                }],
            )
    } else {
        world.compare_entity(position, &before, &after)
    };
    if committed {
        super::menu::queue(world, position);
    }
    committed.then_some(moved)
}

fn take(take: Take<'_>) -> Option<Vec<u8>> {
    edit(
        take.world,
        take.position,
        take.state,
        take.expected.is_none(),
        None,
        |state| state.extract(take.slot, 1, take.expected),
    )
}

fn plan_insert(plan: containers::InsertPlan<'_>) -> Option<Vec<u8>> {
    let mut state = Interface::from_nbt(plan.entity)?;
    if Stack::parse(plan.stack)?.count != 1 || state.insert(None, plan.stack)? != 1 {
        return None;
    }
    state.replacement(plan.entity)
}

fn plan_extract(plan: containers::ExtractPlan<'_>) -> Option<containers::ExtractedItem> {
    let mut state = Interface::from_nbt(plan.entity)?;
    let stack = state.extract(plan.slot, 1, None)?;
    Some(containers::ExtractedItem {
        entity: state.replacement(plan.entity)?,
        stack,
    })
}

fn hopper(request: HopperTransfer<'_>) -> bool {
    edit(
        request.world,
        request.position,
        request.state,
        false,
        Some(&request),
        |state| {
            if let Some(slot) = request.output_slot {
                state.extract(slot, 1, Some(request.item))?;
            } else if state.insert(None, request.item)? != 1 {
                return None;
            }
            Some(())
        },
    )
    .is_some()
}

fn page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let state = settings::load::<Interface>(query.world, query.position)?;
    for (slot, entry) in state
        .stock
        .iter()
        .enumerate()
        .skip(start as usize)
        .take(max as usize)
    {
        if let Some(Entry::Item(item)) = entry {
            emit(slot as u32, &native_stack(item, item.count)?);
        }
    }
    Some(FILTER_SLOTS as u32)
}

fn limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    let Some(state) = settings::load::<Interface>(query.world, query.position) else {
        return 0;
    };
    match state.stock.get(slot as usize) {
        Some(Some(Entry::Item(item))) => RUNTIME
            .get()
            .and_then(|api| api.stacks.info(&item.raw))
            .map_or(0, |info| info.max_count),
        Some(None) => 64,
        _ => 0,
    }
}
