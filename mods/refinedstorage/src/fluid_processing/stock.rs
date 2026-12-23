//! Autocrafting's root storage: quote only an actually extractable source,
//! reserve or return one durable change at a time along normal provider order.
use super::{Cell, Resource, Runtime, Staged, Stock, Storage};
use crate::{
    item_exchange::{Change, ExternalSlots},
    network, storage_policy, transfer,
};
use moddedmc_api::{Pos, containers, content::World};

pub(super) fn single_inventory(world: World<'_>, pos: Pos) -> Option<()> {
    let saved: crate::settings::Compound = fastnbt::from_bytes(&world.block_entity(pos)?).ok()?;
    let Some(fastnbt::Value::String(kind)) = saved.get("id") else {
        return None;
    };
    if !matches!(
        kind.as_str(),
        "minecraft:furnace"
            | "minecraft:blast_furnace"
            | "minecraft:smoker"
            | "minecraft:barrel"
            | "minecraft:dropper"
            | "minecraft:dispenser"
            | "minecraft:hopper"
            | "minecraft:shulker_box"
    ) || ["LootTable", "PumpkinCustomData", "BukkitValues"]
        .iter()
        .any(|key| saved.contains_key(*key))
    {
        return None;
    }
    Some(())
}

fn native_slots(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
) -> Option<(ExternalSlots<'_>, Option<Pos>)> {
    containers::require_ticking_mixed_item_transfer().ok()?;
    if single_inventory(world, endpoint.pos).is_some() {
        return Some((ExternalSlots::open_readonly(api, world, endpoint)?, None));
    }
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[endpoint.pos], &mut state) {
        return None;
    }
    let description = api.content.describe_state(state[0])?;
    let (kind, properties) = description.split_once('[')?;
    if !matches!(kind, "minecraft:chest" | "minecraft:trapped_chest") {
        return None;
    }
    let single = properties
        .trim_end_matches(']')
        .split(',')
        .any(|field| field == "type=single");
    let pair = if single {
        None
    } else {
        Some(containers::chest_pair(
            api.content,
            world,
            endpoint.pos,
            &description,
        )?)
    };
    let check = containers::require_archive_slot_transfer().ok()?;
    if !check.checkpointable_at(world, endpoint.pos, endpoint.face, 0)
        || (pair.is_some() && !check.checkpointable_at(world, endpoint.pos, endpoint.face, 27))
    {
        return None;
    }
    let slots = ExternalSlots::open_readonly(api, world, endpoint)?;
    (slots.size == if single { 27 } else { 54 }).then_some((slots, pair.map(|halves| halves[0])))
}

fn registered_slots(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
) -> Option<ExternalSlots<'_>> {
    let provider = world.entity_snapshot(endpoint.pos)?;
    // Refined devices already participate through their normal network roles.
    // A foreign single-cell plan is a provider; an arbitrary saved block isn't.
    if crate::blocks::node(api.content, provider.state).is_some() {
        return None;
    }
    ExternalSlots::open_readonly(api, world, endpoint)
}

mod registered;
pub(crate) use registered::{
    LinkedBucketQuote, bucket_quote, linked_bucket_quote, monitor_bucket_quote, observe_requested,
    pending as pending_quote, warm,
};

/// Slot visibility alone is not extraction: simulate that face, including
/// furnace output rules and each External Storage's own filter.
pub(crate) fn physical_contents(
    api: Runtime,
    world: World<'_>,
    net: &network::Network,
    list: &mut crate::task::List<Resource>,
) {
    // Two different cables can see all 54 slots. Count a slot once only after
    // its cable actually admits this component-bearing resource.
    let mut quoted = std::collections::HashMap::<Pos, u64>::new();
    let mut credited = Vec::new();
    for (endpoint, policy) in transfer::external_connections(world, net) {
        if !policy.can_extract {
            continue;
        }
        let (registered, live) =
            registered::quote(api, world, endpoint, &policy, list, &mut credited);
        if let Some(tank) = crate::mixed_fluid::Sided::open(api, world, endpoint) {
            tank.task_contents(&policy, list, &live);
        }
        if registered {
            continue;
        }
        let Some((slots, shared)) = native_slots(api, world, endpoint) else {
            continue;
        };
        // A rejected policy must not hide a slot from another cable. Once
        // accepted, don't simulate another extract through an alias either.
        let mut credited = shared.map(|right| quoted.entry(right).or_default());
        for slot in 0..slots.size {
            if credited
                .as_ref()
                .is_some_and(|mask| **mask & (1_u64 << slot) != 0)
            {
                continue;
            }
            let Some(Some(sample)) = slots.sample(slot) else {
                continue;
            };
            if let Some((actual, amount, Change::Slot { .. })) =
                slots.plan(slot, &policy, &sample, sample.count, false, false)
            {
                if let Some(mask) = credited.as_deref_mut() {
                    *mask |= 1_u64 << slot;
                }
                list.add(&Resource::Item(actual), u64::from(amount));
            }
        }
    }
}

fn physical(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
    priority: i32,
    resource: &Resource,
    count: u32,
    insert: bool,
) -> Option<(Staged, u64)> {
    let site = network::neighbor(endpoint.pos, endpoint.face)?;
    let before = world.entity_snapshot(site)?;
    let node = crate::blocks::node(api.content, before.state)?;
    let policy = transfer::External::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
    if node.role != crate::Role::External
        || node.face != (endpoint.face ^ 1)
        || policy.priority != priority
        || !policy.enabled(world.has_neighbor_signal(site))
    {
        return None;
    }
    let bridge = Cell {
        pos: site,
        after: before.nbt.clone(),
        before,
    };
    let item = match resource {
        Resource::Item(item) => item,
        Resource::Fluid(key) => {
            if !(if insert {
                policy.can_insert
            } else {
                policy.can_extract
            }) || !policy.allows_fluid(key)
            {
                return None;
            }
            let tank = crate::mixed_fluid::Sided::open(api, world, endpoint)?;
            let live = if insert {
                tank.task_live_return(key, count)
            } else {
                tank.task_live_extract(key, count)
                    .map(|seen| seen.map(|(_, quote)| quote))
            };
            if let Some(quoted) = live {
                let quote = quoted?;
                return Some((
                    Staged::LiveFluid {
                        attachment: (site, bridge.before),
                        endpoint,
                        provider: quote.provider.clone(),
                        provider_cells: quote.footprint,
                        fluid: quote.fluid,
                        amount: quote.amount,
                        operation: if insert {
                            super::LiveFluidOp::Refund
                        } else {
                            super::LiveFluidOp::Reserve
                        },
                    },
                    u64::from(quote.amount),
                ));
            }
            // Older providers keep the existing reversible path. An explicit
            // retained-plan refusal above is never retried through that API.
            let (provider, fluid, amount) = tank.task_move(key, count, insert)?;
            return Some((
                Staged::ExternalFluid {
                    endpoint,
                    provider: provider.clone(),
                    fluid,
                    amount,
                    insert,
                    bridge,
                },
                u64::from(amount),
            ));
        }
    };
    item_move(
        api,
        world,
        endpoint,
        &policy,
        item,
        count.min(99),
        insert,
        bridge,
    )
}

#[expect(clippy::too_many_arguments)]
fn item_move(
    api: Runtime,
    world: World<'_>,
    endpoint: transfer::Endpoint,
    policy: &transfer::External,
    item: &crate::Stack,
    count: u32,
    insert: bool,
    bridge: Cell,
) -> Option<(Staged, u64)> {
    if let Some(slots) = registered_slots(api, world, endpoint) {
        let (amount, before, after) = if insert {
            slots.task_return(policy, item, count)?
        } else {
            (0..slots.size).find_map(|slot| {
                slots
                    .task_extract(slot, policy, item, count)
                    .map(|(paid, before, after)| (paid.count, before, after))
            })?
        };
        let provider = Cell {
            pos: endpoint.pos,
            before,
            after,
        };
        return Some((
            Staged::ExternalItems { provider, bridge },
            u64::from(amount),
        ));
    }
    let (slots, _) = native_slots(api, world, endpoint)?;
    for empty in [false, true] {
        if empty && !insert {
            break;
        }
        for index in 0..slots.size {
            if insert && slots.sample(index)?.is_none() != empty {
                continue;
            }
            let Some((
                _,
                amount,
                Change::Slot {
                    endpoint,
                    state,
                    slot,
                    expected,
                    raw,
                    ..
                },
            )) = slots.plan(index, policy, item, count, insert, false)
            else {
                continue;
            };
            return Some((
                Staged::Inventory {
                    target: endpoint,
                    state,
                    slot,
                    expected,
                    moved: raw,
                    insert,
                    bridge: Some(bridge),
                },
                u64::from(amount),
            ));
        }
    }
    None
}

impl Stock<'_, '_> {
    fn move_resource(&self, resource: &Resource, amount: u64, insert: bool) -> u64 {
        if amount == 0 || self.staged.borrow().is_some() {
            return 0;
        }
        let Some(targets) = storage_policy::targets(self.api, self.world, self.net, insert) else {
            return 0;
        };
        let external = transfer::external_connections(self.world, self.net);
        for provider in transfer::providers(&external, &targets, insert) {
            let edit = match provider {
                transfer::Provider::Physical(endpoint, policy) => physical(
                    self.api,
                    self.world,
                    endpoint,
                    policy.priority,
                    resource,
                    amount.min(u64::from(u32::MAX)) as u32,
                    insert,
                ),
                transfer::Provider::Digital(target) => {
                    let prepared = match resource {
                        Resource::Item(item) => target
                            .prepare_move(
                                self.world,
                                item,
                                amount.min(u64::from(u32::MAX)) as u32,
                                insert,
                            )
                            .map(|(before, after, moved)| {
                                (before, after, u64::from(moved.accepted))
                            }),
                        Resource::Fluid(fluid) => target
                            .prepare_fluid_move(self.world, fluid, amount, insert)
                            .and_then(|(before, after, (accepted, stored))| {
                                (!insert || accepted == stored).then_some((before, after, accepted))
                            }),
                    };
                    prepared.map(|(before, after, n)| {
                        (
                            Staged::Storage(Cell {
                                pos: target.site,
                                before,
                                after,
                            }),
                            n,
                        )
                    })
                }
            };
            if let Some((edit, n)) = edit
                && n > 0
            {
                self.staged.replace(Some(edit));
                return n;
            }
        }
        0
    }
}

impl Storage<Resource> for Stock<'_, '_> {
    fn extract(&mut self, key: &Resource, amount: u64) -> u64 {
        self.move_resource(key, amount, false)
    }
    fn insert(&mut self, key: &Resource, amount: u64) -> u64 {
        self.move_resource(key, amount, true)
    }
}
