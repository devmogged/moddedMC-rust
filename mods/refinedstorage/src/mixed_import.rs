//! Settle an Importer's native source slot together with the receiving disk.
use std::cmp::Reverse;

use moddedmc_api::{content::UNLOADED_STATE, multi_entity_cas::Participant};

use crate::{
    Runtime, Stack,
    mixed_export::native_stack,
    regulator,
    storage_policy::Target,
    transfer::{self, Endpoint, External, Live, Port},
};

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";

enum Destination<'a> {
    Physical(Endpoint, &'a External),
    Digital(&'a Target),
}

impl Destination<'_> {
    fn priority(&self) -> i32 {
        match self {
            Self::Physical(_, policy) => policy.priority,
            Self::Digital(target) => target.policy.insert_priority,
        }
    }
}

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
    let mut destinations: Vec<_> = digital
        .iter()
        .map(Destination::Digital)
        .chain(
            external
                .iter()
                .map(|(at, policy)| Destination::Physical(*at, policy)),
        )
        .collect();
    destinations.sort_by_key(|destination| Reverse(destination.priority()));
    for slot in 0..slots {
        let Some(item) = container
            .stack(slot)
            .as_deref()
            .and_then(Stack::parse)
            .filter(|item| port.allows(item))
        else {
            continue;
        };
        let desired = regulator::desired(&port.upgrades, &item);
        let mut quota = port.rate().min(item.count);
        if desired > 0 {
            let Some(current) = transfer::exact_amount(io, source, &item) else {
                continue;
            };
            quota = quota.min(u32::try_from(current.saturating_sub(desired)).unwrap_or(u32::MAX));
        }
        let mut moved = 0;
        for destination in &destinations {
            let remaining = quota - moved;
            if remaining == 0 {
                break;
            }
            moved += match destination {
                Destination::Physical(target, policy)
                    if policy.can_insert && policy.allows(&item) =>
                {
                    transfer::move_to(io, source, slot, *target, &item, remaining)
                }
                Destination::Digital(target) => into_disk(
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
    let (before, replacement, change) =
        target.prepare_move_as(world, item, offered.count, true, Some(ACTOR))?;
    let transferred = native_stack(item, change.accepted)?;
    api.mixed_item
        .compare(
            source,
            slot,
            state[0],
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
