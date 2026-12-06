//! Move sided fluids and digital storage together in one durable exchange.
use moddedmc_api::{
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
    services::fluid_handlers::{self, FluidHandlers, Tank},
};

use crate::{
    Runtime,
    fluid_storage::{BUCKET, BucketCell, Resource},
    regulator,
    storage_policy::Target,
    transfer::{Endpoint, Port},
};

const IMPORTER_ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";
const EXPORTER_ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.exporter.ExporterNetworkNode";

struct Sided<'w> {
    api: Runtime,
    world: World<'w>,
    endpoint: Endpoint,
    state: u32,
    provider: Option<EntitySnapshot>,
    handlers: FluidHandlers,
    tanks: Vec<Tank>,
}

impl<'w> Sided<'w> {
    fn open(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<Self> {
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
        let tanks = handlers.tanks(world, endpoint.pos, endpoint.face)?;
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

    fn amount(&self, resource: &Resource) -> u64 {
        self.tanks
            .iter()
            .filter(|tank| tank.fluid == resource.id)
            .map(|tank| u64::from(tank.amount))
            .sum()
    }

    fn exchange(
        &self,
        digital: &[Target],
        resource: &Resource,
        limit: u32,
        into_digital: bool,
    ) -> bool {
        let Endpoint { pos, face } = self.endpoint;
        let quote = |amount| {
            if into_digital {
                self.handlers
                    .extract(self.world, pos, face, &resource.id, amount, true)
            } else {
                self.handlers
                    .insert(self.world, pos, face, &resource.id, amount, true)
            }
        };
        let available = quote(limit);
        let (mut edits, mut moved) = self.prepare(digital, resource, available, into_digital);
        if moved == 0 {
            return false;
        }
        if moved != available {
            let exact = quote(moved);
            if exact != moved {
                (edits, moved) = self.prepare(digital, resource, exact, into_digital);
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

    fn prepare(
        &self,
        digital: &[Target],
        resource: &Resource,
        amount: u32,
        into_digital: bool,
    ) -> (Vec<BucketCell>, u32) {
        let mut cells = Vec::<BucketCell>::new();
        let mut remaining = amount;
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
            cells.push(BucketCell {
                site: target.site,
                before,
                replacement,
            });
        }
        (cells, amount - remaining)
    }
}

pub(crate) fn import(
    api: Runtime,
    world: World<'_>,
    source: Endpoint,
    digital: &[Target],
    port: &Port,
) -> bool {
    let Some(source) = Sided::open(api, world, source) else {
        return false;
    };
    source.tanks.iter().any(|tank| {
        let resource = Resource::vanilla(&tank.fluid);
        if tank.amount == 0 || !port.allows_fluid(&resource) {
            return false;
        }
        let desired = regulator::desired_fluid(&port.upgrades, &resource);
        let limit = source
            .amount(&resource)
            .saturating_sub(desired)
            .min(BUCKET * u64::from(port.rate())) as u32;
        source.exchange(digital, &resource, limit, true)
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
        target.exchange(digital, resource, limit as u32, false)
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
