//! Settle an Importer's native source slot together with the receiving disk.

use moddedmc_api::{content::UNLOADED_STATE, multi_entity_cas::Participant};

use crate::{
    Runtime, Stack,
    mixed_export::native_stack,
    regulator,
    storage_policy::Target,
    transfer::{self, Endpoint, External, Live, Port, Provider},
};

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";

pub(crate) fn import(
    api: Runtime,
    io: &mut Live<'_>,
    source: Endpoint,
    external: &[(Endpoint, External)],
    digital: &[Target],
    port: &Port,
) -> Option<(Stack, u32)> {
    let world = io.world;
    let container = api.containers.at(world, source.pos, source.face)?;
    let slots = container.slots().filter(|&count| count <= 256)?;
    let destinations = transfer::providers(external, digital, true);
    for slot in 0..slots {
        let Some((item, quota)) = slot_offer(io, source, &container, port, slot) else {
            continue;
        };
        let mut moved = 0;
        for destination in &destinations {
            let remaining = quota - moved;
            if remaining == 0 {
                break;
            }
            moved += match destination {
                Provider::Physical(target, policy) if policy.can_insert && policy.allows(&item) => {
                    transfer::move_to(io, source, slot, *target, &item, remaining)
                }
                Provider::Digital(target) => into_disk(
                    api, io.world, &container, source, slot, &item, remaining, target,
                )
                .unwrap_or(0),
                _ => 0,
            };
        }
        if moved > 0 {
            return Some((item, moved));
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
    let transferred = native_stack(item, change.accepted)?;
    api.mixed_item
        .compare(
            source,
            slot,
            state,
            &preimage,
            &transferred,
            false,
            &[Participant {
                position: target.site,
                expected: &before,
                replacement: &replacement,
            }],
        )
        .then_some(change.accepted)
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
/// the exact native slot debit and every changed task image together. `None`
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
            continue;
        };
        let plan =
            crate::fluid_processing::ResourceReceipts::plan(io.world, net, key, offered.count);
        let claimed = offered.count - plan.unclaimed();
        if claimed == 0 {
            continue;
        }
        let Some(cells) = plan.finish(0, MAX_MULTI_ENTITY_CAS_PARTICIPANTS) else {
            return Some(false);
        };
        let Some(raw) = native_stack(&item, claimed) else {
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
                && api
                    .mixed_item
                    .compare(&container, slot, state, &preimage, &raw, false, &edits),
        );
    }
    None
}
