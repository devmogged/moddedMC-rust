//! Settle an Importer's source together with a receiving disk or processing task.

use moddedmc_api::{
    containers::{self, Container},
    content::{UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};

use crate::{
    Runtime, Stack,
    item_exchange::ExternalSlots,
    mixed_export::native_stack,
    regulator,
    storage_policy::Target,
    transfer::{self, Endpoint, Live, MachineProvider, Port, Provider},
};

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";

pub(crate) fn import(
    api: Runtime,
    io: &mut Live<'_>,
    source: Endpoint,
    destinations: &[MachineProvider<'_>],
    port: &Port,
) -> Option<(Stack, u32)> {
    let world = io.world;
    let container = api.containers.at(world, source.pos, source.face)?;
    let slots = container.slots().filter(|&count| count <= 256)?;
    let native = if destinations.iter().any(|target| target.link.is_some()) {
        ExternalSlots::open_readonly(api, world, source)
    } else {
        None
    };
    for slot in 0..slots {
        let Some((item, quota)) = slot_offer(io, source, &container, port, slot) else {
            continue;
        };
        let mut moved = 0;
        let mut local = 0;
        for destination in destinations {
            let remaining = quota - moved;
            if remaining == 0 {
                break;
            }
            let accepted = match (&destination.provider, destination.link) {
                (Provider::Digital(target), Some(link)) => native
                    .as_ref()
                    .and_then(|native| {
                        native.move_linked(
                            api,
                            (link, target),
                            slot,
                            (&item, remaining),
                            true,
                            ACTOR,
                        )
                    })
                    .unwrap_or(0),
                (
                    Provider::Physical(target, policy),
                    Some(crate::bridge::MachineLink::Outbound(link)),
                ) => {
                    // The selected ordinary foreign receiver is not a local
                    // coordinate alias. A failed exact quote stops this turn.
                    if remaining != 1 {
                        return None;
                    }
                    native.as_ref()?.move_registered_import(
                        api,
                        (link, *target, policy.insert_priority),
                        (slot, &item),
                    )?
                }
                (Provider::Physical(_, _), Some(_)) => return None,
                (Provider::Physical(target, policy), None)
                    if policy.can_insert && policy.allows(&item) =>
                {
                    transfer::move_to(io, source, slot, *target, &item, remaining)
                }
                (Provider::Digital(target), None) => into_disk(
                    api, io.world, &container, source, slot, &item, remaining, target,
                )
                .unwrap_or(0),
                _ => 0,
            };
            moved += accepted;
            if destination.link.is_none() {
                local += accepted;
            }
        }
        if moved > 0 {
            // Local processing jobs cannot claim credit published in another world.
            return Some((item, local));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn into_disk(
    api: Runtime,
    world: moddedmc_api::content::World<'_>,
    source: &moddedmc_api::containers::Container<'_>,
    location: Endpoint,
    slot: u32,
    item: &Stack,
    quota: u32,
    target: &Target,
) -> Option<u32> {
    let (state, preimage, offered) = quote_source(world, source, location, slot, item, quota)?;
    let (before, replacement, change) =
        target.prepare_move_as(world, item, offered.count, true, Some(ACTOR))?;
    settle_source(
        api,
        world,
        source,
        location,
        (slot, state, &preimage),
        item,
        change.accepted,
        &[Participant {
            position: target.site,
            expected: &before,
            replacement: &replacement,
        }],
    )
    .then_some(change.accepted)
}

/// Registered machines and vanilla inventories have different transaction
/// surfaces. Pair the owner's pure source edit with the receipt instead of
/// running its live extraction before the destination has been paid.
#[allow(clippy::too_many_arguments)]
fn settle_source(
    api: Runtime,
    world: World<'_>,
    source: &Container<'_>,
    location: Endpoint,
    (slot, state, preimage): (u32, u32, &[u8]),
    item: &Stack,
    amount: u32,
    receivers: &[Participant<'_>],
) -> bool {
    let Some(before) = world.entity_snapshot(location.pos) else {
        return native_stack(item, amount).is_some_and(|moved| {
            api.mixed_item
                .compare(source, slot, state, preimage, &moved, false, receivers)
        });
    };
    let try_registered = || {
        if before.state != state || receivers.iter().any(|edit| edit.position == location.pos) {
            return None;
        }
        let quoted = Stack::parse(preimage)?;
        let current = Stack::parse(&source.stack(slot)?)?;
        if current.count != quoted.count || !current.same_item(&quoted) {
            return None;
        }
        let plan = containers::require_item_plans().ok()?.extract(
            source,
            &before,
            slot,
            u8::try_from(amount).ok()?,
        )?;
        let moved = Stack::parse(&plan.stack)?;
        if moved.count != amount
            || !moved.same_item(item)
            || !crate::item_exchange::changed_image(&before.nbt, &plan.entity)
        {
            return None;
        }
        let edits: Vec<_> = receivers
            .iter()
            .map(|edit| Participant {
                position: edit.position,
                expected: edit.expected,
                replacement: edit.replacement,
            })
            .chain(std::iter::once(Participant {
                position: location.pos,
                expected: &before,
                replacement: &plan.entity,
            }))
            .collect();
        api.multi_entity_cas.compare(world, &edits).then_some(())
    };
    if try_registered().is_none() {
        return false;
    }
    world.update_comparator_output(location.pos);
    true
}

fn slot_offer(
    io: &mut Live<'_>,
    origin: Endpoint,
    container: &moddedmc_api::containers::Container<'_>,
    port: &Port,
    slot: u32,
) -> Option<(Stack, u32)> {
    let item = Stack::parse(&container.stack(slot)?)?;
    if !port.allows(&item) {
        return None;
    }
    let desired = regulator::desired(&port.upgrades, &item);
    let mut quota = port.rate().min(item.count);
    if desired > 0 {
        let current = transfer::exact_amount(io, origin, &item)?;
        quota = quota.min(u32::try_from(current.saturating_sub(desired)).unwrap_or(u32::MAX));
    }
    (quota > 0).then_some((item, quota))
}

fn quote_source(
    world: moddedmc_api::content::World<'_>,
    source: &moddedmc_api::containers::Container<'_>,
    location: Endpoint,
    slot: u32,
    item: &Stack,
    quota: u32,
) -> Option<(u32, Vec<u8>, Stack)> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[location.pos], &mut state) || state[0] == UNLOADED_STATE {
        return None;
    }
    let preimage = source.stack(slot)?;
    let current = Stack::parse(&preimage)?;
    if !current.same_item(item) {
        return None;
    }
    let offered = Stack::parse(&source.extract(slot, quota.min(current.count), true)?)?;
    if !offered.same_item(item) || offered.count > quota {
        return None;
    }
    (offered.count > 0).then_some((state[0], preimage, offered))
}

/// A dispatched child owns its output ahead of ordinary disk capacity. Apply
/// the exact source debit and every changed task image together. `None`
/// means no typed claim; a refused comparison is retried next tick, never paid
/// a second time through the ordinary storage fallback.
pub(crate) fn typed_child_output(
    api: Runtime,
    io: &mut Live<'_>,
    origin: Endpoint,
    port: &Port,
    net: &crate::network::Network,
    waiting: &crate::Waiting,
) -> Option<bool> {
    use crate::autocrafting::Resource;
    use moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
    let wanted = waiting.typed_child_items();
    if wanted.is_empty() {
        return None;
    }
    let container = api.containers.at(io.world, origin.pos, origin.face)?;
    let slots = container.slots().filter(|&n| n <= 256)?;
    let mut refused = false;
    for slot in 0..slots {
        let Some((item, quota)) = slot_offer(io, origin, &container, port, slot) else {
            continue;
        };
        let key = Resource::Item(item.clone());
        if !wanted
            .get(item.id.as_str())
            .is_some_and(|candidates| candidates.contains(&&key))
        {
            continue;
        }
        let Some((state, preimage, offered)) =
            quote_source(io.world, &container, origin, slot, &item, quota)
        else {
            // A real matching guarded child is not an invitation to let an
            // unverified legacy callback pay the same receipt instead.
            refused |= waiting.guarded_output(&key, false);
            continue;
        };
        let plan =
            crate::fluid_processing::ResourceReceipts::plan(io.world, net, key, offered.count);
        let claimed = offered.count - plan.unclaimed();
        if claimed == 0 {
            continue;
        }
        let source_edit = usize::from(io.world.entity_snapshot(origin.pos).is_some());
        let Some(cells) = plan.finish(0, MAX_MULTI_ENTITY_CAS_PARTICIPANTS - source_edit) else {
            return Some(false);
        };
        let edits: Vec<_> = cells
            .iter()
            .map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            })
            .collect();
        return Some(
            !edits.is_empty()
                && settle_source(
                    api,
                    io.world,
                    &container,
                    origin,
                    (slot, state, &preimage),
                    &item,
                    claimed,
                    &edits,
                ),
        );
    }
    refused.then_some(false)
}

/// Local owned-digital root receipt for a previously admitted item Processing
/// job. The caller uses this only with no external or linked destinations,
/// preserving the actual configured order. The exact donor, accepted bank
/// transaction and all paid root receipts share the existing journal.
pub(crate) fn guarded_root_output(
    api: Runtime,
    io: &mut Live<'_>,
    origin: Endpoint,
    port: &Port,
    net: &crate::network::Network,
    destinations: &[MachineProvider<'_>],
    waiting: &crate::Waiting,
) -> Option<bool> {
    use crate::{autocrafting::Resource, fluid_processing::ResourceReceipts};
    use moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;

    let container = api.containers.at(io.world, origin.pos, origin.face)?;
    let slots = container.slots().filter(|&count| count <= 256)?;
    let mut refused = false;
    for slot in 0..slots {
        let Some((item, quota)) = slot_offer(io, origin, &container, port, slot) else {
            continue;
        };
        let key = Resource::Item(item.clone());
        if !waiting.guarded_output(&key, true) {
            continue;
        }
        refused = true;
        let Some((state, preimage, offered)) =
            quote_source(io.world, &container, origin, slot, &item, quota)
        else {
            continue;
        };
        for destination in destinations {
            let (Provider::Digital(target), None) = (&destination.provider, destination.link)
            else {
                return Some(false);
            };
            let Some((before, replacement, change)) =
                target.prepare_move_as(io.world, &item, offered.count, true, Some(ACTOR))
            else {
                continue;
            };
            if change.accepted == 0 {
                continue;
            }
            // The ordinary item's released RootStorage after-insert receives
            // accepted, not retained. A configured Void may accept more than
            // it stores, unlike the Empty-mode dispatch or refund contract.
            let source_edit = usize::from(io.world.entity_snapshot(origin.pos).is_some());
            let receipts =
                ResourceReceipts::accepted_item_root(io.world, net, key.clone(), change.accepted);
            let Some(cells) = receipts.finish(
                change.accepted,
                MAX_MULTI_ENTITY_CAS_PARTICIPANTS - source_edit - 1,
            ) else {
                return Some(false);
            };
            if cells.is_empty() || cells.iter().any(|cell| cell.site == target.site) {
                return Some(false);
            }
            let edits: Vec<_> = std::iter::once(Participant {
                position: target.site,
                expected: &before,
                replacement: &replacement,
            })
            .chain(cells.iter().map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            }))
            .collect();
            // Never try another target after an actual exact compare refusal.
            return Some(settle_source(
                api,
                io.world,
                &container,
                origin,
                (slot, state, &preimage),
                &item,
                change.accepted,
                &edits,
            ));
        }
    }
    refused.then_some(false)
}
