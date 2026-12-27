//! Export digital and physical network stock in extraction priority order.
//! Every digital debit and physical destination slot settle in one host journal.
use crate::{
    Runtime, Stack,
    bridge::{MachineLink, Outbound},
    export_status::{Changes, Status},
    item_exchange::ExternalSlots,
    regulator,
    storage_policy::{Access, Target},
    transfer::{self, Endpoint, Live, MachineProvider, Port, Provider, Slots, Upgrade},
};
use moddedmc_api::{
    containers::{self, ItemSnapshotCell},
    content::{UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};

/// The host's exact saved-stack codec always emits an explicit component
/// compound. Digital identity deliberately treats an omitted empty patch as
/// equivalent, so restore the canonical representation at the native boundary.
pub(crate) fn native_stack(item: &Stack, count: u32) -> Option<Vec<u8>> {
    moddedmc_block_components::stack_images::native_image(item.fields_with_count(count)?)
}

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.exporter.ExporterNetworkNode";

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
    sources: &'a [MachineProvider<'a>],
    io: &'a mut Live<'w>,
}

impl Route<'_, '_> {
    fn transfer(&mut self, port: &Port, filter: Option<&Stack>, quota: u32) -> Outcome {
        let mut outcome = Outcome {
            moved: 0,
            selected: None,
            complete: true,
        };
        for source in self.sources {
            let candidates: Vec<(u32, Stack)> = match (&source.provider, source.link) {
                (Provider::Physical(endpoint, policy), Some(MachineLink::Outbound(link))) => {
                    let Some(rows) = registered_candidates(
                        self.api, self.io.world, link, *endpoint, policy.extract_priority,
                    ) else {
                        outcome.complete = false;
                        return outcome;
                    };
                    rows
                }
                (Provider::Physical(_, _), Some(_)) => {
                    outcome.complete = false;
                    return outcome;
                }
                (Provider::Physical(endpoint, policy), None) => {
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
                            Some((slot, item))
                        })
                        .collect()
                }
                (Provider::Digital(target), link) => {
                    let records = if let Some(link) = link {
                        link.observe(|world| digital_candidates(world, target))
                            .flatten()
                    } else {
                        digital_candidates(self.io.world, target)
                    };
                    let Some(records) = records else {
                        outcome.complete = false;
                        continue;
                    };
                    records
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
                let moved = match (&source.provider, source.link) {
                    (Provider::Physical(endpoint, policy), Some(MachineLink::Outbound(link))) => {
                        let Some(target) = ExternalSlots::open_readonly(
                            self.api, self.io.world, self.target,
                        ) else {
                            outcome.complete = false;
                            return outcome;
                        };
                        let Some(paid) = target.move_registered_export(
                            self.api, (link, *endpoint, policy.extract_priority), (slot, &item),
                        ) else {
                            outcome.complete = false;
                            return outcome;
                        };
                        if paid == 0 {
                            // The selected root resource exists but the real
                            // destination refused it. Do not try a lower payer.
                            return outcome;
                        }
                        paid
                    }
                    (Provider::Physical(_, _), Some(_)) => {
                        outcome.complete = false;
                        return outcome;
                    }
                    (Provider::Physical(endpoint, _), None) => transfer::move_to(
                        self.io,
                        *endpoint,
                        slot,
                        self.target,
                        &item,
                        remaining.min(item.count),
                    ),
                    (Provider::Digital(target), Some(link)) => {
                        self.export_outbound((link, target), &item, remaining)
                    }
                    (Provider::Digital(target), None) => digital_to_physical(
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

    fn export_outbound(
        &self,
        source: (crate::bridge::MachineLink, &Target),
        item: &Stack,
        amount: u32,
    ) -> u32 {
        if amount == 0 {
            return 0;
        }
        let Some(target) = ExternalSlots::open_readonly(self.api, self.io.world, self.target)
        else {
            return 0;
        };
        if self.io.world.entity_snapshot(self.target.pos).is_some() {
            // The registered owner selects its ingress (and it can cover
            // several slots). Don't repeat a native slot sweep over that plan.
            return target
                .move_linked(self.api, source, 0, (item, amount), false, ACTOR)
                .unwrap_or(0);
        }
        let mut moved = 0;
        for slot in 0..target.size {
            moved += target
                .move_linked(self.api, source, slot, (item, amount - moved), false, ACTOR)
                .unwrap_or(0);
            if moved == amount {
                break;
            }
        }
        moved
    }
}

fn registered_candidates(
    api: Runtime,
    local: World<'_>,
    link: Outbound,
    endpoint: Endpoint,
    priority: i32,
) -> Option<Vec<(u32, Stack)>> {
    let plans = containers::require_snapshot_item_plans().ok()?;
    link.with_plain_registered_export(api, local, endpoint, priority, |world, policy, before| {
        let view = plans.view(ItemSnapshotCell {
            world, position: endpoint.pos, face: endpoint.face, before: &before,
        })?;
        if view.slots == 0 || view.slots > 256 {
            return None;
        }
        let mut seen = [false; 256];
        let mut rows = Vec::new();
        for (slot, raw) in view.occupied {
            if slot >= view.slots || std::mem::replace(&mut seen[slot as usize], true) {
                return None;
            }
            let item = Stack::parse(&raw)?;
            if item.count == 0 || !policy.permits_item(&item, false) {
                return None;
            }
            rows.push((slot, item));
        }
        rows.sort_by_key(|(slot, _)| *slot);
        Some(rows)
    })
}

fn digital_candidates(world: World<'_>, target: &Target) -> Option<Vec<(u32, Stack)>> {
    if target.policy.access == Access::Insert || !target.active(world) {
        return Some(Vec::new());
    }
    Some(
        target
            .records(world)?
            .into_iter()
            .filter(|record| record.count > 0)
            .map(|record| (0, record.sample))
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export(
    api: Runtime,
    io: &mut Live<'_>,
    sources: &[MachineProvider<'_>],
    target: Endpoint,
    port: &mut Port,
    seed: u64,
    mut export_fluid: impl FnMut(&Port, Option<&crate::fluid_storage::Resource>) -> Option<Status>,
    mut missing: impl FnMut(&Stack, u64) -> Status,
    changes: &mut Changes,
) -> bool {
    let accepts_items = io.size(target).is_some_and(|size| size > 0 && size <= 256);
    if !accepts_items && port.allowlist && port.fluid_filters.iter().all(Option::is_none) {
        return false;
    }
    let mut route = Route {
        api,
        target,
        sources,
        io,
    };
    let quota = port.rate();
    if !port.allowlist {
        return accepts_items && route.transfer(port, None, quota).moved > 0
            || export_fluid(port, None).is_some_and(Status::exported);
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
            changes[i] = export_fluid(port, Some(fluid));
            return changes[i].is_some_and(Status::exported);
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
            changes[i] = Some(Status::Neutral);
            return false;
        }
        let result = route.transfer(port, Some(filter), limit);
        changes[i] = if result.moved > 0 {
            Some(Status::Exported)
        } else if let Some(item) = result.selected {
            (transfer::accepts_item(route.io, route.target, &item) == Some(false))
                .then_some(Status::Refused)
        } else if result.complete {
            Some(if autocraft {
                missing(filter, needed)
            } else {
                Status::Missing
            })
        } else {
            None
        };
        result.moved > 0
    });
    port.index = index;
    success
}

#[cfg(test)]
mod stack_boundary_tests {
    use super::*;
    use fastnbt::Value;
    use std::collections::HashMap;

    fn stack(fields: Value) -> Stack {
        Stack::parse(&fastnbt::to_bytes(&fields).unwrap()).unwrap()
    }

    #[test]
    fn native_offer_rejects_a_non_compound_component_patch() {
        let item = stack(fastnbt::nbt!({
            "id": "minecraft:diamond", "count": 1i32, "components": 4i32
        }));
        assert!(native_stack(&item, 2).is_none());
    }

    #[test]
    fn native_offer_keeps_exact_removed_and_unknown_components() {
        let item = stack(fastnbt::nbt!({
            "id": "minecraft:diamond", "count": 1i32,
            "components": {"!minecraft:rarity": {}, "minecraft:custom_data": {"Payment": 47i32}},
            "future_top_level": 42i32
        }));
        let offered: HashMap<String, Value> =
            fastnbt::from_bytes(&native_stack(&item, 2).unwrap()).unwrap();
        assert_eq!(offered["count"], Value::Int(2));
        assert_eq!(offered["future_top_level"], Value::Int(42));
        assert_eq!(offered["components"], item.key["components"]);
    }
}
