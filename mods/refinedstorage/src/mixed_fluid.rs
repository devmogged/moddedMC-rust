//! Move sided fluids and digital storage together in one durable exchange.
use moddedmc_api::{
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    fluid_world,
    multi_entity_cas::Participant,
    services::{
        fluid_handlers::{self, FluidHandlers},
        item_fluid,
    },
};

use crate::{
    Runtime,
    fluid_storage::{BUCKET, BucketCell, Resource},
    network::Network,
    regulator,
    storage_policy::Target,
    transfer::{Endpoint, Port},
};

const IMPORTER_ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";
const EXPORTER_ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.exporter.ExporterNetworkNode";

struct SidedTank {
    resource: Option<Resource>,
    amount: u32,
    capacity: u32,
}

pub(crate) struct Sided<'w> {
    api: Runtime,
    world: World<'w>,
    endpoint: Endpoint,
    state: u32,
    provider: Option<EntitySnapshot>,
    handlers: FluidHandlers,
    tanks: Vec<SidedTank>,
}

impl<'w> Sided<'w> {
    pub(crate) fn open(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<Self> {
        let handlers = fluid_handlers::require().ok()?;
        let mut state = [UNLOADED_STATE];
        if !world.read(&[endpoint.pos], &mut state) {
            return None;
        }
        let provider = world.entity_snapshot(endpoint.pos);
        if provider.is_none()
            && !api.content.describe_state(state[0]).is_some_and(|name| {
                matches!(
                    name.split('[').next(),
                    Some(
                        "minecraft:cauldron"
                            | "minecraft:water_cauldron"
                            | "minecraft:lava_cauldron"
                    )
                )
            })
        {
            return None;
        }
        let tanks = if let Some(tanks) = handlers.resources(world, endpoint.pos, endpoint.face) {
            tanks
                .into_iter()
                .map(|tank| {
                    let resource = match tank.fluid {
                        None => None,
                        Some(fluid) => Some(Resource {
                            id: fluid.id,
                            components: if fluid.components.is_empty() {
                                crate::settings::Compound::new()
                            } else {
                                fastnbt::from_bytes(&fluid.components).ok()?
                            },
                        }),
                    };
                    Some(SidedTank {
                        resource,
                        amount: tank.amount,
                        capacity: tank.capacity,
                    })
                })
                .collect::<Option<Vec<_>>>()?
        } else {
            handlers
                .tanks(world, endpoint.pos, endpoint.face)?
                .into_iter()
                .map(|tank| SidedTank {
                    resource: (tank.amount > 0).then(|| Resource::vanilla(&tank.fluid)),
                    amount: tank.amount,
                    capacity: tank.capacity,
                })
                .collect()
        };
        Some(Self {
            api,
            world,
            endpoint,
            state: state[0],
            provider,
            handlers,
            tanks,
        })
    }

    /// Only registered storage cells that can plan an exact, reversible edit
    /// are eligible external root storage for a paid task. A visible sample
    /// alone does not establish that the sided provider allows extraction.
    pub(crate) fn task_move(
        &self,
        key: &Resource,
        limit: u32,
        insert: bool,
    ) -> Option<(&EntitySnapshot, item_fluid::Fluid, u32)> {
        let before = self.provider.as_ref()?;
        let room = if insert {
            self.tanks
                .iter()
                .filter(|tank| tank.resource.as_ref().is_none_or(|stored| stored == key))
                .map(|tank| u64::from(tank.capacity.saturating_sub(tank.amount)))
                .sum()
        } else {
            self.amount(key)
        };
        let limit = u64::from(limit).min(room) as u32;
        let amount = self.quote(key, limit, !insert);
        if amount == 0 || amount > limit {
            return None;
        }
        let fluid = item_fluid::Fluid {
            id: key.id.clone(),
            components: if key.components.is_empty() {
                Vec::new()
            } else {
                fastnbt::to_bytes(&key.components).ok()?
            },
        };
        let plans = fluid_world::require_provider_plans().ok()?;
        let Endpoint { pos, face } = self.endpoint;
        let next = plans.plan(self.world, (pos, face, before), &fluid, amount, insert)?;
        let original = fastnbt::from_bytes::<crate::settings::Compound>(&before.nbt).ok()?;
        if fastnbt::from_bytes::<crate::settings::Compound>(&next).ok()? == original {
            return None;
        }
        if insert {
            // A deliberate void may admit an offer but does not return stock.
            // Require that exactly what was returned can also come back.
            let filled = EntitySnapshot {
                state: before.state,
                incarnation: before.incarnation,
                nbt: next,
            };
            let restored = plans.plan(self.world, (pos, face, &filled), &fluid, amount, false)?;
            if fastnbt::from_bytes::<crate::settings::Compound>(&restored).ok()? != original {
                return None;
            }
        }
        Some((before, fluid, amount))
    }

    pub(crate) fn task_contents(
        &self,
        policy: &crate::transfer::External,
        list: &mut crate::task::List<crate::autocrafting::Resource>,
    ) {
        let mut offered = Vec::new();
        for tank in &self.tanks {
            let Some(key) = tank.resource.as_ref() else {
                continue;
            };
            if !key.valid() || offered.contains(&key) || !policy.allows_fluid(key) {
                continue;
            }
            offered.push(key);
            if let Some((_, _, count)) = self.task_move(key, u32::MAX, false) {
                list.add(
                    &crate::autocrafting::Resource::Fluid(key.clone()),
                    u64::from(count),
                );
            }
        }
    }

    fn amount(&self, resource: &Resource) -> u64 {
        self.tanks
            .iter()
            .filter(|tank| tank.resource.as_ref() == Some(resource))
            .map(|tank| u64::from(tank.amount))
            .sum()
    }

    fn exchange(
        &self,
        digital: &[Target],
        resource: &Resource,
        limit: u32,
        into_digital: bool,
        notify: Option<&Network>,
    ) -> bool {
        let Endpoint { pos, face } = self.endpoint;
        let quote = |amount| self.quote(resource, amount, into_digital);
        let prepare = |amount| {
            let receipts = notify.map(|net| {
                crate::fluid_processing::ResourceReceipts::plan(
                    self.world,
                    net,
                    crate::autocrafting::Resource::Fluid(resource.clone()),
                    amount,
                )
            });
            let unclaimed = receipts.as_ref().map_or(amount, |plan| plan.unclaimed());
            let (edits, moved, stored) = self.prepare(digital, resource, unclaimed, into_digital);
            (edits, moved + (amount - unclaimed), stored, receipts)
        };
        let available = quote(limit);
        if available == 0 {
            return false;
        }
        let (mut edits, mut moved, mut stored, mut receipts) = prepare(available);
        if moved == 0 {
            return false;
        }
        if moved != available {
            let exact = quote(moved);
            if exact != moved {
                if exact == 0 {
                    return false;
                }
                (edits, moved, stored, receipts) = prepare(exact);
                if moved == 0 || moved != exact {
                    return false;
                }
            }
        }
        let components = if resource.components.is_empty() {
            Vec::new()
        } else if let Ok(bytes) = fastnbt::to_bytes(&resource.components) {
            bytes
        } else {
            return false;
        };
        if let Some(receipts) = receipts {
            let room = MAX_MULTI_ENTITY_CAS_PARTICIPANTS
                - usize::from(self.provider.is_some())
                - edits.len();
            let Some(task_edits) = receipts.finish(stored, room) else {
                return false;
            };
            edits.extend(task_edits);
        }
        let participants: Vec<_> = edits
            .iter()
            .map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            })
            .collect();
        self.api.mixed_fluid.compare(
            self.world,
            pos,
            face,
            self.state,
            self.provider.as_ref(),
            &resource.id,
            &components,
            moved,
            !into_digital,
            &participants,
        )
    }

    fn quote(&self, resource: &Resource, limit: u32, into_digital: bool) -> u32 {
        let Endpoint { pos, face } = self.endpoint;
        if limit == 0 {
            return 0;
        }
        if resource.components.is_empty() {
            return if into_digital {
                self.handlers
                    .extract(self.world, pos, face, &resource.id, limit, true)
            } else {
                self.handlers
                    .insert(self.world, pos, face, &resource.id, limit, true)
            };
        }
        let Some(before) = &self.provider else {
            return 0;
        };
        let available: u64 = if into_digital {
            self.amount(resource)
        } else {
            self.tanks
                .iter()
                .filter(|tank| {
                    tank.resource
                        .as_ref()
                        .is_none_or(|candidate| candidate == resource)
                })
                .map(|tank| u64::from(tank.capacity.saturating_sub(tank.amount)))
                .sum()
        };
        let proposed = u64::from(limit).min(available) as u32;
        if proposed == 0 {
            return 0;
        }
        let Ok(components) = fastnbt::to_bytes(&resource.components) else {
            return 0;
        };
        let key = item_fluid::Fluid {
            id: resource.id.clone(),
            components,
        };
        if fluid_world::require_provider_plans()
            .ok()
            .is_some_and(|plans| {
                plans
                    .plan(
                        self.world,
                        (pos, face, before),
                        &key,
                        proposed,
                        !into_digital,
                    )
                    .is_some()
            })
        {
            proposed
        } else {
            0
        }
    }

    fn prepare(
        &self,
        digital: &[Target],
        resource: &Resource,
        amount: u32,
        into_digital: bool,
    ) -> (Vec<BucketCell>, u32, u32) {
        let mut cells = Vec::<BucketCell>::new();
        let mut remaining = amount;
        let mut committed = 0;
        let max = MAX_MULTI_ENTITY_CAS_PARTICIPANTS - usize::from(self.provider.is_some());
        let actor = if into_digital {
            IMPORTER_ACTOR
        } else {
            EXPORTER_ACTOR
        };
        for target in digital {
            if remaining == 0 || cells.len() == max {
                break;
            }
            if target.site == self.endpoint.pos || cells.iter().any(|cell| cell.site == target.site)
            {
                continue;
            }
            let Some((before, mut replacement, (accepted, stored))) = target.prepare_fluid_move_as(
                self.world,
                resource,
                u64::from(remaining),
                into_digital,
                Some(actor),
            ) else {
                continue;
            };
            if accepted > stored {
                let Some(voided) = record_void(&replacement, accepted - stored) else {
                    continue;
                };
                replacement = voided;
            }
            remaining -= accepted as u32;
            committed += stored as u32;
            cells.push(BucketCell {
                site: target.site,
                before,
                replacement,
            });
        }
        (cells, amount - remaining, committed)
    }
}

pub(crate) fn import(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    source: Endpoint,
    digital: &[Target],
    port: &Port,
) -> bool {
    let Some(source) = Sided::open(api, world, source) else {
        return false;
    };
    source.tanks.iter().any(|tank| {
        let Some(resource) = &tank.resource else {
            return false;
        };
        if tank.amount == 0 || !port.allows_fluid(resource) {
            return false;
        }
        let desired = regulator::desired_fluid(&port.upgrades, resource);
        let limit = source
            .amount(resource)
            .saturating_sub(desired)
            .min(BUCKET * u64::from(port.rate())) as u32;
        source.exchange(digital, resource, limit, true, Some(net))
    })
}

pub(crate) fn export(
    api: Runtime,
    world: World<'_>,
    target: Endpoint,
    digital: &[Target],
    port: &Port,
    filter: Option<&Resource>,
) -> bool {
    let Some(target) = Sided::open(api, world, target) else {
        return false;
    };
    let quota = BUCKET * u64::from(port.rate());
    let send = |resource: &Resource| {
        let desired = regulator::desired_fluid(&port.upgrades, resource);
        let limit = if desired == 0 {
            quota
        } else {
            desired.saturating_sub(target.amount(resource)).min(quota)
        };
        target.exchange(digital, resource, limit as u32, false, None)
    };
    if let Some(filter) = filter.filter(|_| !port.fuzzy) {
        return send(filter);
    }
    let mut attempted = Vec::<Resource>::new();
    digital
        .iter()
        .filter_map(|cell| cell.fluid_records(world))
        .flatten()
        .any(|record| {
            let resource = record.resource;
            let permitted = filter.map_or_else(
                || port.allows_fluid(&resource),
                |filter| filter.id == resource.id,
            );
            if !permitted || attempted.contains(&resource) {
                return false;
            }
            let sent = send(&resource);
            attempted.push(resource);
            sent
        })
}

fn record_void(data: &[u8], amount: u64) -> Option<Vec<u8>> {
    let mut data = fastnbt::from_bytes::<crate::settings::Compound>(data).ok()?;
    let key = "refinedstorage_voided_fluid";
    let previous = match data.get(key) {
        Some(fastnbt::Value::Long(value)) => *value,
        _ => 0,
    };
    data.insert(
        key.into(),
        fastnbt::Value::Long(previous.wrapping_add(amount as i64)),
    );
    fastnbt::to_bytes(&data).ok()
}
