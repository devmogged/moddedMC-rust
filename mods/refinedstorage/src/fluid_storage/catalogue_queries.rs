use super::{
    BucketTargets, Compound, Direction, Endpoint, Network, Record, Resource, Runtime, Sort,
    Tracked, World, containers, external_tanks, fluid_handlers, grid_preferences, grid_search,
    item_fluid,
};

/// Actual installed processing outputs; buckets stay distinct item outputs.
pub(crate) fn pattern_fluids(api: Runtime, world: World<'_>, net: &Network) -> Vec<Resource> {
    pattern_fluid_outputs(crate::patterns(api, world, net, false))
}

pub(super) fn pattern_fluid_outputs(repository: crate::Patterns<'_>) -> Vec<Resource> {
    let mut resources = Vec::new();
    for layout in repository.layouts {
        for (key, _) in layout.outputs {
            if let crate::autocrafting::Resource::Fluid(fluid) = key
                && !resources.contains(&fluid)
            {
                resources.push(fluid);
            }
        }
    }
    resources
}

pub(super) fn aggregate_network(
    api: Runtime,
    world: World<'_>,
    net: &crate::network::Network,
) -> Option<Vec<Record>> {
    aggregate_targets(world, BucketTargets::network(api, world, net, false)?)
}

pub(super) fn linked_tanks(world: World<'_>, at: Endpoint) -> Option<Vec<item_fluid::Tank>> {
    fluid_handlers::require()
        .ok()?
        .resources(world, at.pos, at.face)
}

pub(super) fn aggregate_targets(world: World<'_>, targets: BucketTargets) -> Option<Vec<Record>> {
    aggregate_sided_targets(world, targets, false, false)
}

pub(super) fn aggregate_linked_catalogue(
    api: Runtime,
    world: World<'_>,
    net: &Network,
) -> Option<Vec<Record>> {
    let live = containers::require_linked_catalogue_fluid_provider().ok();
    let targets = BucketTargets::linked_catalogue(api, world, net, false, live)?;
    aggregate_sided_targets(
        world,
        targets,
        true,
        containers::require_linked_catalogue_bucket_provider().is_ok(),
    )
}

fn aggregate_sided_targets(
    world: World<'_>,
    targets: BucketTargets,
    linked: bool,
    include_plain: bool,
) -> Option<Vec<Record>> {
    let mut records: Vec<Record> = Vec::new();
    let mut add = |record: Record| {
        if let Some(existing) = records
            .iter_mut()
            .find(|entry| entry.resource == record.resource)
        {
            existing.amount = existing.amount.saturating_add(record.amount);
        } else {
            records.push(record);
        }
    };
    for target in targets.digital {
        for record in target.fluid_records(world)? {
            add(record);
        }
    }
    // Root visibility is independent of the connected External's insertion
    // filter and extraction access. The actual payer is separately quoted.
    for (endpoint, _) in targets.external {
        if world.entity_snapshot(endpoint.pos).is_none() {
            continue;
        }
        let tanks = if linked {
            linked_tanks(world, endpoint)
        } else {
            external_tanks(world, endpoint)
        };
        for tank in tanks.unwrap_or_default() {
            let Some(fluid) = tank.fluid else {
                continue;
            };
            let components = if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            };
            let resource = Resource {
                id: fluid.id,
                components,
            };
            if resource.valid()
                && (!linked
                    || !resource.components.is_empty()
                    || !resource.id.starts_with("minecraft:")
                    || (include_plain && resource.plain_bucket_fluid()))
            {
                add(Record {
                    resource,
                    amount: u64::from(tank.amount),
                });
            }
        }
    }
    records.sort_by(|a, b| a.resource.id.cmp(&b.resource.id));
    Some(records)
}

pub(crate) fn prepare_records(
    api: Runtime,
    records: &mut Vec<Record>,
    prefs: grid_preferences::Preferences,
    history: &[Tracked],
    query: &str,
    craftable: &[Resource],
) {
    records.retain(|r| prefs.view.accepts(craftable.contains(&r.resource)));
    grid_search::filter_fluids(api, records, query);
    let (sort, direction) = (prefs.sort, prefs.direction);
    let key = |record: &Record| {
        let primary = match sort {
            Sort::Quantity => record.amount,
            Sort::LastModified => history
                .iter()
                .filter(|entry| entry.resource == record.resource)
                .map(|entry| entry.time)
                .max()
                .unwrap_or(0),
            Sort::Id => api
                .fluid_registry
                .registry_id(&record.resource.id)
                .map_or(0, |id| u64::from(id) + 1),
            Sort::Name => 0,
        };
        (
            primary,
            record.resource.name(api),
            record.resource.id.clone(),
        )
    };
    match direction {
        Direction::Ascending => records.sort_by_cached_key(key),
        Direction::Descending => {
            records.sort_by_cached_key(|record| std::cmp::Reverse(key(record)))
        }
    }
}

pub(crate) fn network_amount(
    api: Runtime,
    world: World<'_>,
    net: &crate::network::Network,
    resource: &Resource,
    fuzzy: bool,
) -> Option<u64> {
    Some(
        aggregate_network(api, world, net)?
            .iter()
            .filter(|entry| {
                if fuzzy {
                    entry.resource.id == resource.id
                } else {
                    entry.resource == *resource
                }
            })
            .fold(0u64, |sum, entry| sum.saturating_add(entry.amount)),
    )
}
