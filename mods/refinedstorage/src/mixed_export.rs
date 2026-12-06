//! Export digital and physical network stock in extraction priority order.
//! Every digital debit and physical destination slot settle in one host journal.
use crate::{
    Runtime, Stack, mixed_fluid, regulator,
    storage_policy::{Access, Target},
    transfer::{self, Endpoint, External, Live, Port, Slots, Upgrade},
};
use moddedmc_api::{
    content::{UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};
use std::cmp::Reverse;

/// The host's exact saved-stack codec always emits an explicit component
/// compound. Digital identity deliberately treats an omitted empty patch as
/// equivalent, so restore the canonical representation at the native boundary.
pub(crate) fn native_stack(item: &Stack, count: u32) -> Option<Vec<u8>> {
    let raw = item.with_count(count)?;
    let mut fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(&raw).ok()?;
    fields
        .entry("components".into())
        .or_insert_with(|| fastnbt::Value::Compound(Default::default()));
    fastnbt::to_bytes(&fields).ok()
}

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.exporter.ExporterNetworkNode";

enum Source<'a> {
    Physical(Endpoint, &'a External),
    Digital(&'a Target),
}

impl Source<'_> {
    fn priority(&self) -> i32 {
        match self {
            Self::Physical(_, policy) => policy.priority,
            Self::Digital(target) => target.policy.extract_priority,
        }
    }
}

/// The container simulation determines the exact accepted amount; the host
/// compares the complete slot image and the digital storage image at commit.
fn digital_to_physical(
    api: Runtime,
    world: World<'_>,
    source: &Target,
    target: Endpoint,
    item: &Stack,
    amount: u32,
) -> u32 {
    let Some(container) = api.containers.at(world, target.pos, target.face) else {
        return 0;
    };
    let Some(slots) = container.slots().filter(|size| *size <= 256) else {
        return 0;
    };
    let mut moved = 0;
    for slot in 0..slots {
        let remaining = amount - moved;
        if remaining == 0 {
            break;
        }
        let mut state = [UNLOADED_STATE];
        if !world.read(&[target.pos], &mut state) || state[0] == UNLOADED_STATE {
            break;
        }
        let expected = container.stack(slot).unwrap_or_default();
        let Some(offered) = item.with_count(remaining) else {
            break;
        };
        let Some(remainder) = container.insert(slot, &offered, true) else {
            continue;
        };
        let capacity = if remainder.is_empty() {
            remaining
        } else {
            let Some(rest) = Stack::parse(&remainder)
                .filter(|rest| rest.same_item(item) && rest.count <= remaining)
            else {
                continue;
            };
            remaining - rest.count
        };
        if capacity == 0 {
            continue;
        }
        let Some((before, replacement, change)) =
            source.prepare_move_as(world, item, capacity, false, Some(ACTOR))
        else {
            break;
        };
        if change.accepted == 0 || change.accepted != change.stored || change.accepted > capacity {
            break;
        }
        let Some(raw) = native_stack(item, change.accepted) else {
            break;
        };
        if !api.mixed_item.compare(
            &container,
            slot,
            state[0],
            &expected,
            &raw,
            true,
            &[Participant {
                position: source.site,
                expected: &before,
                replacement: &replacement,
            }],
        ) {
            break;
        }
        moved += change.accepted;
    }
    moved
}

struct Outcome {
    moved: u32,
    selected: Option<Stack>,
    complete: bool,
}

struct Route<'a, 'w> {
    api: Runtime,
    target: Endpoint,
    sources: Vec<Source<'a>>,
    io: &'a mut Live<'w>,
}

impl Route<'_, '_> {
    fn transfer(&mut self, port: &Port, filter: Option<&Stack>, quota: u32) -> Outcome {
        let mut outcome = Outcome {
            moved: 0,
            selected: None,
            complete: true,
        };
        for source in &self.sources {
            let candidates: Vec<(u32, Stack)> = match source {
                Source::Physical(endpoint, policy) => {
                    if !policy.can_extract || endpoint.pos == self.target.pos {
                        continue;
                    }
                    let Some(size) = self.io.size(*endpoint).filter(|size| *size <= 256) else {
                        outcome.complete = false;
                        continue;
                    };
                    (0..size)
                        .filter_map(|slot| {
                            let raw = self.io.stack(*endpoint, slot)?;
                            let Some(item) = Stack::parse(&raw) else {
                                outcome.complete = false;
                                return None;
                            };
                            policy.allows(&item).then_some((slot, item))
                        })
                        .collect()
                }
                Source::Digital(target) => {
                    if target.policy.access == Access::Insert || !target.active(self.io.world) {
                        continue;
                    }
                    let Some(records) = target.records(self.io.world) else {
                        outcome.complete = false;
                        continue;
                    };
                    records
                        .into_iter()
                        .filter(|record| record.count > 0)
                        .map(|record| (0, record.sample))
                        .collect()
                }
            };
            for (slot, item) in candidates {
                if !filter.map_or_else(
                    || port.allows(&item),
                    |filter| transfer::matches_filter(filter, &item, port.fuzzy),
                ) {
                    continue;
                }
                if outcome
                    .selected
                    .as_ref()
                    .is_some_and(|selected| !selected.same_item(&item))
                {
                    continue;
                }
                if outcome.selected.is_none() {
                    outcome.selected = Some(item.clone());
                }
                let mut remaining = quota - outcome.moved;
                if filter.is_none() {
                    let desired = regulator::desired(&port.upgrades, &item);
                    if desired > 0 {
                        let Some(current) = transfer::exact_amount(self.io, self.target, &item)
                        else {
                            return outcome;
                        };
                        remaining = remaining.min(
                            u32::try_from(desired.saturating_sub(current)).unwrap_or(u32::MAX),
                        );
                    }
                }
                let moved = match source {
                    Source::Physical(endpoint, _) => transfer::move_to(
                        self.io,
                        *endpoint,
                        slot,
                        self.target,
                        &item,
                        remaining.min(item.count),
                    ),
                    Source::Digital(target) => digital_to_physical(
                        self.api,
                        self.io.world,
                        target,
                        self.target,
                        &item,
                        remaining,
                    ),
                };
                outcome.moved += moved;
                if outcome.moved == quota {
                    return outcome;
                }
                // A legacy deny-list can try another permitted resource when
                // the first was refused; a released fuzzy task selects one.
                if filter.is_none() && outcome.moved == 0 {
                    outcome.selected = None;
                }
            }
        }
        outcome
    }
}

#[allow(clippy::too_many_arguments)]
pub fn export(
    api: Runtime,
    io: &mut Live<'_>,
    external: &[(Endpoint, External)],
    digital: &[Target],
    target: Endpoint,
    port: &mut Port,
    seed: u64,
    mut missing: impl FnMut(&Stack, u64),
) -> bool {
    let accepts_items = io.size(target).is_some_and(|size| size > 0 && size <= 256);
    if !accepts_items && port.allowlist && port.fluid_filters.iter().all(Option::is_none) {
        return false;
    }
    let mut sources: Vec<_> = external
        .iter()
        .map(|(endpoint, policy)| Source::Physical(*endpoint, policy))
        .chain(digital.iter().map(Source::Digital))
        .collect();
    sources.sort_by_key(|source| Reverse(source.priority()));
    let mut route = Route {
        api,
        target,
        sources,
        io,
    };
    let quota = port.rate();
    if !port.allowlist {
        return accepts_items && route.transfer(port, None, quota).moved > 0
            || mixed_fluid::export(api, route.io.world, target, digital, port, None);
    }
    let tasks: Vec<_> = port
        .filters
        .iter()
        .zip(&port.fluid_filters)
        .filter(|(item, fluid)| item.is_some() || fluid.is_some())
        .collect();
    let autocraft = port
        .upgrades
        .iter()
        .any(|item| item.id == Upgrade::Autocrafting.id());
    let mut index = port.index;
    let success = port.scheduling.execute(&mut index, tasks.len(), seed, |i| {
        let (item, fluid) = tasks[i];
        if let Some(fluid) = fluid {
            return mixed_fluid::export(api, route.io.world, target, digital, port, Some(fluid));
        }
        let Some(filter) = item.as_ref().filter(|_| accepts_items) else {
            return false;
        };
        let desired = regulator::desired(&port.upgrades, filter);
        let needed = if desired > 0 {
            let Some(current) = transfer::exact_amount(route.io, target, filter) else {
                return false;
            };
            desired.saturating_sub(current)
        } else {
            u64::from(quota)
        };
        let limit = quota.min(u32::try_from(needed).unwrap_or(u32::MAX));
        if limit == 0 {
            return false;
        }
        let result = route.transfer(port, Some(filter), limit);
        if autocraft && result.complete && result.selected.is_none() {
            missing(filter, needed);
        }
        result.moved > 0
    });
    port.index = index;
    success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_payload_keeps_explicit_empty_component_patch() {
        let item = Stack::of("minecraft:oak_planks").unwrap();
        let bytes = native_stack(&item, 9).unwrap();
        let fields: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            fields.get("components"),
            Some(&fastnbt::Value::Compound(Default::default()))
        );
        let decoded = Stack::parse(&bytes).unwrap();
        assert!(decoded.same_item(&item));
        assert_eq!(decoded.count, 9);
    }
}
