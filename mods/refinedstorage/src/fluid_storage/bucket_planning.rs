use super::{
    BUCKET, BucketCell, BucketQuote, BucketTargets, Compound, ContainerMove, Endpoint,
    EntitySnapshot, External, LinkedBankQuote, LinkedCatalogueFluidProvider, LinkedFluidProvider,
    LinkedTank, LiveFluidQuote, Network, NetworkBucketPayment, PhysicalBucketProvider,
    PhysicalMeasure, RegisteredBucketPayer, Resource, Reverse, Runtime, Stack, World,
    external_bucket_witness, external_kept, external_tanks, linked_tanks, prepare_external,
    storage_policy, transfer,
};

impl BucketTargets {
    pub(super) fn linked_catalogue(
        api: Runtime,
        world: World<'_>,
        net: &Network,
        insert: bool,
        live: Option<LinkedCatalogueFluidProvider>,
    ) -> Option<Self> {
        let mut targets = Self::digital(storage_policy::targets(api, world, net, insert)?);
        if let Some(live) = live {
            let external = transfer::external_connections(world, net, insert);
            let mut compatible = external.into_iter().filter(|(endpoint, _)| {
                live.supports(world, endpoint.pos, endpoint.face)
                    && linked_tanks(world, *endpoint).is_some()
            });
            // Different physical aliases can describe the same archive or grouped Tank.
            // Until independent providers can supply their canonical IDs, keep one exact side.
            if let Some(one) = compatible.next()
                && compatible.next().is_none()
            {
                targets.external.push(one);
            }
        }
        Some(targets)
    }

    pub(super) fn prepare_linked(
        &self,
        world: World<'_>,
        live: Option<LinkedCatalogueFluidProvider>,
        movement: &ContainerMove,
        amount: u32,
        actor: &str,
    ) -> Option<(u32, LinkedBankQuote)> {
        let insert = movement.into_grid;
        let mut remaining = amount;
        let mut cells: Vec<BucketCell> = Vec::new();
        let mut tank = None;
        let mut provider_cells = 0;
        for provider in transfer::providers(&self.external, &self.digital, insert) {
            match provider {
                transfer::Provider::Digital(target) => {
                    if target.is_interface() || cells.iter().any(|cell| cell.site == target.site) {
                        continue;
                    }
                    let Some((before, replacement, (accepted, kept))) = target
                        .prepare_fluid_move_as(
                            world,
                            &movement.resource,
                            u64::from(remaining),
                            insert,
                            Some(actor),
                        )
                    else {
                        continue;
                    };
                    if insert && accepted != kept {
                        // Never translate a Void sink into a paid remote return.
                        return None;
                    }
                    remaining = remaining.checked_sub(u32::try_from(accepted).ok()?)?;
                    cells.push(BucketCell {
                        site: target.site,
                        before,
                        replacement,
                    });
                }
                transfer::Provider::Physical(endpoint, policy) => {
                    if movement.resource.components.is_empty()
                        && movement.resource.id.starts_with("minecraft:")
                        && !movement.plain_bucket()
                        || !policy.permits_fluid(&movement.resource, insert)
                        || !linked_tanks(world, endpoint)?.iter().any(|tank| {
                            let same = tank.fluid.as_ref().is_some_and(|known| {
                                known.id == movement.resource.id
                                    && if known.components.is_empty() {
                                        movement.resource.components.is_empty()
                                    } else {
                                        fastnbt::from_bytes::<Compound>(&known.components)
                                            .as_ref()
                                            .is_ok_and(|components| {
                                                components == &movement.resource.components
                                            })
                                    }
                            });
                            if insert {
                                (same || tank.fluid.is_none()) && tank.capacity > tank.amount
                            } else {
                                same && tank.amount > 0
                            }
                        })
                    {
                        continue;
                    }
                    let at = crate::network::neighbor(endpoint.pos, endpoint.face)?;
                    let station = world.entity_snapshot(at)?;
                    let before = world.entity_snapshot(endpoint.pos)?;
                    let LiveFluidQuote::Amount {
                        amount,
                        provider_cells: count,
                    } = live?.quote(
                        world,
                        LinkedFluidProvider {
                            target: (endpoint.pos, endpoint.face, &before),
                            fluid: &movement.fluid,
                            amount: remaining,
                            insert,
                        },
                    )
                    else {
                        // An advertised and currently eligible side refused, not an absent side.
                        return None;
                    };
                    provider_cells = count;
                    remaining = remaining.checked_sub(amount)?;
                    tank = Some(LinkedTank {
                        endpoint,
                        before,
                        amount,
                        station: BucketCell {
                            site: at,
                            replacement: station.nbt.clone(),
                            before: station,
                        },
                    });
                }
            }
            if remaining == 0 {
                break;
            }
        }
        // Two exact live route guards and optionally the External Storage station.
        let total = cells.len() + provider_cells + 2 + usize::from(tank.is_some());
        (remaining < amount && total <= moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS)
            .then_some((amount - remaining, LinkedBankQuote { cells, tank }))
    }

    pub(crate) fn digital(digital: Vec<storage_policy::Target>) -> Self {
        Self {
            digital,
            external: Vec::new(),
        }
    }

    pub(crate) fn network(
        api: Runtime,
        world: World<'_>,
        net: &Network,
        insert: bool,
    ) -> Option<Self> {
        Some(Self {
            digital: storage_policy::targets(api, world, net, insert)?,
            external: transfer::external_connections(world, net, insert),
        })
    }

    pub(crate) fn has_capacity(&self, world: World<'_>) -> bool {
        self.digital.iter().any(|target| {
            target
                .fluid_capacity(world)
                .is_some_and(|capacity| capacity > 0)
        }) || self.external.iter().any(|(endpoint, _)| {
            world.entity_snapshot(endpoint.pos).is_some()
                && external_tanks(world, *endpoint).is_some()
        })
    }

    /// Plan one whole bucket across digital storage and opted-in sided tanks.
    /// Every changed owner is included in the same player transaction.
    pub(crate) fn prepare(
        &self,
        world: World<'_>,
        resource: &Resource,
        insert: bool,
        actor: Option<&str>,
    ) -> Option<Vec<BucketCell>> {
        let quote = self.prepare_amount(world, resource, BUCKET as u32, insert, actor)?;
        (u64::from(quote.accepted) == BUCKET).then_some(quote.cells)
    }

    /// Plan the exact plain bucket, preserving provider priority and composing
    /// the owner-supplied debit when both resources share one physical cell.
    pub(super) fn pay_empty_bucket(
        &self,
        api: Runtime,
        world: World<'_>,
        item: &Stack,
        actor: &str,
        cells: &mut Vec<BucketCell>,
        physical: PhysicalBucketProvider,
    ) -> Option<NetworkBucketPayment> {
        for provider in transfer::providers(&self.external, &self.digital, false) {
            let target = match provider {
                transfer::Provider::Digital(target) => target,
                transfer::Provider::Physical(endpoint, policy) => {
                    if matches!(physical, PhysicalBucketProvider::None)
                        || !policy.permits_item(item, false)
                    {
                        continue;
                    }
                    let registered = matches!(
                        physical,
                        PhysicalBucketProvider::MonitorRegistered
                            | PhysicalBucketProvider::LocalCatalogueRegistered
                            | PhysicalBucketProvider::LinkedRegistered
                    )
                    .then(|| world.entity_snapshot(endpoint.pos))
                    .flatten();
                    if let Some(before) = registered {
                        if !api
                            .containers
                            .has_handler(world, endpoint.pos, endpoint.face)
                        {
                            if matches!(physical, PhysicalBucketProvider::LocalCatalogueRegistered)
                            {
                                return None;
                            }
                            continue;
                        }
                        // A signal outside this cohort cannot be fenced by the saved image.
                        if policy.redstone != storage_policy::Redstone::Ignore {
                            return None;
                        }
                        let quote = if matches!(
                            physical,
                            PhysicalBucketProvider::MonitorRegistered
                                | PhysicalBucketProvider::LocalCatalogueRegistered
                        ) {
                            crate::fluid_processing::monitor_bucket_quote(
                                world, endpoint, before, item,
                            )
                        } else {
                            crate::fluid_processing::linked_bucket_quote(api, world, endpoint)
                        };
                        let crate::fluid_processing::LinkedBucketQuote::Slot { before, slot } =
                            quote?
                        else {
                            if matches!(physical, PhysicalBucketProvider::LocalCatalogueRegistered)
                            {
                                return None;
                            }
                            continue;
                        };
                        let guard = external_bucket_witness(api, world, endpoint, policy)?;
                        if cells
                            .iter()
                            .any(|cell| cell.site == guard.site || cell.site == endpoint.pos)
                        {
                            return None;
                        }
                        cells.push(guard);
                        return Some(NetworkBucketPayment::Registered(RegisteredBucketPayer {
                            endpoint,
                            before,
                            slot,
                        }));
                    }
                    if matches!(physical, PhysicalBucketProvider::LocalCatalogueRegistered) {
                        return None;
                    }
                    if matches!(physical, PhysicalBucketProvider::LinkedRegistered) {
                        continue;
                    }
                    use crate::item_exchange::{Change, ExternalSlots};
                    let (logical, change) =
                        if matches!(physical, PhysicalBucketProvider::LegacyCatalogue)
                            && world.entity_snapshot(endpoint.pos).is_some()
                        {
                            if !api
                                .containers
                                .has_handler(world, endpoint.pos, endpoint.face)
                            {
                                continue;
                            }
                            let Some(paid) =
                                crate::fluid_processing::bucket_quote(api, world, endpoint)?
                            else {
                                continue;
                            };
                            (
                                None,
                                Change::Entity {
                                    site: endpoint.pos,
                                    before: paid.before,
                                    replacement: paid.replacement,
                                },
                            )
                        } else {
                            let Some(slots) = ExternalSlots::open_readonly(api, world, endpoint)
                            else {
                                continue;
                            };
                            let Some(result) = (0..slots.size).find_map(|logical| {
                                let (_, moved, edit) =
                                    slots.plan(logical, policy, item, 1, false, false)?;
                                (moved == 1).then_some((Some(logical), edit))
                            }) else {
                                continue;
                            };
                            result
                        };
                    let guard = external_bucket_witness(api, world, endpoint, policy)?;
                    let bridge = guard.site;
                    let limit = moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
                    if cells.len() >= limit || cells.iter().any(|cell| cell.site == bridge) {
                        return None;
                    }
                    match change {
                        Change::Slot {
                            state,
                            slot,
                            expected,
                            ..
                        } => {
                            cells.push(guard);
                            return Some(NetworkBucketPayment::Native {
                                endpoint,
                                state,
                                slot,
                                expected,
                            });
                        }
                        Change::Entity {
                            site,
                            before,
                            replacement,
                        } => {
                            if site == bridge
                                || !crate::item_exchange::changed_image(&before.nbt, &replacement)
                            {
                                return None;
                            }
                            if let Some(cell) = cells.iter_mut().find(|cell| cell.site == site) {
                                if cell.before.state != before.state
                                    || cell.before.incarnation != before.incarnation
                                    || cell.before.nbt != before.nbt
                                {
                                    return None;
                                }
                                let staged = EntitySnapshot {
                                    nbt: cell.replacement.clone(),
                                    ..before
                                };
                                // This requires a second real provider quote based
                                // on the already planned fluid edit, not the saved image.
                                cell.replacement =
                                    ExternalSlots::open_readonly(api, world, endpoint)?
                                        .extract_one_from_image(&staged, logical?, item)?;
                            } else {
                                if cells.len() + 2 > limit {
                                    return None;
                                }
                                cells.push(BucketCell {
                                    site,
                                    before,
                                    replacement,
                                });
                            }
                            cells.push(guard);
                            return Some(NetworkBucketPayment::Cells);
                        }
                    }
                }
            };
            if let Some(cell) = cells.iter_mut().find(|cell| cell.site == target.site) {
                if let Some(replacement) = target.extract_one_from_staged(
                    world,
                    &cell.before,
                    &cell.replacement,
                    item,
                    actor,
                ) {
                    cell.replacement = replacement;
                    return Some(NetworkBucketPayment::Cells);
                }
                continue;
            }
            let Some((before, replacement, moved)) =
                target.prepare_move_as(world, item, 1, false, Some(actor))
            else {
                continue;
            };
            if moved.accepted != 1
                || cells.len() >= moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
            {
                return None;
            }
            cells.push(BucketCell {
                site: target.site,
                before,
                replacement,
            });
            return Some(NetworkBucketPayment::Cells);
        }
        None
    }

    /// Plan up to the offered quantity; ordinary buckets still require all of
    /// it. A registered container may accept a partial transfer or have a
    /// smaller native unit (for example, one 125 mB Paint Pitcher level).
    pub(super) fn prepare_amount(
        &self,
        world: World<'_>,
        resource: &Resource,
        amount: u32,
        insert: bool,
        actor: Option<&str>,
    ) -> Option<BucketQuote> {
        self.prepare_accounted(world, resource, amount, insert, actor, false)
    }

    fn prepare_accounted(
        &self,
        world: World<'_>,
        resource: &Resource,
        amount: u32,
        insert: bool,
        actor: Option<&str>,
        confirm_retained: bool,
    ) -> Option<BucketQuote> {
        enum Target<'a> {
            Digital(&'a storage_policy::Target),
            External(Endpoint, &'a External),
        }
        let mut targets: Vec<_> = self
            .digital
            .iter()
            .map(|target| {
                let priority = if insert {
                    target.policy.insert_priority
                } else {
                    target.policy.extract_priority
                };
                (priority, Target::Digital(target))
            })
            .chain(self.external.iter().map(|(endpoint, policy)| {
                (policy.priority(insert), Target::External(*endpoint, policy))
            }))
            .collect();
        targets.sort_by_key(|(priority, _)| Reverse(*priority));

        let mut remaining = u64::from(amount);
        let mut retained = 0u64;
        let mut cells: Vec<BucketCell> = Vec::new();
        let mut physical = PhysicalMeasure::None;
        for (_, target) in targets {
            let (site, endpoint) = match &target {
                Target::Digital(target) => (target.site, None),
                Target::External(endpoint, _) => (endpoint.pos, Some(*endpoint)),
            };
            if cells.iter().any(|cell| cell.site == site) {
                continue;
            }
            let edit = match target {
                Target::Digital(target) => {
                    target.prepare_fluid_move_as(world, resource, remaining, insert, actor)
                }
                Target::External(endpoint, policy) => {
                    if !policy.permits_fluid(resource, insert) {
                        continue;
                    }
                    prepare_external(
                        world,
                        endpoint,
                        resource,
                        u32::try_from(remaining).ok()?,
                        insert,
                    )
                    .map(|(before, replacement, accepted)| {
                        let kept = if confirm_retained
                            && insert
                            && u32::try_from(accepted).is_ok_and(|amount| {
                                external_kept(
                                    world,
                                    endpoint,
                                    &before,
                                    &replacement,
                                    resource,
                                    amount,
                                ) == Some(())
                            }) {
                            accepted
                        } else {
                            0
                        };
                        (before, replacement, (accepted, kept))
                    })
                }
            };
            let Some((before, replacement, (accepted, kept))) = edit else {
                continue;
            };
            if cells.len() == moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
                return None;
            }
            remaining = remaining.checked_sub(accepted)?;
            retained = retained.checked_add(kept)?;
            if !insert
                && accepted != 0
                && let Some(endpoint) = endpoint
            {
                physical.record(endpoint, u32::try_from(accepted).ok()?);
            }
            cells.push(BucketCell {
                site,
                before,
                replacement,
            });
            if remaining == 0 {
                break;
            }
        }
        let accepted = amount.checked_sub(u32::try_from(remaining).ok()?)?;
        (accepted > 0).then_some(BucketQuote {
            accepted,
            retained: u32::try_from(retained).ok()?,
            cells,
            physical,
        })
    }

    /// Manual fluid returns enter the same in-flight output route as Importers:
    /// an expected child resource is used before general storage, while a root
    /// is only credited for a quantity that a bank keeps. The caller settles
    /// these edits together with the exact transformed player container.
    pub(super) fn prepare_processing_return(
        &self,
        world: World<'_>,
        net: &Network,
        resource: &Resource,
        amount: u32,
        actor: &str,
        simulate_storage_first: bool,
    ) -> Option<BucketQuote> {
        let arrivals = crate::fluid_processing::ResourceReceipts::plan(
            world,
            net,
            crate::autocrafting::Resource::Fluid(resource.clone()),
            amount,
        );
        let left = arrivals.unclaimed();
        // Fabric TransferHelper first simulates the Root as ordinary storage.
        // Its beforeInsert listeners intercept only execution, so a linked
        // plain bucket that fails the whole native simulation pays nothing.
        if simulate_storage_first
            && left != amount
            && self
                .prepare_amount(world, resource, amount, true, None)?
                .accepted
                != amount
        {
            return None;
        }
        let mut bank = if left == 0 {
            BucketQuote::default()
        } else {
            self.prepare_accounted(
                world,
                resource,
                left,
                true,
                Some(actor),
                arrivals.observed(),
            )
            .unwrap_or_default()
        };
        let intercepted = amount.checked_sub(left)?;
        bank.accepted = intercepted.checked_add(bank.accepted)?;
        if bank.accepted == 0 {
            return None;
        }
        let room =
            moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS.checked_sub(bank.cells.len())?;
        bank.cells.extend(arrivals.finish(bank.retained, room)?);
        // A routed intermediate is retained by its task instead of a disk.
        // Voided storage still does not count toward a paid fluid receipt.
        bank.retained = intercepted.checked_add(bank.retained)?;
        Some(bank)
    }
}
