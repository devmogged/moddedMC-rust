//! Pull sided fluid into digital storage with one durable source/destination exchange.
use moddedmc_api::{
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
    services::fluid_handlers,
};

use crate::{
    Runtime,
    fluid_storage::{BUCKET, BucketCell, Resource},
    regulator,
    storage_policy::Target,
    transfer::{Endpoint, Port},
};

const ACTOR: &str =
    "com.refinedmods.refinedstorage.api.network.impl.node.importer.ImporterNetworkNode";

pub(crate) fn work(
    api: Runtime,
    world: World<'_>,
    source: Endpoint,
    digital: &[Target],
    port: &Port,
) -> Option<()> {
    let handlers = fluid_handlers::require().ok()?;
    let mut state = [UNLOADED_STATE];
    if !world.read(&[source.pos], &mut state) {
        return None;
    }
    let provider = world.entity_snapshot(source.pos);
    if provider.is_none()
        && !api.content.describe_state(state[0]).is_some_and(|name| {
            matches!(
                name.split('[').next(),
                Some("minecraft:cauldron" | "minecraft:water_cauldron" | "minecraft:lava_cauldron")
            )
        })
    {
        return None;
    }
    let tanks = handlers.tanks(world, source.pos, source.face)?;
    for tank in &tanks {
        let resource = Resource::vanilla(&tank.fluid);
        if tank.amount == 0 || !port.allows_fluid(&resource) {
            continue;
        }
        let amount = tanks
            .iter()
            .filter(|entry| entry.fluid == tank.fluid)
            .map(|entry| u64::from(entry.amount))
            .sum::<u64>();
        let desired = regulator::desired_fluid(&port.upgrades, &resource);
        let limit = amount
            .saturating_sub(desired)
            .min(BUCKET * u64::from(port.rate())) as u32;
        let available = handlers.extract(world, source.pos, source.face, &resource.id, limit, true);
        let (mut edits, mut moved) = prepare(
            world,
            source,
            provider.as_ref(),
            digital,
            &resource,
            available,
        );
        if moved == 0 {
            continue;
        }
        if moved != available {
            let exact = handlers.extract(world, source.pos, source.face, &resource.id, moved, true);
            if exact != moved {
                (edits, moved) =
                    prepare(world, source, provider.as_ref(), digital, &resource, exact);
                if moved == 0 || moved != exact {
                    continue;
                }
            }
        }
        let participants: Vec<_> = edits
            .iter()
            .map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            })
            .collect();
        if api.mixed_fluid.compare(
            world,
            source.pos,
            source.face,
            state[0],
            provider.as_ref(),
            &resource.id,
            &[],
            moved,
            false,
            &participants,
        ) {
            return Some(());
        }
    }
    None
}

fn prepare(
    world: World<'_>,
    source: Endpoint,
    provider: Option<&EntitySnapshot>,
    digital: &[Target],
    resource: &Resource,
    amount: u32,
) -> (Vec<BucketCell>, u32) {
    let mut cells = Vec::<BucketCell>::new();
    let mut remaining = amount;
    let max = MAX_MULTI_ENTITY_CAS_PARTICIPANTS - usize::from(provider.is_some());
    for target in digital {
        if remaining == 0 || cells.len() == max {
            break;
        }
        if target.site == source.pos || cells.iter().any(|cell| cell.site == target.site) {
            continue;
        }
        let Some((before, mut replacement, (accepted, stored))) =
            target.prepare_fluid_move_as(world, resource, u64::from(remaining), true, Some(ACTOR))
        else {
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
