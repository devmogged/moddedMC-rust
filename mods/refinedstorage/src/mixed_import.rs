//! Import native inventory resources into digital storage without separating
//! the physical debit from the digital credit or processing task progress.
use crate::{
    Runtime, Stack,
    autocrafting::{self, Item},
    network::Network,
    regulator,
    storage_policy::Target,
    transfer::{self, Endpoint, External, Live, Port},
};
use moddedmc_api::{
    Pos,
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    containers::Container,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};
use std::cmp::Reverse;

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";

/// Mixed item transfer v1 deliberately excludes independently ticking and
/// virtual inventories. Preserve the pre-existing external-only path for those
/// sources until the host admits them; never fall back after a CAS refusal.
pub fn supports_source(world: World<'_>, source: Endpoint) -> bool {
    let Some(raw) = world.block_entity(source.pos) else {
        return false;
    };
    let Ok(fields) = fastnbt::from_bytes::<crate::settings::Compound>(&raw) else {
        return false;
    };
    matches!(fields.get("id"), Some(fastnbt::Value::String(id)) if matches!(id.as_str(),
        "minecraft:chest" | "minecraft:trapped_chest" | "minecraft:barrel" |
        "minecraft:shulker_box" | "minecraft:dispenser" | "minecraft:dropper"))
}

struct Edit {
    site: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
}

enum Destination<'a> {
    External(Endpoint, &'a External),
    Digital(&'a Target),
}

impl Destination<'_> {
    fn priority(&self) -> i32 {
        match self {
            Self::External(_, policy) => policy.priority,
            Self::Digital(target) => target.policy.insert_priority,
        }
    }

    /// The released TransferHelper simulates RootStorage insertion before
    /// extracting from the machine; listeners do not run during simulation.
    fn capacity(&self, native: &NativeSource<'_>, item: &Stack, limit: u32) -> u32 {
        match self {
            Self::Digital(target) => target
                .prepare_move(native.world, item, limit, true)
                .map_or(0, |(_, _, change)| change.accepted.min(limit)),
            Self::External(endpoint, policy)
                if endpoint.pos != native.endpoint.pos
                    && policy.can_insert
                    && policy.allows(item) =>
            {
                let Some(container) =
                    native
                        .api
                        .containers
                        .at(native.world, endpoint.pos, endpoint.face)
                else {
                    return 0;
                };
                let Some(raw) = item.with_count(limit) else {
                    return 0;
                };
                let Some(rest) = container.insert_stacked(&raw, true) else {
                    return 0;
                };
                if rest.is_empty() {
                    limit
                } else {
                    Stack::parse(&rest)
                        .filter(|rest| rest.same_item(item) && rest.count <= limit)
                        .map_or(0, |rest| limit - rest.count)
                }
            }
            Self::External(_, _) => 0,
        }
    }
}

/// Stage the source's beforeInsert/afterInsert callbacks in provider order.
/// A missing or malformed owner must not turn a claimed output into free stock.
fn task_edits(
    world: World<'_>,
    net: &Network,
    item: &Stack,
    amount: u32,
    before_insert: bool,
) -> Option<(u32, Vec<Edit>)> {
    let resource = Item(item.clone());
    let mut claimed = 0u32;
    let mut edits = Vec::new();
    for site in crate::autocrafters(net) {
        if claimed == amount {
            break;
        }
        let (before, after, count) = autocrafting::prepare_update(world, site, |state| {
            let mut count = 0u64;
            for task in &mut state.tasks {
                let left = u64::from(amount - claimed).checked_sub(count)?;
                let taken = if before_insert {
                    task.before_insert(&resource, left)
                } else {
                    task.after_insert(&resource, left)
                };
                if taken > left {
                    return None;
                }
                count += taken;
                if count == u64::from(amount - claimed) {
                    break;
                }
            }
            u32::try_from(count).ok()
        })?;
        if count != 0 {
            claimed += count;
            edits.push(Edit {
                site,
                before,
                after,
            });
        }
    }
    Some((claimed, edits))
}

struct NativeSource<'a> {
    api: Runtime,
    world: World<'a>,
    endpoint: Endpoint,
    container: Container<'a>,
}

impl NativeSource<'_> {
    fn available(&self, slot: u32, item: &Stack, limit: u32) -> Option<u32> {
        let taken = self.container.extract(slot, limit, true)?;
        let taken = Stack::parse(&taken)?;
        (taken.same_item(item) && taken.count <= limit).then_some(taken.count)
    }

    fn commit(&self, slot: u32, item: &Stack, amount: u32, edits: &[Edit]) -> bool {
        if amount == 0 || edits.is_empty() || edits.len() > MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
            return false;
        }
        let Some(expected) = self.container.stack(slot) else {
            return false;
        };
        let Some(current) = Stack::parse(&expected) else {
            return false;
        };
        if !current.same_item(item) || current.count < amount {
            return false;
        }
        // Preserve the host's canonical saved stack, including an empty patch.
        let Some(moved) = self.container.extract(slot, amount, true) else {
            return false;
        };
        if !Stack::parse(&moved).is_some_and(|stack| stack.same_item(item) && stack.count == amount)
        {
            return false;
        }
        let mut state = [UNLOADED_STATE];
        if !self.world.read(&[self.endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
            return false;
        }
        let participants: Vec<_> = edits
            .iter()
            .map(|edit| Participant {
                position: edit.site,
                expected: &edit.before,
                replacement: &edit.after,
            })
            .collect();
        self.api.mixed_item.compare(
            &self.container,
            slot,
            state[0],
            &expected,
            &moved,
            false,
            &participants,
        )
    }

    fn intercept(&self, net: &Network, slot: u32, item: &Stack, amount: u32) -> Option<u32> {
        let (claimed, edits) = task_edits(self.world, net, item, amount, true)?;
        if claimed != 0 && !self.commit(slot, item, claimed, &edits) {
            return None;
        }
        Some(claimed)
    }

    fn insert_digital(
        &self,
        net: &Network,
        slot: u32,
        item: &Stack,
        amount: u32,
        target: &Target,
    ) -> Option<u32> {
        let Some((before, after, change)) =
            target.prepare_move_as(self.world, item, amount, true, Some(ACTOR))
        else {
            return Some(0);
        };
        if change.accepted > amount || change.stored > change.accepted {
            return None;
        }
        let (_, mut edits) = task_edits(self.world, net, item, change.accepted, false)?;
        // The host rejects all-unchanged content participants. Do not bypass
        // a selected void policy by routing its accepted resource elsewhere.
        if change.stored == 0 && edits.is_empty() {
            return None;
        }
        edits.push(Edit {
            site: target.site,
            before,
            after,
        });
        self.commit(slot, item, change.accepted, &edits)
            .then_some(change.accepted)
    }
}

pub fn route(
    api: Runtime,
    io: &mut Live<'_>,
    net: &Network,
    source: Endpoint,
    external: &[(Endpoint, External)],
    digital: &[Target],
    port: &Port,
) -> u32 {
    // Read-only inspection does not open a loot container. Do not use the
    // ordinary handler to simulate a source that the durable host excludes.
    let Some(fields) = io
        .world
        .block_entity(source.pos)
        .and_then(|raw| fastnbt::from_bytes::<crate::settings::Compound>(&raw).ok())
    else {
        return 0;
    };
    if ["LootTable", "PumpkinCustomData", "BukkitValues"]
        .iter()
        .any(|key| fields.contains_key(*key))
    {
        return 0;
    }
    let Some(container) = api.containers.at(io.world, source.pos, source.face) else {
        return 0;
    };
    let Some(slots) = container.slots().filter(|size| *size <= 256) else {
        return 0;
    };
    let native = NativeSource {
        api,
        world: io.world,
        endpoint: source,
        container,
    };
    let mut destinations: Vec<_> = external
        .iter()
        .map(|(endpoint, policy)| Destination::External(*endpoint, policy))
        .chain(digital.iter().map(Destination::Digital))
        .collect();
    destinations.sort_by_key(|target| Reverse(target.priority()));
    let quota = port.rate();
    let mut moved = 0u32;
    let mut selected: Option<Stack> = None;
    for slot in 0..slots {
        if moved == quota {
            break;
        }
        let Some(item) = native
            .container
            .stack(slot)
            .and_then(|raw| Stack::parse(&raw))
        else {
            continue;
        };
        if !port.allows(&item)
            || selected
                .as_ref()
                .is_some_and(|selected| !selected.same_item(&item))
        {
            continue;
        }
        let desired = regulator::desired(&port.upgrades, &item);
        let mut limit = (quota - moved).min(item.count);
        if desired > 0 {
            let Some(current) = transfer::exact_amount(io, source, &item) else {
                return moved;
            };
            limit = limit.min(u32::try_from(current.saturating_sub(desired)).unwrap_or(u32::MAX));
        }
        if limit == 0 {
            continue;
        }
        let Some(available) = native.available(slot, &item, limit) else {
            continue;
        };
        let mut capacity = 0;
        for destination in &destinations {
            let left = available - capacity;
            if left == 0 {
                break;
            }
            capacity += destination.capacity(&native, &item, left);
        }
        let available = capacity;
        if available == 0 {
            continue;
        }
        let Some(intercepted) = native.intercept(net, slot, &item, available) else {
            return moved;
        };
        let mut accepted = intercepted;
        for destination in &destinations {
            let left = available - accepted;
            if left == 0 {
                break;
            }
            match destination {
                Destination::Digital(target) => {
                    let Some(count) = native.insert_digital(net, slot, &item, left, target) else {
                        return moved + accepted;
                    };
                    accepted += count;
                }
                Destination::External(endpoint, policy)
                    if endpoint.pos != source.pos && policy.can_insert && policy.allows(&item) =>
                {
                    // Preserve existing physical routing; a physical destination
                    // with processing callbacks still needs a two-native-cell
                    // journal that also supports digital task participants.
                    let count = transfer::move_to(io, source, slot, *endpoint, &item, left);
                    if count > 0
                        && let Some(mut waiting) = crate::waiting_tasks(io.world, net)
                    {
                        waiting.notify(
                            &Item(item.clone()),
                            u64::from(count),
                            |task, item, left| task.after_insert(item, left),
                        );
                        waiting.save(io.world);
                    }
                    accepted += count;
                }
                Destination::External(_, _) => {}
            }
        }
        if accepted > 0 {
            moved += accepted;
            selected = Some(item);
        }
    }
    moved
}
