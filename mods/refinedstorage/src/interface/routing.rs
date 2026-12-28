//! Publish both ends of every move together, including external container transfers.
use super::{Entry, FILTER_SLOTS, Interface, Move};
use crate::{
    Runtime,
    item_exchange::ExternalSlots,
    network::Network,
    request,
    storage_policy::{self, Target},
    transfer::{self, Endpoint, External},
};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
    services::fluid_handlers,
};
use std::cmp::Reverse;

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.iface.InterfaceNetworkNode";

enum Route<'a> {
    Digital(&'a Target),
    External(Endpoint, &'a External),
}

fn routes<'a>(
    targets: &'a [Target],
    external: &'a [(Endpoint, External)],
    insert: bool,
) -> Vec<Route<'a>> {
    let mut routes: Vec<_> = targets
        .iter()
        .map(Route::Digital)
        .chain(
            external
                .iter()
                .filter(|(_, policy)| {
                    if insert {
                        policy.can_insert
                    } else {
                        policy.can_extract
                    }
                })
                .map(|(endpoint, policy)| Route::External(*endpoint, policy)),
        )
        .collect();
    routes.sort_by_key(|route| {
        Reverse(match route {
            Route::Digital(t) if insert => t.policy.insert_priority,
            Route::Digital(t) => t.policy.extract_priority,
            Route::External(_, policy) => policy.priority(insert),
        })
    });
    routes
}

struct Exchange<'w> {
    api: Runtime,
    world: World<'w>,
    site: Pos,
    before: EntitySnapshot,
    state: Interface,
}

impl Exchange<'_> {
    /// A rejected preimage aborts this tick. Never try the next storage using stale stock.
    fn publish(
        &mut self,
        delta: &Move,
        resource: &Entry,
        amount: u64,
        commit: impl FnOnce(Participant<'_>) -> bool,
    ) -> Option<()> {
        delta.apply(&mut self.state, resource, amount)?;
        let bytes = self.state.replacement(&self.before.nbt)?;
        if !commit(Participant {
            position: self.site,
            expected: &self.before,
            replacement: &bytes,
        }) {
            return None;
        }
        self.before.nbt = bytes;
        super::menu::queue(self.world, self.site);
        Some(())
    }

    fn digital(&mut self, delta: &Move, target: &Target) -> Option<bool> {
        let api = self.api;
        let world = self.world;
        let actual = if delta.fuzzy {
            match &delta.resource {
                Entry::Item(_) => target
                    .records(world)?
                    .into_iter()
                    .map(|record| Entry::Item(record.sample))
                    .find(|s| delta.resource.matches(s, true)),
                Entry::Fluid(_) => target
                    .fluid_records(world)?
                    .into_iter()
                    .map(Entry::Fluid)
                    .find(|s| delta.resource.matches(s, true)),
            }
        } else {
            Some(delta.resource.clone())
        };
        let Some(actual) = actual else {
            return Some(false);
        };
        let edit = match &actual {
            Entry::Item(item) => target
                .prepare_move_as(
                    world,
                    item,
                    u32::try_from(delta.amount).ok()?,
                    delta.insert,
                    Some(ACTOR),
                )
                .map(|(before, after, moved)| (before, after, u64::from(moved.accepted))),
            Entry::Fluid(fluid) => target
                .prepare_fluid_move_as(
                    world,
                    &fluid.resource,
                    delta.amount,
                    delta.insert,
                    Some(ACTOR),
                )
                .map(|(before, after, (accepted, _))| (before, after, accepted)),
        };
        let Some((expected, replacement, amount)) = edit else {
            return Some(false);
        };
        self.publish(delta, &actual, amount, |participant| {
            api.multi_entity_cas.compare(
                world,
                &[
                    participant,
                    Participant {
                        position: target.site,
                        expected: &expected,
                        replacement: &replacement,
                    },
                ],
            )
        })?;
        Some(true)
    }

    fn external(&mut self, delta: &Move, endpoint: Endpoint, policy: &External) -> Option<bool> {
        let api = self.api;
        let world = self.world;
        if endpoint.pos == self.site {
            return Some(false);
        }
        if let Entry::Fluid(fluid) = &delta.resource {
            let mut state = [UNLOADED_STATE];
            if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
                return Some(false);
            }
            let resource = &fluid.resource;
            if !resource.components.is_empty() || !policy.permits_fluid(resource, delta.insert) {
                return Some(false);
            }
            let Ok(handlers) = fluid_handlers::require() else {
                return Some(false);
            };
            let amount = u32::try_from(delta.amount).ok()?;
            let before = world.entity_snapshot(endpoint.pos);
            let moved = if delta.insert {
                handlers.insert(
                    world,
                    endpoint.pos,
                    endpoint.face,
                    &resource.id,
                    amount,
                    true,
                )
            } else {
                handlers.extract(
                    world,
                    endpoint.pos,
                    endpoint.face,
                    &resource.id,
                    amount,
                    true,
                )
            };
            if moved == 0 {
                return Some(false);
            }
            self.publish(delta, &delta.resource, u64::from(moved), |participant| {
                api.mixed_fluid.compare(
                    world,
                    endpoint.pos,
                    endpoint.face,
                    state[0],
                    before.as_ref(),
                    &resource.id,
                    &[],
                    moved,
                    delta.insert,
                    &[participant],
                )
            })?;
            return Some(true);
        }
        let Some(slots) = ExternalSlots::open(api, world, endpoint) else {
            return Some(false);
        };
        let mut committed = false;
        for slot in 0..slots.size {
            let Some(next) = self.state.work(delta.slot) else {
                break;
            };
            if next.insert != delta.insert {
                break;
            }
            let Entry::Item(want) = &next.resource else {
                break;
            };
            let remaining = u32::try_from(next.amount).ok()?;
            let Some((item, moved, change)) =
                slots.plan(slot, policy, want, remaining, next.insert, next.fuzzy)
            else {
                continue;
            };
            self.publish(&next, &Entry::Item(item), u64::from(moved), |participant| {
                change.commit(api, world, participant)
            })?;
            committed = true;
        }
        Some(committed)
    }
}

pub(super) fn work(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &Network,
    before: EntitySnapshot,
    state: Interface,
) -> Option<()> {
    if (0..FILTER_SLOTS).all(|i| state.work(i).is_none()) {
        return Some(());
    }
    let mut exchange = Exchange {
        api,
        world,
        site,
        before,
        state,
    };
    let mut insert_targets = storage_policy::targets(api, world, net, true)?;
    let mut extract_targets = storage_policy::targets(api, world, net, false)?;
    let external_insert = transfer::external_connections(world, net, true);
    let external_extract = transfer::external_connections(world, net, false);
    // InterfaceExternalStorageProviderImpl refuses another externally exposed
    // Interface as the actor, even if it is not the destination itself.
    for targets in [&mut insert_targets, &mut extract_targets] {
        if targets.iter().any(|target| target.site == site) {
            targets.retain(|target| !target.is_interface());
        }
    }
    let imports = routes(&insert_targets, &external_insert, true);
    let exports = routes(&extract_targets, &external_extract, false);
    for slot in 0..FILTER_SLOTS {
        let Some(initial) = exchange.state.work(slot) else {
            continue;
        };
        let paths = if initial.insert { &imports } else { &exports };
        let mut moved = false;
        for route in paths {
            let Some(delta) = exchange.state.work(slot) else {
                break;
            };
            // A wrong item is removed first. Stock the requested variant next tick.
            if delta.insert != initial.insert {
                break;
            }
            moved |= match route {
                Route::Digital(target) => exchange.digital(&delta, target)?,
                Route::External(endpoint, policy) => {
                    exchange.external(&delta, *endpoint, policy)?
                }
            };
        }
        if !moved
            && !initial.insert
            && exchange.state.upgrade.is_some()
            && let Entry::Item(item) = &initial.resource
        {
            request::ensure(api, world, site, net, item, initial.amount);
        }
    }
    Some(())
}
