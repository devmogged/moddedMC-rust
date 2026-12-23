//! Settle sided fluids with their owning digital or linked physical bank.
use moddedmc_api::{
    Pos,
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    containers::{LinkedFluidProvider, require_linked_catalogue_fluid_provider},
    content::{EntitySnapshot, UNLOADED_STATE, World},
    fluid_world::{self, LinkedNativeFluidCell, LiveFluidQuote},
    multi_entity_cas::Participant,
    services::{
        fluid_handlers::{self, FluidHandlers},
        item_fluid,
    },
};

use crate::{
    Runtime, autocrafting,
    bridge::OutboundTarget,
    fluid_storage::{BUCKET, BucketCell, Resource},
    network::Network,
    regulator, request,
    storage_policy::Target,
    transfer::{self, Endpoint, Port, Upgrade},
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

pub(crate) struct TaskFluidAdmission<'a> {
    pub provider: &'a EntitySnapshot,
    pub fluid: item_fluid::Fluid,
    pub amount: u32,
    pub footprint: usize,
}

fn task_fluid_admission(
    provider: &EntitySnapshot,
    fluid: item_fluid::Fluid,
    quote: fluid_world::LiveFluidQuote,
) -> Option<Option<TaskFluidAdmission<'_>>> {
    use fluid_world::LiveFluidQuote;
    match quote {
        LiveFluidQuote::Unsupported => None,
        LiveFluidQuote::Refused => Some(None),
        LiveFluidQuote::Amount {
            amount,
            provider_cells,
        } => Some(Some(TaskFluidAdmission {
            provider,
            fluid,
            amount,
            footprint: provider_cells,
        })),
    }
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

    /// See an ordinary owning bank through its explicit stock view. The view
    /// distinguishes aliases; the live transfer quote proves this side can
    /// actually pay its exact typed fluid, not just name it on a display.
    pub(crate) fn task_live_extract(
        &self,
        key: &Resource,
        limit: u32,
    ) -> Option<Option<(Pos, TaskFluidAdmission<'_>)>> {
        use fluid_world::KnownFluidStock;
        let provider = self.provider.as_ref()?;
        let fluid = crate::fluid_storage::as_provider_fluid(key)?;
        let target = (self.endpoint.pos, self.endpoint.face, provider);
        let (bank, stock) = match fluid_world::require_stock_view().ok()?.read(
            self.world,
            self.world,
            (self.endpoint.pos, self.endpoint.face, provider.state),
            Some(provider),
            &fluid,
        ) {
            KnownFluidStock::Unsupported => return None,
            KnownFluidStock::Refused => return Some(None),
            KnownFluidStock::Loaded { bank, amount } => (bank, amount),
        };
        let limit = limit.min(stock);
        if limit == 0 {
            return Some(None);
        }
        let quote = fluid_world::require_live_provider_transfer()
            .ok()?
            .quote(self.world, target, &fluid, limit, false);
        task_fluid_admission(provider, fluid, quote).map(|found| found.map(|quote| (bank, quote)))
    }

    /// A return uses positive retained space, never ordinary accepted input.
    pub(crate) fn task_live_return(
        &self,
        key: &Resource,
        limit: u32,
    ) -> Option<Option<TaskFluidAdmission<'_>>> {
        let provider = self.provider.as_ref()?;
        let fluid = crate::fluid_storage::as_provider_fluid(key)?;
        let target = (self.endpoint.pos, self.endpoint.face, provider);
        let quote = fluid_world::require_live_retained_provider_transfer()
            .ok()?
            .quote(self.world, target, &fluid, limit);
        task_fluid_admission(provider, fluid, quote)
    }

    pub(crate) fn task_live_stock(&self) -> Vec<(Resource, Option<(Pos, u32)>)> {
        let mut stock = Vec::new();
        for key in self.tanks.iter().filter_map(|tank| tank.resource.as_ref()) {
            if !key.valid() || stock.iter().any(|(shown, _)| shown == key) {
                continue;
            }
            if let Some(quote) = self.task_live_extract(key, u32::MAX) {
                stock.push((key.clone(), quote.map(|(bank, quote)| (bank, quote.amount))));
            }
        }
        stock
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
        live: &[Resource],
    ) {
        let mut offered = Vec::new();
        for tank in &self.tanks {
            let Some(key) = tank.resource.as_ref() else {
                continue;
            };
            if !key.valid()
                || offered.contains(&key)
                || live.contains(key)
                || !policy.allows_fluid(key)
            {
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
        if let Some(paid) =
            self.exchange_live_provider(digital, resource, limit, into_digital, notify)
        {
            return paid;
        }
        let Endpoint { pos, face } = self.endpoint;
        let banks = BankPlan {
            world: self.world,
            digital,
            notify,
            reserved: usize::from(self.provider.is_some()),
            require_kept: false,
        };
        let Some((moved, edits)) = with_sided_amount(
            limit,
            |amount| self.quote(resource, amount, into_digital),
            |amount| self.distribute(&banks, resource, amount, into_digital),
        ) else {
            return false;
        };
        let components = if resource.components.is_empty() {
            Vec::new()
        } else if let Ok(bytes) = fastnbt::to_bytes(&resource.components) {
            bytes
        } else {
            return false;
        };
        let participants = participants(&edits);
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

    /// Once a live provider owns this face, no smaller-quote rejection or
    /// stale commit may fall through to the older single-cell lender.
    fn exchange_live_provider(
        &self,
        digital: &[Target],
        resource: &Resource,
        limit: u32,
        into_digital: bool,
        notify: Option<&Network>,
    ) -> Option<bool> {
        use fluid_world::LiveFluidOutcome;

        let before = self.provider.as_ref()?;
        let transfer = fluid_world::require_live_provider_transfer().ok()?;
        let Some(fluid) = crate::fluid_storage::as_provider_fluid(resource) else {
            return Some(false);
        };
        let target = (self.endpoint.pos, self.endpoint.face, before);
        let insert = !into_digital;
        let quote = |limit| transfer.quote(self.world, target, &fluid, limit, insert);
        let (amount, edits) = match plan_live_offer(limit, 0, quote, |amount, reserved| {
            let banks = BankPlan {
                world: self.world,
                digital,
                notify,
                reserved,
                require_kept: false,
            };
            self.distribute(&banks, resource, amount, into_digital)
        }) {
            LiveOffer::Unsupported => return None,
            LiveOffer::Refused => return Some(false),
            LiveOffer::Ready(amount, edits) => (amount, edits),
        };
        Some(matches!(
            transfer.compare(
                self.world,
                target,
                &fluid,
                amount,
                insert,
                &participants(&edits)
            ),
            LiveFluidOutcome::Applied
        ))
    }

    fn quote(&self, resource: &Resource, limit: u32, into_digital: bool) -> u32 {
        let Endpoint { pos, face } = self.endpoint;
        if limit == 0 {
            return 0;
        }
        if resource.components.is_empty() {
            let offered = if into_digital {
                self.handlers
                    .extract(self.world, pos, face, &resource.id, limit, true)
            } else {
                self.handlers
                    .insert(self.world, pos, face, &resource.id, limit, true)
            };
            // A real registered tank may expose a logical output that has no
            // world-fluid registry ID (for example, Builder's Tea in a Basin).
            // Only exact extraction from such a live provider can fall back to
            // the owner's pure plan. Ordinary world/legacy refusal and all
            // componentless insert admission retain their existing behavior.
            if offered != 0
                || !into_digital
                || self.provider.is_none()
                || !fluid_world::require_registry()
                    .ok()
                    .is_some_and(|registry| registry.registry_id(&resource.id).is_none())
            {
                return offered;
            }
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
        let components = if resource.components.is_empty() {
            Vec::new()
        } else if let Ok(components) = fastnbt::to_bytes(&resource.components) {
            components
        } else {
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
        bank_world: World<'_>,
        digital: &[Target],
        resource: &Resource,
        amount: u32,
        into_digital: bool,
        reserved: usize,
    ) -> (Vec<BucketCell>, u32, u32) {
        let mut cells = Vec::<BucketCell>::new();
        let mut remaining = amount;
        let mut committed = 0;
        let max = MAX_MULTI_ENTITY_CAS_PARTICIPANTS.saturating_sub(reserved);
        let local = self.world.dimension_id() == bank_world.dimension_id();
        let actor = if into_digital {
            IMPORTER_ACTOR
        } else {
            EXPORTER_ACTOR
        };
        for target in digital {
            if remaining == 0 || cells.len() == max {
                break;
            }
            if (local && target.site == self.endpoint.pos)
                || (!local && target.is_interface())
                || cells.iter().any(|cell| cell.site == target.site)
            {
                continue;
            }
            let Some((before, mut replacement, (accepted, stored))) = target.prepare_fluid_move_as(
                bank_world,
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

    fn exchange_linked(
        &self,
        banks: &LinkedBanks<'_, '_>,
        resource: &Resource,
        limit: u32,
        into_digital: bool,
    ) -> bool {
        if self.provider.is_some() {
            // A registered local Tank needs the explicitly negotiated provider
            // plan. Refusal must not retry through the native Cauldron path.
            return self.exchange_linked_local_provider(banks, resource, limit, into_digital)
                == Some(true);
        }
        // A native world transition can be rechecked in the receiver tick.
        // Do not use this route to call a foreign registered fluid provider.
        if !self.link_admits(resource) {
            return false;
        }
        if let Some(paid) = self.exchange_linked_provider(banks, resource, limit, into_digital) {
            return paid;
        }
        let Ok(transfer) = fluid_world::require_linked_fluid_transfer() else {
            return false;
        };
        let plan = BankPlan {
            world: banks.world,
            digital: banks.digital,
            notify: into_digital.then_some(banks.network),
            reserved: 1 + banks.local.len() + banks.remote.len(),
            require_kept: false,
        };
        let Some((moved, mut edits)) = with_sided_amount(
            limit,
            |amount| self.quote(resource, amount, into_digital),
            |amount| self.distribute(&plan, resource, amount, into_digital),
        ) else {
            return false;
        };
        let Some(local) = unchanged(self.world, &banks.local) else {
            return false;
        };
        let Some(remote) = unchanged(banks.world, &banks.remote) else {
            return false;
        };
        if remote
            .iter()
            .any(|guard| edits.iter().any(|cell| cell.site == guard.site))
        {
            return false;
        }
        edits.extend(remote);
        transfer.compare_native_cell(
            self.world,
            fluid_world::LinkedNativeFluidCell {
                position: self.endpoint.pos,
                face: self.endpoint.face,
                expected_state: self.state,
                fluid: &resource.id,
                amount: moved,
                insert: !into_digital,
            },
            &participants(&local),
            banks.world,
            &participants(&edits),
        )
    }

    /// The provider is on the actual ticking machine's side. Its own exact
    /// plan and the distant owned digital cells pay together or not at all.
    fn exchange_linked_local_provider(
        &self,
        banks: &LinkedBanks<'_, '_>,
        resource: &Resource,
        limit: u32,
        into_digital: bool,
    ) -> Option<bool> {
        let before = self.provider.as_ref()?;
        let transfer = fluid_world::require_linked_local_fluid_provider().ok()?;
        let quote = require_linked_catalogue_fluid_provider().ok()?;
        if !banks.nearby.is_empty() || transfer::has_unplanned_external(banks.world, banks.network)
        {
            return None;
        }
        let fluid = crate::fluid_storage::as_provider_fluid(resource)?;
        let local = unchanged(self.world, &banks.local)?;
        let remote = unchanged(banks.world, &banks.remote)?;
        let provider = |amount| LinkedFluidProvider {
            target: (self.endpoint.pos, self.endpoint.face, before),
            fluid: &fluid,
            amount,
            insert: !into_digital,
        };
        let LiveOffer::Ready(amount, mut edits) = plan_live_offer(
            limit,
            local.len() + remote.len(),
            |amount| quote.quote(self.world, provider(amount)),
            |amount, reserved| {
                let plan = BankPlan {
                    world: banks.world,
                    digital: banks.digital,
                    notify: into_digital.then_some(banks.network),
                    reserved,
                    require_kept: true,
                };
                self.distribute(&plan, resource, amount, into_digital)
            },
        ) else {
            return Some(false);
        };
        if edits.is_empty()
            || remote
                .iter()
                .any(|guard| edits.iter().any(|cell| cell.site == guard.site))
        {
            return Some(false);
        }
        edits.extend(remote);
        Some(transfer.compare(
            self.world,
            provider(amount),
            &participants(&local),
            banks.world,
            &participants(&edits),
        ))
    }

    /// A linked provider may settle one whole native Cauldron exchange
    /// only through its own pure opted-in plan. An admitted but stale quote
    /// never falls through to a lower-priority digital payment.
    fn exchange_linked_provider(
        &self,
        banks: &LinkedBanks<'_, '_>,
        resource: &Resource,
        limit: u32,
        into_provider: bool,
    ) -> Option<bool> {
        let transfer = fluid_world::require_linked_cauldron_provider().ok()?;
        let quote = require_linked_catalogue_fluid_provider().ok()?;
        let amount = BUCKET as u32;
        if !banks.nearby.is_empty()
            || limit < amount
            || self.quote(resource, amount, into_provider) != amount
        {
            return None;
        }
        let external = transfer::external_connections(banks.world, banks.network);
        let mut matches = external.iter().filter(|(at, policy)| {
            (if into_provider {
                policy.can_insert
            } else {
                policy.can_extract
            }) && policy.allows_fluid(resource)
                && quote.supports(banks.world, at.pos, at.face)
        });
        let (endpoint, policy) = matches.next()?;
        if matches.next().is_some() {
            // This operation has just one canonical physical bank. Multiple
            // advertised faces are not independent payments by assumption.
            return None;
        }
        let wanted = transfer::Provider::Physical(*endpoint, policy).order(into_provider);
        if banks.digital.iter().any(|bank| {
            !bank.is_interface() && transfer::Provider::Digital(bank).order(into_provider) <= wanted
        }) {
            // A higher-priority owned bank still takes the proved original
            // route; this path does not split the operation across providers.
            return None;
        }
        if into_provider
            && crate::fluid_processing::ResourceReceipts::plan(
                banks.world,
                banks.network,
                autocrafting::Resource::Fluid(resource.clone()),
                amount,
            )
            .unclaimed()
                != amount
        {
            // A live processing receipt must be part of the existing digital
            // path rather than being silently spent as ordinary Tank storage.
            return None;
        }
        let paid = (|| {
            let before = banks.world.entity_snapshot(endpoint.pos)?;
            let station = crate::network::neighbor(endpoint.pos, endpoint.face)?;
            let local = unchanged(self.world, &banks.local)?;
            let remote = unchanged(banks.world, &[banks.remote[0], banks.remote[1], station])?;
            let fluid = crate::fluid_storage::as_provider_fluid(resource)?;
            let provider = || LinkedFluidProvider {
                target: (endpoint.pos, endpoint.face, &before),
                fluid: &fluid,
                amount,
                insert: into_provider,
            };
            let LiveFluidQuote::Amount {
                amount: accepted,
                provider_cells,
            } = quote.quote(banks.world, provider())
            else {
                return None;
            };
            if accepted != amount
                || 1 + local.len() + remote.len() + provider_cells
                    > MAX_MULTI_ENTITY_CAS_PARTICIPANTS
            {
                return None;
            }
            transfer
                .compare(
                    self.world,
                    LinkedNativeFluidCell {
                        position: self.endpoint.pos,
                        face: self.endpoint.face,
                        expected_state: self.state,
                        fluid: &resource.id,
                        amount,
                        insert: !into_provider,
                    },
                    &participants(&local),
                    banks.world,
                    &participants(&remote),
                    provider(),
                )
                .then_some(())
        })();
        Some(paid.is_some())
    }

    fn link_admits(&self, resource: &Resource) -> bool {
        self.provider.is_none()
            && resource.components.is_empty()
            && matches!(resource.id.as_str(), "minecraft:water" | "minecraft:lava")
    }

    /// Plan every consequence of one sized offer before touching the physical
    /// source. A dispatched child may keep its measured return before storage;
    /// a root credits only the quantity actually retained after admission.
    fn distribute(
        &self,
        banks: &BankPlan<'_, '_>,
        resource: &Resource,
        amount: u32,
        into_digital: bool,
    ) -> (Vec<BucketCell>, u32) {
        let receipts = banks.notify.map(|net| {
            crate::fluid_processing::ResourceReceipts::plan(
                banks.world,
                net,
                crate::autocrafting::Resource::Fluid(resource.clone()),
                amount,
            )
        });
        let unclaimed = receipts.as_ref().map_or(amount, |plan| plan.unclaimed());
        let (mut edits, moved, stored) = self.prepare(
            banks.world,
            banks.digital,
            resource,
            unclaimed,
            into_digital,
            banks.reserved,
        );
        if banks.require_kept && moved != stored {
            // The linked provider still requires a real kept or reserved
            // amount. A voiding destination is not a paid receipt.
            return (Vec::new(), 0);
        }
        if let Some(receipts) = receipts {
            let room = MAX_MULTI_ENTITY_CAS_PARTICIPANTS
                .saturating_sub(banks.reserved)
                .saturating_sub(edits.len());
            let Some(task_edits) = receipts.finish(stored, room) else {
                return (Vec::new(), 0);
            };
            edits.extend(task_edits);
        }
        (edits, moved + (amount - unclaimed))
    }
}

enum LiveOffer {
    Unsupported,
    Refused,
    Ready(u32, Vec<BucketCell>),
}

/// Match the actual sided quote and digital capacity together. Provider
/// cells and unchanged route witnesses share the one journal's cell limit.
fn plan_live_offer(
    limit: u32,
    guards: usize,
    quote: impl Fn(u32) -> LiveFluidQuote,
    distribute: impl Fn(u32, usize) -> (Vec<BucketCell>, u32),
) -> LiveOffer {
    let (available, provider) = match quote(limit) {
        LiveFluidQuote::Unsupported => return LiveOffer::Unsupported,
        LiveFluidQuote::Refused => return LiveOffer::Refused,
        LiveFluidQuote::Amount {
            amount,
            provider_cells,
        } => (amount, provider_cells),
    };
    let Some(reserved) = provider
        .checked_add(guards)
        .filter(|&total| provider != 0 && total <= MAX_MULTI_ENTITY_CAS_PARTICIPANTS)
    else {
        return LiveOffer::Refused;
    };
    let narrower = |amount| match quote(amount) {
        LiveFluidQuote::Amount {
            amount,
            provider_cells,
        } if (1..=provider).contains(&provider_cells) => amount,
        _ => 0,
    };
    match_sided_offer(limit, available, narrower, |amount| {
        distribute(amount, reserved)
    })
    .map_or(LiveOffer::Refused, |(amount, edits)| {
        LiveOffer::Ready(amount, edits)
    })
}

struct BankPlan<'a, 'w> {
    world: World<'w>,
    digital: &'a [Target],
    notify: Option<&'a Network>,
    reserved: usize,
    require_kept: bool,
}

pub(crate) struct LinkedBanks<'a, 'w> {
    pub world: World<'w>,
    pub network: &'a Network,
    pub digital: &'a [Target],
    pub nearby: &'a [OutboundTarget],
    pub local: [Pos; 2],
    pub remote: [Pos; 2],
}

impl LinkedBanks<'_, '_> {
    pub(crate) fn import(
        &self,
        api: Runtime,
        world: World<'_>,
        endpoint: Endpoint,
        port: &Port,
    ) -> bool {
        let Some(source) = Sided::open(api, world, endpoint) else {
            return false;
        };
        import_from(&source, port, |key, limit| {
            source.exchange_linked(self, key, limit, true)
        })
    }

    pub(crate) fn export(
        &self,
        api: Runtime,
        world: World<'_>,
        endpoint: Endpoint,
        port: &Port,
        filter: Option<&Resource>,
    ) -> Option<crate::export_status::Status> {
        let target = Sided::open(api, world, endpoint)?;
        export_to(
            &target,
            self.world,
            self.digital,
            port,
            filter,
            |key, limit| target.exchange_linked(self, key, limit, false),
            |key, needed, autocraft, refused| {
                use crate::export_status::Status;
                if !target.link_admits(key)
                    || fluid_world::require_linked_fluid_transfer().is_err()
                    || transfer::has_unplanned_external(self.world, self.network)
                {
                    return None;
                }
                let missing = self
                    .digital
                    .iter()
                    .all(|cell| fluid_absent(self.world, cell, key, port.fuzzy))
                    && self
                        .nearby
                        .iter()
                        .all(|cell| fluid_absent(world, &cell.target, key, port.fuzzy));
                if missing {
                    return Some(if autocraft {
                        Status::from_request(request::ensure_resource(
                            api,
                            self.world,
                            self.network.controller,
                            self.network,
                            &autocrafting::Resource::Fluid(key.clone()),
                            needed,
                        ))
                    } else {
                        Status::Missing
                    });
                }
                let available = self
                    .digital
                    .iter()
                    .any(|cell| fluid_present(self.world, cell, key, port.fuzzy))
                    || self
                        .nearby
                        .iter()
                        .any(|cell| fluid_present(world, &cell.target, key, port.fuzzy));
                (available && refused).then_some(Status::Refused)
            },
        )
    }
}

fn participants(cells: &[BucketCell]) -> Vec<Participant<'_>> {
    cells
        .iter()
        .map(|cell| Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        })
        .collect()
}

fn unchanged(world: World<'_>, positions: &[Pos]) -> Option<Vec<BucketCell>> {
    positions
        .iter()
        .map(|&site| {
            let before = world.entity_snapshot(site)?;
            Some(BucketCell {
                site,
                replacement: before.nbt.clone(),
                before,
            })
        })
        .collect()
}

/// A world cell may only support particular fluid amounts. Match the same
/// physical quantity against digital capacity again before committing either.
fn with_sided_amount<Plan>(
    limit: u32,
    quote: impl Fn(u32) -> u32,
    prepare: impl Fn(u32) -> (Plan, u32),
) -> Option<(u32, Plan)> {
    match_sided_offer(limit, quote(limit), quote, prepare)
}

/// Reuse a genuine first provider quote rather than walking the same fluid
/// cohort twice. A bank's shorter offer must still fit the provider exactly.
fn match_sided_offer<Plan>(
    limit: u32,
    available: u32,
    quote: impl Fn(u32) -> u32,
    prepare: impl Fn(u32) -> (Plan, u32),
) -> Option<(u32, Plan)> {
    if available == 0 || available > limit {
        return None;
    }
    let (plan, moved) = prepare(available);
    if moved == 0 || moved > available {
        return None;
    }
    if moved == available {
        return Some((moved, plan));
    }
    let exact = quote(moved);
    if exact == moved {
        return Some((moved, plan));
    }
    if exact == 0 || exact > moved {
        return None;
    }
    let (plan, moved) = prepare(exact);
    (moved == exact).then_some((moved, plan))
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
    import_from(&source, port, |key, limit| {
        source.exchange(digital, key, limit, true, Some(net))
    })
}

fn import_from(
    source: &Sided<'_>,
    port: &Port,
    mut exchange: impl FnMut(&Resource, u32) -> bool,
) -> bool {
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
        exchange(resource, limit)
    })
}

pub(crate) fn export(
    api: Runtime,
    world: World<'_>,
    target: Endpoint,
    digital: &[Target],
    port: &Port,
    filter: Option<&Resource>,
    observe: impl FnOnce(&Resource, u64, bool, bool) -> Option<crate::export_status::Status>,
) -> Option<crate::export_status::Status> {
    let target = Sided::open(api, world, target)?;
    export_to(
        &target,
        world,
        digital,
        port,
        filter,
        |key, limit| target.exchange(digital, key, limit, false, None),
        observe,
    )
}

/// Absence must be measured from the exact live cell; a failed move alone
/// could mean the target refused existing stock, or a source is unreadable.
pub(crate) fn fluid_absent(world: World<'_>, cell: &Target, key: &Resource, fuzzy: bool) -> bool {
    cell.fluid_records(world).is_some_and(|records| {
        !records.iter().any(|record| {
            record.amount > 0
                && if fuzzy {
                    record.resource.id == key.id
                } else {
                    record.resource == *key
                }
        })
    })
}

pub(crate) fn fluid_present(world: World<'_>, cell: &Target, key: &Resource, fuzzy: bool) -> bool {
    cell.fluid_records(world).is_some_and(|records| {
        records.iter().any(|record| {
            record.amount > 0
                && if fuzzy {
                    record.resource.id == key.id
                } else {
                    record.resource == *key
                }
        })
    })
}

fn export_to(
    target: &Sided<'_>,
    bank_world: World<'_>,
    digital: &[Target],
    port: &Port,
    filter: Option<&Resource>,
    mut exchange: impl FnMut(&Resource, u32) -> bool,
    observe: impl FnOnce(&Resource, u64, bool, bool) -> Option<crate::export_status::Status>,
) -> Option<crate::export_status::Status> {
    use crate::export_status::Status;
    let quota = BUCKET * u64::from(port.rate());
    let needed = |resource: &Resource| {
        let desired = regulator::desired_fluid(&port.upgrades, resource);
        if desired == 0 {
            quota
        } else {
            desired.saturating_sub(target.amount(resource))
        }
    };
    let mut send = |resource: &Resource| exchange(resource, needed(resource).min(quota) as u32);
    let sent = if let Some(filter) = filter.filter(|_| !port.fuzzy) {
        send(filter)
    } else {
        let mut attempted = Vec::<Resource>::new();
        let local = target.world.dimension_id() == bank_world.dimension_id();
        digital
            .iter()
            .filter(|cell| local || !cell.is_interface())
            .filter_map(|cell| cell.fluid_records(bank_world))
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
    };
    if sent {
        return Some(Status::Exported);
    }
    let filter = filter.filter(|key| key.valid())?;
    let needed = needed(filter);
    if needed == 0 {
        return Some(Status::Neutral);
    }
    let autocraft = port
        .upgrades
        .iter()
        .any(|item| item.id == Upgrade::Autocrafting.id());
    let has_room = target.tanks.iter().any(|tank| {
        tank.amount < tank.capacity
            && tank
                .resource
                .as_ref()
                .is_none_or(|contents| contents == filter)
    });
    let refused =
        !port.fuzzy && (!has_room || target.quote(filter, needed.min(quota) as u32, false) == 0);
    observe(filter, needed, autocraft, refused)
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

#[cfg(test)]
mod sided_offer_tests {
    use super::match_sided_offer;

    #[test]
    fn a_short_bank_offer_requotes_the_same_physical_quantity() {
        let quoted = std::cell::Cell::new(0);
        let paid = match_sided_offer(
            625,
            625,
            |quantity| {
                quoted.set(quantity);
                375
            },
            |quantity| (quantity, quantity.min(400)),
        );
        assert_eq!(quoted.get(), 400);
        assert_eq!(paid, Some((375, 375)));
    }
}
